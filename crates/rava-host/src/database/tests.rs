use super::migrations::{Migration, MigrationIssue, MigrationPlan};
use super::*;
use crate::database_policy::{DatabaseLimits, DatabasePolicy, Databases as Names, Driver};
use std::sync::atomic::{AtomicU64 as Counter, Ordering};

struct Folder(std::path::PathBuf);
impl Folder {
    fn new() -> Self {
        static NEXT: Counter = Counter::new(0);
        let path = std::env::temp_dir().join(format!(
            "rava-database-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&path).unwrap();
        Self(std::fs::canonicalize(path).unwrap())
    }
}
impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn actions(read: bool, write: bool, create: bool, migrate: bool) -> DatabaseActions {
    DatabaseActions {
        read,
        write,
        create,
        migrate,
    }
}

fn host() -> Host {
    let mut host = Host::memory();
    host.install_io_work(crate::IOWorkPolicy::release(crate::RELEASE_CLEANUP_GRACE).unwrap())
        .unwrap();
    host
}

fn grant(
    host: &mut Host,
    folder: &Folder,
    actions: DatabaseActions,
    limits: DatabaseLimits,
) -> Grant {
    host.database_grant(
        "store",
        DatabasePolicy {
            driver: Driver::SqliteV1,
            root: folder.0.clone(),
            databases: Names::Any,
            actions,
            limits,
        },
    )
    .unwrap()
}

fn budget(cancellation: &Cancellation) -> files::Budget<'_> {
    files::Budget {
        maximum_entries: 1024,
        maximum_bytes: 1 << 20,
        maximum_steps: 1_000_000,
        entries: 0,
        bytes: 0,
        retained_metadata: 0,
        steps: 0,
        cancellation,
        active: Vec::new(),
    }
}

const SOON: EffectiveWait = EffectiveWait::Unbounded;

fn statement(sql: &str, parameters: Vec<Parameter>) -> Statement {
    Statement {
        sql: sql.into(),
        parameters,
    }
}

fn plan(steps: &[(&str, &str)]) -> MigrationPlan {
    MigrationPlan {
        namespace: "app".into(),
        steps: steps
            .iter()
            .map(|(id, sql)| Migration {
                id: (*id).into(),
                statements: vec![(*sql).into()],
            })
            .collect(),
    }
}

const ITEMS: (&str, &str) = (
    "create_items",
    "CREATE TABLE items (id INTEGER PRIMARY KEY, name TEXT NOT NULL, price REAL)",
);

/// A launch grant, a selection of `orders.db` with creation, and its schema migrated.
fn prepared(host: &mut Host, folder: &Folder) -> Grant {
    let parent = grant(
        host,
        folder,
        actions(true, true, true, true),
        DatabaseLimits::default(),
    );
    let selected = host
        .narrow_database(
            parent,
            DatabaseNarrowing::Select {
                name: "orders.db".into(),
                create: true,
            },
        )
        .unwrap();
    host.database_migrate(
        selected,
        plan(&[ITEMS]),
        true,
        SOON,
        &Cancellation::default(),
    )
    .unwrap()
    .unwrap_err();
    selected
}

fn lease(host: &Host, grant: Grant) -> Result<ResourceRef, DatabaseFailure> {
    let cancellation = Cancellation::default();
    host.database_lease(grant, SOON, &cancellation, 1, &mut budget(&cancellation))
}

fn execute(
    host: &Host,
    lease: ResourceRef,
    sql: &str,
    parameters: Vec<Parameter>,
) -> Result<(ResourceRef, CommandReceipt), DatabaseFailure> {
    let cancellation = Cancellation::default();
    host.database_execute(
        lease,
        statement(sql, parameters),
        SOON,
        &cancellation,
        1,
        &mut budget(&cancellation),
    )
}

fn rows(
    host: &Host,
    lease: ResourceRef,
    sql: &str,
) -> Result<(ResourceRef, Vec<Row>), DatabaseFailure> {
    let cancellation = Cancellation::default();
    let mut cursor = host.database_query(
        lease,
        statement(sql, vec![]),
        SOON,
        &cancellation,
        1,
        &mut budget(&cancellation),
    )?;
    let mut found = Vec::new();
    loop {
        let (next, row) =
            host.database_next(cursor, SOON, &cancellation, 1, &mut budget(&cancellation))?;
        cursor = next;
        match row {
            Some(row) => found.push(row),
            None => break,
        }
    }
    let (lease, _) =
        host.database_finish(cursor, SOON, &cancellation, 1, &mut budget(&cancellation))?;
    Ok((lease, found))
}

#[test]
fn statements_round_trip_through_a_lease_and_a_cursor() {
    let folder = Folder::new();
    let mut host = host();
    let store = prepared(&mut host, &folder);
    let lease = self::lease(&host, store).unwrap();
    let (lease, receipt) = execute(
        &host,
        lease,
        "INSERT INTO items (name, price) VALUES (?1, ?2), (?3, ?4)",
        vec![
            Parameter::Characters("tea".into()),
            Parameter::Approximate(2.5),
            Parameter::Characters("cake".into()),
            Parameter::Null(SqlType::Approximate),
        ],
    )
    .unwrap();
    assert_eq!(
        receipt,
        CommandReceipt {
            affected: Some(2),
            commitment: Commitment::Committed,
        }
    );
    let (lease, found) = rows(&host, lease, "SELECT name, price FROM items ORDER BY id").unwrap();
    assert_eq!(found.len(), 2);
    assert_eq!(
        found[0].values,
        vec![
            SqlValue::Characters("tea".into()),
            SqlValue::Approximate(2.5)
        ]
    );
    assert_eq!(found[1].values[1], SqlValue::Null);
    assert_eq!(found[0].columns[0].name, "name");
    assert_eq!(found[0].columns[0].native_type, "TEXT");
    let receipt = host.database_release(lease, 1).unwrap();
    assert!(receipt.reused);
    assert!(folder.0.join("orders.db").is_file());
    assert!(!folder.0.join("orders.db-journal").exists());
}

#[test]
fn each_statement_needs_the_rights_for_what_it_does() {
    let folder = Folder::new();
    let mut host = host();
    let store = prepared(&mut host, &folder);
    let read_only = host
        .narrow_database(
            store,
            DatabaseNarrowing::Restrict(actions(true, false, false, false)),
        )
        .unwrap();
    let lease = self::lease(&host, read_only).unwrap();
    let refused = execute(
        &host,
        lease,
        "INSERT INTO items (name) VALUES ('x')",
        vec![],
    )
    .unwrap_err();
    assert_eq!(refused.issue, DatabaseIssue::Denied);
    let write_only = host
        .narrow_database(
            store,
            DatabaseNarrowing::Restrict(actions(false, true, false, false)),
        )
        .unwrap();
    let lease = self::lease(&host, write_only).unwrap();
    let (lease, _) = execute(
        &host,
        lease,
        "INSERT INTO items (name) VALUES ('x')",
        vec![],
    )
    .unwrap();
    assert_eq!(
        rows(&host, lease, "SELECT name FROM items")
            .unwrap_err()
            .issue,
        DatabaseIssue::Denied
    );
    let lease = self::lease(&host, store).unwrap();
    for sql in [
        "CREATE TABLE other (x)",
        "SELECT random()",
        "SELECT * FROM __rava_migration_history",
        "PRAGMA user_version = 3",
        "ATTACH DATABASE 'x.db' AS x",
    ] {
        let lease = self::lease(&host, store).unwrap();
        let failure = match sql.starts_with("SELECT") {
            true => rows(&host, lease, sql).unwrap_err(),
            false => execute(&host, lease, sql, vec![]).unwrap_err(),
        };
        assert_eq!(failure.issue, DatabaseIssue::Denied, "{sql}: {failure:?}");
    }
    host.database_close(lease, 1).unwrap();
    assert!(
        host.narrow_database(
            read_only,
            DatabaseNarrowing::Restrict(actions(true, true, false, false))
        )
        .is_err()
    );
}

#[test]
fn placeholders_are_dense_and_numbered() {
    let folder = Folder::new();
    let mut host = host();
    let store = prepared(&mut host, &folder);
    for (sql, count) in [
        ("INSERT INTO items (name) VALUES (?)", 1),
        ("INSERT INTO items (name) VALUES (?2)", 2),
        ("INSERT INTO items (name) VALUES (:name)", 1),
        ("INSERT INTO items (name) VALUES (?1)", 2),
    ] {
        let lease = self::lease(&host, store).unwrap();
        let parameters = vec![Parameter::Characters("x".into()); count];
        assert_eq!(
            execute(&host, lease, sql, parameters).unwrap_err().issue,
            DatabaseIssue::ParameterCount,
            "{sql}"
        );
    }
    let lease = self::lease(&host, store).unwrap();
    assert_eq!(
        execute(&host, lease, "SELECT 1", vec![]).unwrap_err().issue,
        DatabaseIssue::UnsupportedStatement
    );
    let lease = self::lease(&host, store).unwrap();
    assert_eq!(
        execute(
            &host,
            lease,
            "INSERT INTO items (name) VALUES ('a'); DELETE FROM items",
            vec![]
        )
        .unwrap_err()
        .issue,
        DatabaseIssue::InvalidStatement
    );
}

#[test]
fn transactions_commit_roll_back_and_never_commit_on_release() {
    let folder = Folder::new();
    let mut host = host();
    let store = prepared(&mut host, &folder);
    let cancellation = Cancellation::default();
    let options = TransactionOptions {
        isolation: Isolation::Serializable,
        read_only: false,
    };
    let lease = self::lease(&host, store).unwrap();
    let lease = host
        .database_begin(
            lease,
            options,
            SOON,
            &cancellation,
            1,
            &mut budget(&cancellation),
        )
        .unwrap();
    let (lease, receipt) = execute(
        &host,
        lease,
        "INSERT INTO items (name) VALUES ('kept')",
        vec![],
    )
    .unwrap();
    assert_eq!(receipt.commitment, Commitment::InTransaction);
    let (lease, receipt) = host
        .database_end_transaction(
            lease,
            true,
            SOON,
            &cancellation,
            1,
            &mut budget(&cancellation),
        )
        .unwrap();
    assert_eq!(receipt.commitment, Commitment::Committed);
    let lease = host
        .database_begin(
            lease,
            options,
            SOON,
            &cancellation,
            1,
            &mut budget(&cancellation),
        )
        .unwrap();
    let (lease, _) = execute(
        &host,
        lease,
        "INSERT INTO items (name) VALUES ('undone')",
        vec![],
    )
    .unwrap();
    let (lease, receipt) = host
        .database_end_transaction(
            lease,
            false,
            SOON,
            &cancellation,
            1,
            &mut budget(&cancellation),
        )
        .unwrap();
    assert_eq!(receipt.commitment, Commitment::RolledBack);
    let lease = host
        .database_begin(
            lease,
            options,
            SOON,
            &cancellation,
            1,
            &mut budget(&cancellation),
        )
        .unwrap();
    let (lease, _) = execute(
        &host,
        lease,
        "INSERT INTO items (name) VALUES ('dropped')",
        vec![],
    )
    .unwrap();
    let released = host.database_release(lease, 1).unwrap_err();
    assert_eq!(
        (released.issue, released.commitment),
        (DatabaseIssue::InvalidState, Commitment::RolledBack)
    );
    let lease = self::lease(&host, store).unwrap();
    let (lease, found) = rows(&host, lease, "SELECT name FROM items").unwrap();
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].values[0], SqlValue::Characters("kept".into()));
    let other = TransactionOptions {
        isolation: Isolation::ReadCommitted,
        read_only: false,
    };
    assert_eq!(
        host.database_begin(
            lease,
            other,
            SOON,
            &cancellation,
            1,
            &mut budget(&cancellation)
        )
        .unwrap_err()
        .issue,
        DatabaseIssue::UnsupportedStatement
    );
}

#[test]
fn a_full_pool_refuses_an_immediate_lease_and_a_row_limit_stops_a_cursor() {
    let folder = Folder::new();
    let mut host = host();
    let limits = DatabaseLimits {
        live_leases: Some(1),
        rows: Some(1),
        ..DatabaseLimits::default()
    };
    let parent = grant(&mut host, &folder, actions(true, true, true, true), limits);
    let store = host
        .narrow_database(
            parent,
            DatabaseNarrowing::Select {
                name: "orders.db".into(),
                create: true,
            },
        )
        .unwrap();
    host.database_migrate(store, plan(&[ITEMS]), true, SOON, &Cancellation::default())
        .unwrap()
        .unwrap_err();
    let held = self::lease(&host, store).unwrap();
    let cancellation = Cancellation::default();
    assert_eq!(
        host.database_lease(
            store,
            EffectiveWait::Immediate,
            &cancellation,
            1,
            &mut budget(&cancellation)
        )
        .unwrap_err()
        .issue,
        DatabaseIssue::WouldBlock
    );
    let (held, _) = execute(
        &host,
        held,
        "INSERT INTO items (name) VALUES ('a'), ('b')",
        vec![],
    )
    .unwrap();
    assert_eq!(
        rows(&host, held, "SELECT name FROM items")
            .unwrap_err()
            .issue,
        DatabaseIssue::LimitExceeded(DatabaseLimit::Rows)
    );
    // The failed cursor closed its session, so the pool has room again.
    assert!(self::lease(&host, store).is_ok());
}

#[test]
fn a_storage_total_stops_growth_with_a_typed_limit() {
    let folder = Folder::new();
    let mut host = host();
    let store = prepared(&mut host, &folder);
    let small = host
        .narrow_database(store, DatabaseNarrowing::Storage(20_000))
        .unwrap();
    let lease = self::lease(&host, small).unwrap();
    let mut lease = Some(lease);
    let mut last = None;
    for _ in 0..40 {
        match execute(
            &host,
            lease.take().unwrap(),
            "INSERT INTO items (name) VALUES (?1)",
            vec![Parameter::Characters("x".repeat(2000))],
        ) {
            Ok((next, _)) => lease = Some(next),
            Err(failure) => {
                last = Some(failure);
                break;
            }
        }
    }
    assert_eq!(
        last.map(|failure| failure.issue),
        Some(DatabaseIssue::LimitExceeded(DatabaseLimit::Storage))
    );
}

#[test]
fn the_vfs_refuses_links_replaced_files_and_unselected_names() {
    let folder = Folder::new();
    let mut host = host();
    let store = prepared(&mut host, &folder);
    let parent = grant(
        &mut host,
        &folder,
        actions(true, true, true, false),
        DatabaseLimits::default(),
    );
    std::fs::write(folder.0.join("outside.db"), b"").unwrap();
    std::os::unix::fs::symlink(folder.0.join("outside.db"), folder.0.join("linked.db")).unwrap();
    let linked = host
        .narrow_database(
            parent,
            DatabaseNarrowing::Select {
                name: "linked.db".into(),
                create: false,
            },
        )
        .unwrap();
    assert_eq!(
        self::lease(&host, linked).unwrap_err().issue,
        DatabaseIssue::Unavailable
    );
    let missing = host
        .narrow_database(
            parent,
            DatabaseNarrowing::Select {
                name: "missing.db".into(),
                create: false,
            },
        )
        .unwrap();
    assert_eq!(
        self::lease(&host, missing).unwrap_err().issue,
        DatabaseIssue::Unavailable
    );
    for name in ["../escape.db", "x.db-journal", ""] {
        assert!(
            host.narrow_database(
                parent,
                DatabaseNarrowing::Select {
                    name: name.into(),
                    create: true
                }
            )
            .is_err()
        );
    }
    // A file replaced under the same name is not the database the grant opened.
    let lease = self::lease(&host, store).unwrap();
    host.database_close(lease, 1).unwrap();
    std::fs::rename(folder.0.join("orders.db"), folder.0.join("moved.db")).unwrap();
    std::fs::copy(folder.0.join("moved.db"), folder.0.join("orders.db")).unwrap();
    assert_eq!(
        self::lease(&host, store).unwrap_err().issue,
        DatabaseIssue::Unavailable
    );
}

#[test]
fn migrations_report_status_and_refuse_a_changed_history() {
    let folder = Folder::new();
    let mut host = host();
    let store = prepared(&mut host, &folder);
    let cancellation = Cancellation::default();
    let more = plan(&[
        ITEMS,
        ("index_names", "CREATE INDEX items_name ON items (name)"),
    ]);
    let status = host
        .database_migrate(store, more.clone(), false, SOON, &cancellation)
        .unwrap()
        .unwrap();
    assert_eq!(status.applied.len(), 1);
    assert_eq!(status.pending, vec!["index_names".to_owned()]);
    let report = host
        .database_migrate(store, more.clone(), true, SOON, &cancellation)
        .unwrap()
        .unwrap_err();
    assert_eq!((report.applied_now.len(), report.already_applied), (1, 1));
    let changed = plan(&[(
        "create_items",
        "CREATE TABLE items (id INTEGER PRIMARY KEY)",
    )]);
    let failure = host
        .database_migrate(store, changed, true, SOON, &cancellation)
        .unwrap_err();
    assert_eq!(failure.issue, MigrationIssue::HistoryMismatch);
    let no_migrate = host
        .narrow_database(
            store,
            DatabaseNarrowing::Restrict(actions(true, true, false, false)),
        )
        .unwrap();
    let failure = host
        .database_migrate(no_migrate, more, false, SOON, &cancellation)
        .unwrap_err();
    assert!(matches!(
        &failure.issue,
        MigrationIssue::Database(inner) if inner.issue == DatabaseIssue::Denied
    ));
}

#[test]
fn a_session_past_its_native_bytes_gets_the_typed_limit() {
    let folder = Folder::new();
    let mut host = host();
    let store = prepared(&mut host, &folder);
    let lease = self::lease(&host, store).unwrap();
    let mut lease = Some(lease);
    for _ in 0..50 {
        lease = Some(
            execute(
                &host,
                lease.take().unwrap(),
                "INSERT INTO items (name) VALUES (?1)",
                vec![Parameter::Characters("x".repeat(4000))],
            )
            .unwrap()
            .0,
        );
    }
    host.database_release(lease.unwrap(), 1).unwrap();
    let limits = DatabaseLimits {
        native_bytes: Some(96 * 1024),
        ..DatabaseLimits::default()
    };
    let small = grant(
        &mut host,
        &folder,
        actions(true, false, false, false),
        limits,
    );
    let small = host
        .narrow_database(
            small,
            DatabaseNarrowing::Select {
                name: "orders.db".into(),
                create: false,
            },
        )
        .unwrap();
    let failure = match self::lease(&host, small) {
        Err(failure) => failure,
        Ok(lease) => rows(
            &host,
            lease,
            "SELECT a.name, b.name FROM items a, items b ORDER BY a.name || b.name",
        )
        .unwrap_err(),
    };
    assert_eq!(
        failure.issue,
        DatabaseIssue::LimitExceeded(DatabaseLimit::NativeBytes)
    );
}

/// Scenario D: a router selects one tenant database per request and hands the tenant's code a
/// read-only grant. A thousand tenants share the launch grant's leases, and revoking the
/// launch grant stops every child while closing still settles.
#[test]
fn tenants_share_one_pool_and_revocation_reaches_every_child() {
    let folder = Folder::new();
    let mut host = host();
    let parent = grant(
        &mut host,
        &folder,
        actions(true, true, true, true),
        DatabaseLimits::default(),
    );
    let cancellation = Cancellation::default();
    for tenant in 0..1000 {
        let name = format!("tenant-{tenant}.db");
        let selected = host
            .narrow_database(
                parent,
                DatabaseNarrowing::Select {
                    name: name.clone(),
                    create: true,
                },
            )
            .unwrap();
        host.database_migrate(selected, plan(&[ITEMS]), true, SOON, &cancellation)
            .unwrap()
            .unwrap_err();
        let reading = host
            .narrow_database(
                selected,
                DatabaseNarrowing::Restrict(actions(true, false, false, false)),
            )
            .unwrap();
        // The tenant's code cannot reach a sibling from its own grant.
        assert!(
            host.narrow_database(
                reading,
                DatabaseNarrowing::Select {
                    name: "tenant-0.db".into(),
                    create: false
                }
            )
            .is_err()
                || tenant == 0
        );
        let lease = self::lease(&host, reading).unwrap();
        let (lease, found) = rows(&host, lease, "SELECT name FROM items").unwrap();
        assert!(found.is_empty());
        host.database_release(lease, 1).unwrap();
        let state = host.databases.grants[&parent.index]
            .pool
            .state
            .lock()
            .unwrap()
            .live;
        assert!(state <= 8, "{state} sessions");
        host.release(reading);
        host.release(selected);
    }
    let selected = host
        .narrow_database(
            parent,
            DatabaseNarrowing::Select {
                name: "tenant-1.db".into(),
                create: false,
            },
        )
        .unwrap();
    let lease = self::lease(&host, selected).unwrap();
    let lease = host
        .database_begin(
            lease,
            TransactionOptions {
                isolation: Isolation::Serializable,
                read_only: false,
            },
            SOON,
            &cancellation,
            1,
            &mut budget(&cancellation),
        )
        .unwrap();
    host.revoke(parent).unwrap();
    assert_eq!(
        self::lease(&host, selected).unwrap_err().issue,
        DatabaseIssue::Denied
    );
    let closed = host.database_close(lease, 1).unwrap();
    assert_eq!(closed.transaction, Commitment::RolledBack);
}

/// A million select, lease and release cycles keep the grant registry and the pool finite.
#[test]
fn a_million_cycles_keep_the_registry_and_pool_finite() {
    let folder = Folder::new();
    let mut host = host();
    let store = prepared(&mut host, &folder);
    for _ in 0..1_000_000 {
        let selected = host
            .narrow_database(
                store,
                DatabaseNarrowing::Select {
                    name: "orders.db".into(),
                    create: false,
                },
            )
            .unwrap();
        let lease = self::lease(&host, selected).unwrap();
        assert!(host.database_release(lease, 1).unwrap().reused);
        host.release(selected);
    }
    let pool = &host.databases.grants[&store.index].pool;
    let state = pool.state.lock().unwrap();
    assert!(state.live <= 1 && state.idle.len() <= 1);
}

fn one_row(
    host: &Host,
    store: Grant,
    sql: &str,
    parameters: Vec<Parameter>,
) -> Result<Row, DatabaseFailure> {
    let cancellation = Cancellation::default();
    let lease = self::lease(host, store)?;
    let cursor = host.database_query(
        lease,
        statement(sql, parameters),
        SOON,
        &cancellation,
        1,
        &mut budget(&cancellation),
    )?;
    let (cursor, row) =
        host.database_next(cursor, SOON, &cancellation, 1, &mut budget(&cancellation))?;
    let (lease, _) =
        host.database_finish(cursor, SOON, &cancellation, 1, &mut budget(&cancellation))?;
    host.database_release(lease, 1)?;
    Ok(row.expect("a row"))
}

/// DB05: empty, comment-only and NUL-containing SQL are refused before execution.
#[test]
fn malformed_sql_is_refused_before_execution() {
    let folder = Folder::new();
    let mut host = host();
    let store = prepared(&mut host, &folder);
    for sql in [
        "",
        "   ",
        "-- nothing",
        "/* nothing */",
        "SELECT 1\0",
        "SELECT 1; SELECT 2",
    ] {
        let lease = self::lease(&host, store).unwrap();
        let failure = execute(&host, lease, sql, vec![]).unwrap_err();
        assert!(
            matches!(
                failure.issue,
                DatabaseIssue::InvalidStatement | DatabaseIssue::UnsupportedStatement
            ),
            "{sql:?}: {failure:?}"
        );
        assert_eq!(failure.commitment, Commitment::NotSubmitted, "{sql:?}");
    }
}

/// DB04 and DB06: bound values are data, and every kind keeps its exact value.
#[test]
fn values_round_trip_exactly_and_bound_text_is_only_data() {
    let folder = Folder::new();
    let mut host = host();
    let store = prepared(&mut host, &folder);
    let row = one_row(
        &host,
        store,
        "SELECT ?1, ?2, ?3, ?4, ?5, ?6, ?7",
        vec![
            Parameter::Integer(i64::MAX),
            Parameter::Integer(i64::MIN),
            Parameter::Approximate(-0.0),
            Parameter::Characters("it's -- ; DROP TABLE items; \0 é".into()),
            Parameter::Binary(vec![]),
            Parameter::Null(SqlType::Binary),
            Parameter::Characters(String::new()),
        ],
    )
    .unwrap();
    assert_eq!(row.values[0], SqlValue::Integer(i64::MAX));
    assert_eq!(row.values[1], SqlValue::Integer(i64::MIN));
    match row.values[2] {
        SqlValue::Approximate(zero) => assert!(zero == 0.0 && zero.is_sign_negative()),
        ref other => panic!("{other:?}"),
    }
    assert_eq!(
        row.values[3],
        SqlValue::Characters("it's -- ; DROP TABLE items; \0 é".into())
    );
    assert_eq!(row.values[4], SqlValue::Binary(vec![]));
    assert_eq!(row.values[5], SqlValue::Null);
    assert_eq!(row.values[6], SqlValue::Characters(String::new()));
    let lease = self::lease(&host, store).unwrap();
    let (lease, found) = rows(&host, lease, "SELECT count(*) FROM items").unwrap();
    assert_eq!(
        found[0].values[0],
        SqlValue::Integer(0),
        "the table is still there"
    );
    host.database_release(lease, 1).unwrap();
    // Text SQLite holds that is not UTF-8 is refused by its column.
    let failure = one_row(&host, store, "SELECT 1, CAST(x'ff' AS TEXT)", vec![]).unwrap_err();
    assert_eq!(failure.issue, DatabaseIssue::InvalidEncoding(1));
    for unsupported in [Parameter::Boolean(true), Parameter::Approximate(f64::NAN)] {
        let lease = self::lease(&host, store).unwrap();
        let failure = execute(
            &host,
            lease,
            "INSERT INTO items (name) VALUES (?1)",
            vec![unsupported],
        )
        .unwrap_err();
        assert!(matches!(
            failure.issue,
            DatabaseIssue::UnsupportedType(0) | DatabaseIssue::OutOfRange(0)
        ));
    }
}

/// DB07: duplicate and empty column names are kept in order.
#[test]
fn column_names_keep_duplicates_empties_and_order() {
    let folder = Folder::new();
    let mut host = host();
    let store = prepared(&mut host, &folder);
    let row = one_row(&host, store, "SELECT 1 AS a, 2 AS a, 3 AS \"\"", vec![]).unwrap();
    let names: Vec<_> = row
        .columns
        .iter()
        .map(|column| column.name.as_str())
        .collect();
    assert_eq!(names, ["a", "a", ""]);
}

/// DB12: cancellation and an expired deadline stop a running step.
#[test]
fn cancellation_and_deadlines_stop_a_running_step() {
    let folder = Folder::new();
    let mut host = host();
    let store = prepared(&mut host, &folder);
    let endless =
        "WITH RECURSIVE n(x) AS (SELECT 1 UNION ALL SELECT x + 1 FROM n) SELECT count(*) FROM n";
    let cancellation = Cancellation::default();
    let lease = self::lease(&host, store).unwrap();
    let cursor = host
        .database_query(
            lease,
            statement(endless, vec![]),
            SOON,
            &cancellation,
            1,
            &mut budget(&cancellation),
        )
        .unwrap();
    let stopper = cancellation.clone();
    let canceller = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(200));
        stopper.cancel();
    });
    let failure = host
        .database_next(cursor, SOON, &cancellation, 1, &mut budget(&cancellation))
        .unwrap_err();
    canceller.join().unwrap();
    assert_eq!(failure.issue, DatabaseIssue::Cancelled);
    let fresh = Cancellation::default();
    let lease = self::lease(&host, store).unwrap();
    let cursor = host
        .database_query(
            lease,
            statement(endless, vec![]),
            SOON,
            &fresh,
            1,
            &mut budget(&fresh),
        )
        .unwrap();
    let soon = EffectiveWait::Until(Instant::now() + Duration::from_millis(200));
    let failure = host
        .database_next(cursor, soon, &fresh, 1, &mut budget(&fresh))
        .unwrap_err();
    assert_eq!(failure.issue, DatabaseIssue::DeadlineExceeded);
}

/// DB15: with no waiters allowed, a full pool refuses at once.
#[test]
fn no_waiters_means_a_full_pool_refuses_at_once() {
    let folder = Folder::new();
    let mut host = host();
    let limits = DatabaseLimits {
        live_leases: Some(1),
        waiters: Some(0),
        ..DatabaseLimits::default()
    };
    let parent = grant(&mut host, &folder, actions(true, true, true, true), limits);
    let store = host
        .narrow_database(
            parent,
            DatabaseNarrowing::Select {
                name: "orders.db".into(),
                create: true,
            },
        )
        .unwrap();
    let held = self::lease(&host, store).unwrap();
    assert_eq!(
        self::lease(&host, store).unwrap_err().issue,
        DatabaseIssue::LimitExceeded(DatabaseLimit::Pool)
    );
    host.database_release(held, 1).unwrap();
    assert!(self::lease(&host, store).is_ok());
}

/// DB17: a database with a second link is refused.
#[test]
fn a_hard_linked_database_is_refused() {
    let folder = Folder::new();
    let mut host = host();
    let parent = grant(
        &mut host,
        &folder,
        actions(true, true, true, true),
        DatabaseLimits::default(),
    );
    std::fs::write(folder.0.join("shared.db"), b"").unwrap();
    std::fs::hard_link(folder.0.join("shared.db"), folder.0.join("other.db")).unwrap();
    let store = host
        .narrow_database(
            parent,
            DatabaseNarrowing::Select {
                name: "shared.db".into(),
                create: false,
            },
        )
        .unwrap();
    assert_eq!(
        self::lease(&host, store).unwrap_err().issue,
        DatabaseIssue::Unavailable
    );
}

/// DB18 and DB22: the work total stops a running step, and no operations allowed admits none.
#[test]
fn the_work_and_operations_totals_stop_statements() {
    let folder = Folder::new();
    let mut host = host();
    let limits = DatabaseLimits {
        work_total: Some(50_000),
        ..DatabaseLimits::default()
    };
    let parent = grant(&mut host, &folder, actions(true, true, true, true), limits);
    let store = host
        .narrow_database(
            parent,
            DatabaseNarrowing::Select {
                name: "orders.db".into(),
                create: true,
            },
        )
        .unwrap();
    let failure = one_row(
        &host,
        store,
        "WITH RECURSIVE n(x) AS (SELECT 1 UNION ALL SELECT x + 1 FROM n LIMIT 1000000) SELECT count(*) FROM n",
        vec![],
    )
    .unwrap_err();
    assert_eq!(
        failure.issue,
        DatabaseIssue::LimitExceeded(DatabaseLimit::Work)
    );
    let none = DatabaseLimits {
        operations_total: Some(0),
        ..DatabaseLimits::default()
    };
    let parent = grant(&mut host, &folder, actions(true, true, true, true), none);
    let store = host
        .narrow_database(
            parent,
            DatabaseNarrowing::Select {
                name: "orders.db".into(),
                create: true,
            },
        )
        .unwrap();
    let lease = self::lease(&host, store).unwrap();
    assert_eq!(
        execute(&host, lease, "DELETE FROM nothing", vec![])
            .unwrap_err()
            .issue,
        DatabaseIssue::LimitExceeded(DatabaseLimit::Work)
    );
}

/// DB18: a trigger's writes need the write right like the statement that fires it.
#[test]
fn a_trigger_is_checked_with_the_statement_that_fires_it() {
    let folder = Folder::new();
    {
        let connection = rusqlite::Connection::open(folder.0.join("audit.db")).unwrap();
        connection
            .execute_batch(
                "CREATE TABLE items (name TEXT); CREATE TABLE log (name TEXT); \
                 CREATE TRIGGER logged AFTER INSERT ON items BEGIN INSERT INTO log VALUES (new.name); END;",
            )
            .unwrap();
    }
    let mut host = host();
    let parent = grant(
        &mut host,
        &folder,
        actions(true, true, false, false),
        DatabaseLimits::default(),
    );
    let store = host
        .narrow_database(
            parent,
            DatabaseNarrowing::Select {
                name: "audit.db".into(),
                create: false,
            },
        )
        .unwrap();
    let lease = self::lease(&host, store).unwrap();
    let (lease, _) = execute(&host, lease, "INSERT INTO items VALUES ('a')", vec![]).unwrap();
    let (lease, found) = rows(&host, lease, "SELECT name FROM log").unwrap();
    assert_eq!(found.len(), 1);
    host.database_release(lease, 1).unwrap();
    let reading = host
        .narrow_database(
            store,
            DatabaseNarrowing::Restrict(actions(true, false, false, false)),
        )
        .unwrap();
    let lease = self::lease(&host, reading).unwrap();
    assert_eq!(
        execute(&host, lease, "INSERT INTO items VALUES ('b')", vec![])
            .unwrap_err()
            .issue,
        DatabaseIssue::Denied
    );
}

/// DB27: a journal with one table missing is refused.
#[test]
fn a_journal_with_one_table_missing_is_refused() {
    let folder = Folder::new();
    let mut host = host();
    let store = prepared(&mut host, &folder);
    {
        let connection = rusqlite::Connection::open(folder.0.join("orders.db")).unwrap();
        connection
            .execute_batch("DROP TABLE __rava_migration_version")
            .unwrap();
    }
    let failure = host
        .database_migrate(store, plan(&[ITEMS]), false, SOON, &Cancellation::default())
        .unwrap_err();
    assert_eq!(failure.issue, MigrationIssue::JournalInvalid);
}

/// DB28: two migrators at once apply each step once.
#[test]
fn two_migrators_apply_each_step_once() {
    let folder = Folder::new();
    let mut host = host();
    let store = prepared(&mut host, &folder);
    let more = plan(&[
        ITEMS,
        ("index_names", "CREATE INDEX items_name ON items (name)"),
        ("add_note", "ALTER TABLE items ADD COLUMN note TEXT"),
    ]);
    let host = std::sync::Arc::new(host);
    let runs: Vec<_> = (0..2)
        .map(|_| {
            let host = host.clone();
            let more = more.clone();
            std::thread::spawn(move || {
                host.database_migrate(store, more, true, SOON, &Cancellation::default())
                    .unwrap()
                    .unwrap_err()
            })
        })
        .collect();
    let reports: Vec<_> = runs.into_iter().map(|run| run.join().unwrap()).collect();
    let applied: usize = reports.iter().map(|report| report.applied_now.len()).sum();
    assert_eq!(applied, 2, "{reports:?}");
}

/// DB12: revocation stops a running step and wakes a waiter, and
/// revoking the launch grant closes its pool's idle sessions.
#[test]
fn revocation_stops_work_wakes_waiters_and_closes_idle_sessions() {
    let endless =
        "WITH RECURSIVE n(x) AS (SELECT 1 UNION ALL SELECT x + 1 FROM n) SELECT count(*) FROM n";
    let folder = Folder::new();
    let mut host = host();
    let store = prepared(&mut host, &folder);
    // The end of a lifetime clears the flag revocation clears, from another thread.
    let flags = host.file_active(store, Kind::Database).unwrap();
    let cancellation = Cancellation::default();
    let lease = self::lease(&host, store).unwrap();
    let cursor = host
        .database_query(
            lease,
            statement(endless, vec![]),
            SOON,
            &cancellation,
            1,
            &mut budget(&cancellation),
        )
        .unwrap();
    let ender = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(200));
        flags[0].store(false, Ordering::Release);
    });
    let failure = host
        .database_next(cursor, SOON, &cancellation, 1, &mut budget(&cancellation))
        .unwrap_err();
    ender.join().unwrap();
    assert_eq!(failure.issue, DatabaseIssue::Cancelled);

    let folder = Folder::new();
    let mut host = self::host();
    let limits = DatabaseLimits {
        live_leases: Some(1),
        ..DatabaseLimits::default()
    };
    let parent = grant(&mut host, &folder, actions(true, true, true, true), limits);
    let store = host
        .narrow_database(
            parent,
            DatabaseNarrowing::Select {
                name: "orders.db".into(),
                create: true,
            },
        )
        .unwrap();
    let held = self::lease(&host, store).unwrap();
    let flags = host.file_active(parent, Kind::Database).unwrap();
    std::thread::scope(|scope| {
        let waiter = scope.spawn(|| self::lease(&host, store).unwrap_err().issue);
        std::thread::sleep(Duration::from_millis(200));
        flags[0].store(false, Ordering::Release);
        assert_eq!(waiter.join().unwrap(), DatabaseIssue::Denied);
    });
    host.database_close(held, 1).unwrap();

    let folder = Folder::new();
    let mut host = self::host();
    let parent = grant(
        &mut host,
        &folder,
        actions(true, true, true, true),
        DatabaseLimits::default(),
    );
    let store = host
        .narrow_database(
            parent,
            DatabaseNarrowing::Select {
                name: "orders.db".into(),
                create: true,
            },
        )
        .unwrap();
    let lease = self::lease(&host, store).unwrap();
    assert!(host.database_release(lease, 1).unwrap().reused);
    let pool = host.databases.grants[&parent.index].pool.clone();
    assert_eq!(pool.state.lock().unwrap().idle.len(), 1);
    host.revoke(parent).unwrap();
    let state = pool.state.lock().unwrap();
    assert_eq!((state.idle.len(), state.live), (0, 0));
}

/// DB11: a COMMIT that cannot finish is never reported committed. The transaction it leaves
/// open is rolled back, and nothing it wrote remains.
#[test]
fn a_commit_that_cannot_finish_is_rolled_back() {
    let folder = Folder::new();
    let mut host = host();
    let store = prepared(&mut host, &folder);
    let lease = self::lease(&host, store).unwrap();
    let (lease, _) = execute(
        &host,
        lease,
        "INSERT INTO items (name) VALUES ('a'), ('b'), ('c')",
        vec![],
    )
    .unwrap();
    host.database_release(lease, 1).unwrap();
    let cancellation = Cancellation::default();
    // A reader keeps its shared lock while its cursor is open.
    let reader = self::lease(&host, store).unwrap();
    let cursor = host
        .database_query(
            reader,
            statement("SELECT name FROM items", vec![]),
            SOON,
            &cancellation,
            1,
            &mut budget(&cancellation),
        )
        .unwrap();
    let (cursor, first) = host
        .database_next(cursor, SOON, &cancellation, 1, &mut budget(&cancellation))
        .unwrap();
    assert!(first.is_some());
    let writer = self::lease(&host, store).unwrap();
    let writer = host
        .database_begin(
            writer,
            TransactionOptions {
                isolation: Isolation::Serializable,
                read_only: false,
            },
            SOON,
            &cancellation,
            1,
            &mut budget(&cancellation),
        )
        .unwrap();
    let (writer, _) = execute(
        &host,
        writer,
        "INSERT INTO items (name) VALUES ('d')",
        vec![],
    )
    .unwrap();
    let soon = EffectiveWait::Until(Instant::now() + Duration::from_millis(300));
    let failure = host
        .database_end_transaction(
            writer,
            true,
            soon,
            &cancellation,
            1,
            &mut budget(&cancellation),
        )
        .unwrap_err();
    assert!(
        matches!(
            failure.issue,
            DatabaseIssue::Busy | DatabaseIssue::DeadlineExceeded
        ),
        "{failure:?}"
    );
    assert_eq!(failure.commitment, Commitment::RolledBack, "{failure:?}");
    let (reader, _) = host
        .database_finish(cursor, SOON, &cancellation, 1, &mut budget(&cancellation))
        .unwrap();
    let (reader, found) = rows(&host, reader, "SELECT name FROM items").unwrap();
    assert_eq!(found.len(), 3);
    host.database_release(reader, 1).unwrap();
}

/// DB10 and DB16: a read-only transaction narrows a writing lease until it ends, and a
/// statement cannot lift that narrowing.
#[test]
fn a_read_only_transaction_refuses_writes_until_it_ends() {
    let folder = Folder::new();
    let mut host = host();
    let store = prepared(&mut host, &folder);
    let cancellation = Cancellation::default();
    let reading = TransactionOptions {
        isolation: Isolation::Serializable,
        read_only: true,
    };
    let begin = |lease| {
        host.database_begin(
            lease,
            reading,
            SOON,
            &cancellation,
            1,
            &mut budget(&cancellation),
        )
        .unwrap()
    };
    let lease = begin(self::lease(&host, store).unwrap());
    let (lease, found) = rows(&host, lease, "SELECT name FROM items").unwrap();
    assert!(found.is_empty());
    let (lease, receipt) = host
        .database_end_transaction(
            lease,
            true,
            SOON,
            &cancellation,
            1,
            &mut budget(&cancellation),
        )
        .unwrap();
    assert_eq!(receipt.commitment, Commitment::Committed);
    let (lease, _) = execute(
        &host,
        lease,
        "INSERT INTO items (name) VALUES ('after')",
        vec![],
    )
    .unwrap();
    for refused in [
        "INSERT INTO items (name) VALUES ('inside')",
        "PRAGMA query_only = OFF",
    ] {
        let lease = begin(self::lease(&host, store).unwrap());
        let failure = execute(&host, lease, refused, vec![]).unwrap_err();
        assert_eq!(failure.issue, DatabaseIssue::Denied, "{refused}");
        assert_eq!(failure.commitment, Commitment::RolledBack, "{refused}");
    }
    let (lease, found) = rows(&host, lease, "SELECT name FROM items").unwrap();
    assert_eq!(found.len(), 1);
    host.database_release(lease, 1).unwrap();
}

/// DB27: a journal with a trigger or an extra index, a changed table, no version row, or a gap
/// in its history is refused before any step runs.
#[test]
fn a_journal_that_is_not_exactly_the_hosts_is_refused() {
    let two = plan(&[
        ITEMS,
        ("index_names", "CREATE INDEX items_name ON items (name)"),
    ]);
    for change in [
        "CREATE TRIGGER sneaky AFTER INSERT ON __rava_migration_history BEGIN SELECT 1; END",
        "CREATE INDEX extra ON __rava_migration_history (checksum)",
        "DELETE FROM __rava_migration_version",
        "DROP TABLE __rava_migration_version; \
         CREATE TABLE __rava_migration_version (singleton INTEGER NOT NULL PRIMARY KEY, version INTEGER NOT NULL) STRICT; \
         INSERT INTO __rava_migration_version VALUES (1, 1)",
        "DELETE FROM __rava_migration_history WHERE ordinal = 1",
    ] {
        let folder = Folder::new();
        let mut host = host();
        let store = prepared(&mut host, &folder);
        host.database_migrate(store, two.clone(), true, SOON, &Cancellation::default())
            .unwrap()
            .unwrap_err();
        {
            let connection = rusqlite::Connection::open(folder.0.join("orders.db")).unwrap();
            connection.execute_batch(change).unwrap();
        }
        let failure = host
            .database_migrate(store, two.clone(), false, SOON, &Cancellation::default())
            .unwrap_err();
        assert_eq!(failure.issue, MigrationIssue::JournalInvalid, "{change}");
    }
}

/// DB23: each size bound admits its limit and refuses one more.
#[test]
fn each_size_bound_admits_its_limit_and_refuses_one_more() {
    let folder = Folder::new();
    let mut host = host();
    let limits = DatabaseLimits {
        rows: Some(2),
        ..DatabaseLimits::default()
    };
    let parent = grant(&mut host, &folder, actions(true, true, true, true), limits);
    let store = host
        .narrow_database(
            parent,
            DatabaseNarrowing::Select {
                name: "orders.db".into(),
                create: true,
            },
        )
        .unwrap();
    let limit = |issue: DatabaseFailure| issue.issue;
    let padded = |length: usize| format!("SELECT 1{}", " ".repeat(length - 8));
    assert!(one_row(&host, store, &padded(MAXIMUM_SQL_BYTES), vec![]).is_ok());
    assert_eq!(
        limit(one_row(&host, store, &padded(MAXIMUM_SQL_BYTES + 1), vec![]).unwrap_err()),
        DatabaseIssue::LimitExceeded(DatabaseLimit::SqlBytes)
    );
    let placeholders = |count: usize| {
        (1..=count)
            .map(|n| format!("?{n}"))
            .collect::<Vec<_>>()
            .join(", ")
    };
    let ones = |count: usize| vec![Parameter::Integer(1); count];
    let row = one_row(
        &host,
        store,
        &format!("SELECT {}", placeholders(MAXIMUM_PARAMETERS)),
        ones(MAXIMUM_PARAMETERS),
    )
    .unwrap();
    assert_eq!(row.values.len(), MAXIMUM_PARAMETERS);
    assert_eq!(
        limit(
            one_row(
                &host,
                store,
                &format!("SELECT {}", placeholders(MAXIMUM_PARAMETERS + 1)),
                ones(MAXIMUM_PARAMETERS + 1),
            )
            .unwrap_err()
        ),
        DatabaseIssue::LimitExceeded(DatabaseLimit::Parameters)
    );
    let columns = |count: usize| format!("SELECT {}", vec!["1"; count].join(", "));
    assert_eq!(
        one_row(&host, store, &columns(MAXIMUM_COLUMNS), vec![])
            .unwrap()
            .values
            .len(),
        MAXIMUM_COLUMNS
    );
    assert_eq!(
        limit(one_row(&host, store, &columns(MAXIMUM_COLUMNS + 1), vec![]).unwrap_err()),
        DatabaseIssue::LimitExceeded(DatabaseLimit::Columns)
    );
    let text = |length: usize| vec![Parameter::Characters("a".repeat(length))];
    assert_eq!(
        one_row(&host, store, "SELECT length(?1)", text(MAXIMUM_CELL_BYTES))
            .unwrap()
            .values[0],
        SqlValue::Integer(MAXIMUM_CELL_BYTES as i64)
    );
    assert_eq!(
        limit(
            one_row(
                &host,
                store,
                "SELECT length(?1)",
                text(MAXIMUM_CELL_BYTES + 1)
            )
            .unwrap_err()
        ),
        DatabaseIssue::LimitExceeded(DatabaseLimit::ValueBytes)
    );
    // Each cell counts its bytes, its column name and its storage class name ("BLOB").
    let blobs = |last: usize| {
        format!(
            "SELECT zeroblob({MAXIMUM_CELL_BYTES}) AS a, zeroblob({MAXIMUM_CELL_BYTES}) AS b, \
             zeroblob({MAXIMUM_CELL_BYTES}) AS c, zeroblob({last}) AS d"
        )
    };
    let fits = MAXIMUM_ROW_BYTES - 3 * (MAXIMUM_CELL_BYTES + 5) - 5;
    assert!(one_row(&host, store, &blobs(fits), vec![]).is_ok());
    assert_eq!(
        limit(one_row(&host, store, &blobs(fits + 1), vec![]).unwrap_err()),
        DatabaseIssue::LimitExceeded(DatabaseLimit::RowBytes)
    );
    let counted = |count: usize| {
        format!(
            "WITH RECURSIVE n(x) AS (SELECT 1 UNION ALL SELECT x + 1 FROM n LIMIT {count}) SELECT x FROM n"
        )
    };
    let lease = self::lease(&host, store).unwrap();
    let (lease, found) = rows(&host, lease, &counted(2)).unwrap();
    assert_eq!(found.len(), 2);
    assert_eq!(
        rows(&host, lease, &counted(3)).unwrap_err().issue,
        DatabaseIssue::LimitExceeded(DatabaseLimit::Rows)
    );
}

/// A launch grant, a selection of `name` with creation, and its schema migrated.
fn named(host: &mut Host, folder: &Folder, name: &str) -> Grant {
    let parent = grant(
        host,
        folder,
        actions(true, true, true, true),
        DatabaseLimits::default(),
    );
    let selected = host
        .narrow_database(
            parent,
            DatabaseNarrowing::Select {
                name: name.into(),
                create: true,
            },
        )
        .unwrap();
    host.database_migrate(
        selected,
        plan(&[ITEMS]),
        true,
        SOON,
        &Cancellation::default(),
    )
    .unwrap()
    .unwrap_err();
    selected
}

/// DB13: a rollback that fails during cleanup is kept beside the original failure and never
/// replaces it, and a release whose reset fails keeps the committed fact.
#[test]
fn cleanup_failures_are_kept_beside_the_original_failure() {
    use super::sqlite::faults::{Fault, inject};
    let folder = Folder::new();
    let mut host = host();
    let store = named(&mut host, &folder, "rollback-fault.db");
    inject("rollback-fault.db", Fault::Rollback);
    let cancellation = Cancellation::default();
    let writing = TransactionOptions {
        isolation: Isolation::Serializable,
        read_only: false,
    };
    let lease = self::lease(&host, store).unwrap();
    let lease = host
        .database_begin(
            lease,
            writing,
            SOON,
            &cancellation,
            1,
            &mut budget(&cancellation),
        )
        .unwrap();
    let (lease, _) = execute(
        &host,
        lease,
        "INSERT INTO items (name) VALUES ('a')",
        vec![],
    )
    .unwrap();
    let failure = execute(&host, lease, "INSERT INTO missing VALUES (1)", vec![]).unwrap_err();
    assert_ne!(failure.issue, DatabaseIssue::Storage, "{failure:?}");
    assert_eq!(
        failure.cleanup.first(),
        Some(&CleanupFailure {
            phase: CleanupIssue::Rollback,
            reason: DatabaseIssue::Storage,
        }),
        "{failure:?}"
    );
    assert_eq!(failure.commitment, Commitment::Unknown);

    let store = named(&mut host, &folder, "reset-fault.db");
    inject("reset-fault.db", Fault::Reset);
    let lease = self::lease(&host, store).unwrap();
    let lease = host
        .database_begin(
            lease,
            writing,
            SOON,
            &cancellation,
            1,
            &mut budget(&cancellation),
        )
        .unwrap();
    let (lease, _) = execute(
        &host,
        lease,
        "INSERT INTO items (name) VALUES ('a')",
        vec![],
    )
    .unwrap();
    let (lease, _) = host
        .database_end_transaction(
            lease,
            true,
            SOON,
            &cancellation,
            1,
            &mut budget(&cancellation),
        )
        .unwrap();
    assert_eq!(
        host.database_release(lease, 1).unwrap(),
        CloseReceipt {
            reused: false,
            transaction: Commitment::Committed,
        }
    );
}

const CHILD: &str = "RAVA_DATABASE_CHILD_ROOT";

#[test]
fn child_a_close_that_never_finishes() {
    use super::sqlite::faults::{Fault, inject};
    let Ok(root) = std::env::var(CHILD) else {
        return;
    };
    let folder = Folder(std::path::PathBuf::from(root));
    let mut host = host();
    let store = named(&mut host, &folder, "close-fault.db");
    inject("close-fault.db", Fault::Close);
    let lease = self::lease(&host, store).unwrap();
    let _ = host.database_close(lease, 1);
    std::mem::forget(folder);
    unreachable!("the process guard stops the process first");
}

/// DB24: a session whose close does not finish within the cleanup grace stops the process
/// through the process guard. The session runs in a child copy of this test binary.
#[test]
fn a_close_past_the_cleanup_grace_stops_the_process() {
    let folder = Folder::new();
    let started = Instant::now();
    let output = std::process::Command::new(std::env::current_exe().unwrap())
        .args([
            "database::tests::child_a_close_that_never_finishes",
            "--exact",
            "--nocapture",
            "--test-threads",
            "1",
        ])
        .env(CHILD, &folder.0)
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(1), "{stderr}");
    assert!(
        stderr.ends_with(std::str::from_utf8(crate::process_guard::STALLED_LINE).unwrap()),
        "{stderr}"
    );
    assert!(started.elapsed() < Duration::from_secs(30));
}

/// DB29: a step whose COMMIT acknowledgement is lost is uncertain and stops later steps. Status
/// then finds it applied under the lock, and apply never runs it again.
#[test]
fn a_lost_commit_is_uncertain_and_status_resolves_it() {
    use super::sqlite::faults::{Fault, inject};
    let folder = Folder::new();
    let mut host = host();
    let parent = grant(
        &mut host,
        &folder,
        actions(true, true, true, true),
        DatabaseLimits::default(),
    );
    let store = host
        .narrow_database(
            parent,
            DatabaseNarrowing::Select {
                name: "lost-commit.db".into(),
                create: true,
            },
        )
        .unwrap();
    inject("lost-commit.db", Fault::LostCommit);
    let two = plan(&[
        ITEMS,
        ("index_names", "CREATE INDEX items_name ON items (name)"),
    ]);
    let failure = host
        .database_migrate(store, two.clone(), true, SOON, &Cancellation::default())
        .unwrap_err();
    assert!(failure.completed.is_empty(), "{failure:?}");
    assert_eq!(
        failure.uncertain.map(|record| record.id),
        Some("create_items".into())
    );
    let status = host
        .database_migrate(store, two.clone(), false, SOON, &Cancellation::default())
        .unwrap()
        .unwrap();
    assert_eq!(status.applied.len(), 1);
    assert_eq!(status.pending, ["index_names"]);
    // The next apply starts from the journal: its first step is the second one.
    let failure = host
        .database_migrate(store, two, true, SOON, &Cancellation::default())
        .unwrap_err();
    assert_eq!(
        failure.uncertain.map(|record| record.id),
        Some("index_names".into())
    );
}

/// A launch grant with these limits and a selection of `name` without creation.
fn existing(
    host: &mut Host,
    folder: &Folder,
    name: &str,
    rights: DatabaseActions,
    limits: DatabaseLimits,
) -> (Grant, Grant) {
    let parent = grant(host, folder, rights, limits);
    let selected = host
        .narrow_database(
            parent,
            DatabaseNarrowing::Select {
                name: name.into(),
                create: false,
            },
        )
        .unwrap();
    (parent, selected)
}

/// DB15: thirty-two tasks contend for eight leases, writing to one database, and each of
/// their cycles completes while the pool never holds more than eight sessions.
#[test]
fn contention_for_one_pool_completes_every_cycle() {
    let folder = Folder::new();
    let mut host = host();
    let store = prepared(&mut host, &folder);
    let pool = host.databases.grants.values().next().unwrap().pool.clone();
    std::thread::scope(|scope| {
        for task in 0..32 {
            let host = &host;
            scope.spawn(move || {
                for cycle in 0..10 {
                    let lease = self::lease(host, store).unwrap();
                    let (lease, _) = execute(
                        host,
                        lease,
                        "INSERT INTO items (name) VALUES (?1)",
                        vec![Parameter::Characters(format!("{task}-{cycle}"))],
                    )
                    .unwrap();
                    host.database_release(lease, 1).unwrap();
                }
            });
        }
        scope.spawn(|| {
            for _ in 0..200 {
                assert!(pool.state.lock().unwrap().live <= 8);
                std::thread::sleep(Duration::from_millis(5));
            }
        });
    });
    let lease = self::lease(&host, store).unwrap();
    let (lease, found) = rows(&host, lease, "SELECT count(*) FROM items").unwrap();
    assert_eq!(found[0].values[0], SqlValue::Integer(320));
    host.database_release(lease, 1).unwrap();
    assert!(pool.state.lock().unwrap().live <= 8);
}

/// DB22 and DB23: a statement's work charge is exact, so a total equal to it admits the
/// statement and one unit less refuses it, and racing tasks share an operations total exactly.
#[test]
fn work_charges_are_exact_and_racing_tasks_share_the_operations_total() {
    let folder = Folder::new();
    let mut host = host();
    prepared(&mut host, &folder);
    let counted = "WITH RECURSIVE n(x) AS (SELECT 1 UNION ALL SELECT x + 1 FROM n LIMIT 5000) SELECT count(*) FROM n";
    let all = actions(true, true, false, false);
    let measure = DatabaseLimits {
        work_total: Some(1 << 40),
        ..DatabaseLimits::default()
    };
    let (parent, store) = existing(&mut host, &folder, "orders.db", all, measure);
    let work = host.databases.grants[&parent.index].pool.work.clone();
    let before = work.load(Ordering::Acquire);
    one_row(&host, store, counted, vec![]).unwrap();
    let charge = before - work.load(Ordering::Acquire);
    assert!(charge > 5000, "{charge}");
    let exact = DatabaseLimits {
        work_total: Some(charge),
        ..DatabaseLimits::default()
    };
    let (_, store) = existing(&mut host, &folder, "orders.db", all, exact);
    assert_eq!(
        one_row(&host, store, counted, vec![]).unwrap().values[0],
        SqlValue::Integer(5000)
    );
    let short = DatabaseLimits {
        work_total: Some(charge - 1),
        ..DatabaseLimits::default()
    };
    let (_, store) = existing(&mut host, &folder, "orders.db", all, short);
    assert_eq!(
        one_row(&host, store, counted, vec![]).unwrap_err().issue,
        DatabaseIssue::LimitExceeded(DatabaseLimit::Work)
    );

    let hundred = DatabaseLimits {
        operations_total: Some(100),
        ..DatabaseLimits::default()
    };
    let (_, store) = existing(&mut host, &folder, "orders.db", all, hundred);
    let admitted = std::sync::atomic::AtomicU64::new(0);
    std::thread::scope(|scope| {
        for _ in 0..8 {
            let (host, admitted) = (&host, &admitted);
            scope.spawn(move || {
                let mut lease = self::lease(host, store).unwrap();
                loop {
                    match execute(host, lease, "DELETE FROM items WHERE 0", vec![]) {
                        Ok((next, _)) => {
                            admitted.fetch_add(1, Ordering::AcqRel);
                            lease = next;
                        }
                        Err(failure) => {
                            assert_eq!(
                                failure.issue,
                                DatabaseIssue::LimitExceeded(DatabaseLimit::Work)
                            );
                            break;
                        }
                    }
                }
            });
        }
    });
    assert_eq!(admitted.load(Ordering::Acquire), 100);
}

/// DB17: a journal that is a link is never written through: the file it names is unchanged.
#[test]
fn a_journal_that_is_a_link_is_never_written_through() {
    for hard in [false, true] {
        let folder = Folder::new();
        let mut host = host();
        let store = prepared(&mut host, &folder);
        let victim = folder.0.join("victim");
        std::fs::write(&victim, b"victim").unwrap();
        let journal = folder.0.join("orders.db-journal");
        if hard {
            std::fs::hard_link(&victim, &journal).unwrap();
        } else {
            std::os::unix::fs::symlink(&victim, &journal).unwrap();
        }
        // The link is refused when the session opens or when the write needs its journal.
        if let Ok(lease) = self::lease(&host, store)
            && let Ok((lease, _)) = execute(
                &host,
                lease,
                "INSERT INTO items (name) VALUES ('a')",
                vec![],
            )
        {
            host.database_release(lease, 1).unwrap();
        }
        assert_eq!(
            std::fs::read(&victim).unwrap(),
            b"victim",
            "hard link: {hard}"
        );
    }
}

/// A 100,000-row cursor runs to its end within a small native byte bound, and a storage total
/// shared by two databases stops growth in both, leaving each readable.
#[test]
fn a_long_cursor_stays_bounded_and_two_databases_share_a_storage_total() {
    let folder = Folder::new();
    let mut host = host();
    let small = DatabaseLimits {
        native_bytes: Some(8 << 20),
        ..DatabaseLimits::default()
    };
    let parent = grant(&mut host, &folder, actions(true, true, true, true), small);
    let store = host
        .narrow_database(
            parent,
            DatabaseNarrowing::Select {
                name: "orders.db".into(),
                create: true,
            },
        )
        .unwrap();
    host.database_migrate(store, plan(&[ITEMS]), true, SOON, &Cancellation::default())
        .unwrap()
        .unwrap_err();
    let lease = self::lease(&host, store).unwrap();
    let (lease, _) = execute(
        &host,
        lease,
        "WITH RECURSIVE n(x) AS (SELECT 1 UNION ALL SELECT x + 1 FROM n LIMIT 100000) \
         INSERT INTO items (name) SELECT 'item ' || x FROM n",
        vec![],
    )
    .unwrap();
    let cancellation = Cancellation::default();
    let mut cursor = host
        .database_query(
            lease,
            statement("SELECT id, name FROM items", vec![]),
            SOON,
            &cancellation,
            1,
            &mut budget(&cancellation),
        )
        .unwrap();
    let mut count = 0;
    loop {
        let (next, row) = host
            .database_next(cursor, SOON, &cancellation, 1, &mut budget(&cancellation))
            .unwrap();
        cursor = next;
        if row.is_none() {
            break;
        }
        count += 1;
    }
    assert_eq!(count, 100_000);
    let (lease, _) = host
        .database_finish(cursor, SOON, &cancellation, 1, &mut budget(&cancellation))
        .unwrap();
    host.database_release(lease, 1).unwrap();

    let folder = Folder::new();
    let mut host = self::host();
    let shared = DatabaseLimits {
        storage_total: Some(200_000),
        ..DatabaseLimits::default()
    };
    let parent = grant(&mut host, &folder, actions(true, true, true, true), shared);
    let mut stores = Vec::new();
    for name in ["a.db", "b.db"] {
        let store = host
            .narrow_database(
                parent,
                DatabaseNarrowing::Select {
                    name: name.into(),
                    create: true,
                },
            )
            .unwrap();
        host.database_migrate(store, plan(&[ITEMS]), true, SOON, &Cancellation::default())
            .unwrap()
            .unwrap_err();
        stores.push(store);
    }
    let fill = |store| {
        for _ in 0..1000 {
            let lease = self::lease(&host, store).unwrap();
            match execute(
                &host,
                lease,
                "INSERT INTO items (name) VALUES (?1)",
                vec![Parameter::Characters("x".repeat(2000))],
            ) {
                Ok((lease, _)) => {
                    host.database_release(lease, 1).unwrap();
                }
                Err(failure) => return failure.issue,
            }
        }
        DatabaseIssue::Unavailable
    };
    assert_eq!(
        fill(stores[0]),
        DatabaseIssue::LimitExceeded(DatabaseLimit::Storage)
    );
    assert_eq!(
        fill(stores[1]),
        DatabaseIssue::LimitExceeded(DatabaseLimit::Storage)
    );
    for store in stores {
        let lease = self::lease(&host, store).unwrap();
        let (lease, _) = rows(&host, lease, "SELECT count(*) FROM items").unwrap();
        host.database_release(lease, 1).unwrap();
    }
}

const PEER: &str = "RAVA_DATABASE_PEER";

/// Another process using the same database file through SQLite's own VFS.
#[test]
fn child_a_peer_process() {
    let Ok(task) = std::env::var(PEER) else {
        return;
    };
    let (mode, path) = task.split_once(':').unwrap();
    let connection = rusqlite::Connection::open(path).unwrap();
    match mode {
        "hold" => {
            connection
                .execute_batch("BEGIN IMMEDIATE; INSERT INTO items (name) VALUES ('peer')")
                .unwrap();
            println!("ready");
            std::thread::sleep(Duration::from_secs(60));
        }
        "try" => {
            connection.busy_timeout(Duration::ZERO).unwrap();
            let took = connection.execute_batch("BEGIN IMMEDIATE").is_ok();
            println!("{}", if took { "took" } else { "refused" });
        }
        "crash" => {
            connection
                .execute_batch(
                    "PRAGMA cache_size = 1; BEGIN IMMEDIATE; UPDATE items SET name = 'changed'",
                )
                .unwrap();
            // Ends without committing or closing, as a crash would: the journal stays hot.
            std::process::exit(0);
        }
        _ => unreachable!(),
    }
}

fn peer(mode: &str, database: &std::path::Path) -> std::process::Child {
    std::process::Command::new(std::env::current_exe().unwrap())
        .args([
            "database::tests::child_a_peer_process",
            "--exact",
            "--nocapture",
            "--test-threads",
            "1",
        ])
        .env(PEER, format!("{mode}:{}", database.display()))
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .spawn()
        .unwrap()
}

/// DB18: another process's write lock holds a writing transaction off until it ends, and a
/// hot journal a crashed process left is rolled back by a writing grant and refused as Storage
/// by a read-only one.
#[test]
fn locks_and_recovery_work_across_processes() {
    use std::io::BufRead;
    let folder = Folder::new();
    let mut host = host();
    let store = prepared(&mut host, &folder);
    let database = folder.0.join("orders.db");
    let mut holder = peer("hold", &database);
    let mut lines = std::io::BufReader::new(holder.stdout.take().unwrap()).lines();
    // The harness prints the test's name on the line the child's word ends.
    assert!(lines.any(|line| line.unwrap().ends_with("ready")));
    let cancellation = Cancellation::default();
    let writing = TransactionOptions {
        isolation: Isolation::Serializable,
        read_only: false,
    };
    let lease = self::lease(&host, store).unwrap();
    let soon = EffectiveWait::Until(Instant::now() + Duration::from_millis(300));
    let failure = host
        .database_begin(
            lease,
            writing,
            soon,
            &cancellation,
            1,
            &mut budget(&cancellation),
        )
        .unwrap_err();
    assert!(
        matches!(
            failure.issue,
            DatabaseIssue::Busy | DatabaseIssue::DeadlineExceeded
        ),
        "{failure:?}"
    );
    holder.kill().unwrap();
    holder.wait().unwrap();
    let lease = self::lease(&host, store).unwrap();
    let lease = host
        .database_begin(
            lease,
            writing,
            SOON,
            &cancellation,
            1,
            &mut budget(&cancellation),
        )
        .unwrap();
    let (lease, _) = execute(
        &host,
        lease,
        "WITH RECURSIVE n(x) AS (SELECT 1 UNION ALL SELECT x + 1 FROM n LIMIT 2000) \
         INSERT INTO items (name) SELECT printf('%.200d', x) FROM n",
        vec![],
    )
    .unwrap();
    let (lease, _) = host
        .database_end_transaction(
            lease,
            true,
            SOON,
            &cancellation,
            1,
            &mut budget(&cancellation),
        )
        .unwrap();
    host.database_close(lease, 1).unwrap();

    let crashed = peer("crash", &database).wait_with_output().unwrap();
    assert!(crashed.status.success());
    let journal = folder.0.join("orders.db-journal");
    assert!(
        std::fs::metadata(&journal).unwrap().len() > 0,
        "a hot journal"
    );
    let (_, reading) = existing(
        &mut host,
        &folder,
        "orders.db",
        actions(true, false, false, false),
        DatabaseLimits::default(),
    );
    let failure = one_row(&host, reading, "SELECT count(*) FROM items", vec![]).unwrap_err();
    assert_eq!(failure.issue, DatabaseIssue::Storage, "{failure:?}");
    let lease = self::lease(&host, store).unwrap();
    let (lease, found) = rows(
        &host,
        lease,
        "SELECT count(*) FROM items WHERE name = 'changed'",
    )
    .unwrap();
    assert_eq!(found[0].values[0], SqlValue::Integer(0));
    host.database_release(lease, 1).unwrap();
}

/// DB32: a database file that is damaged or is not a database gives a typed storage failure, and
/// no session is left behind.
#[test]
fn damaged_and_foreign_files_give_a_storage_failure_and_leave_no_session() {
    type Damage = (&'static str, fn(&std::path::Path));
    let damages: [Damage; 4] = [
        ("header overwritten", |path| {
            let mut bytes = std::fs::read(path).unwrap();
            bytes[..100].fill(0xA5);
            std::fs::write(path, bytes).unwrap();
        }),
        ("truncated to half", |path| {
            let bytes = std::fs::read(path).unwrap();
            std::fs::write(path, &bytes[..bytes.len() / 2]).unwrap();
        }),
        ("pages overwritten", |path| {
            let mut bytes = std::fs::read(path).unwrap();
            let page = 4096.min(bytes.len() / 4);
            for (index, byte) in bytes[page..].iter_mut().enumerate() {
                *byte = (index as u8).wrapping_mul(31).wrapping_add(7);
            }
            std::fs::write(path, bytes).unwrap();
        }),
        ("random bytes", |path| {
            let mut state = 0x9E37_79B9_7F4A_7C15u64;
            let bytes: Vec<u8> = (0..65_536)
                .map(|_| {
                    state ^= state << 13;
                    state ^= state >> 7;
                    state ^= state << 17;
                    state as u8
                })
                .collect();
            std::fs::write(path, bytes).unwrap();
        }),
    ];
    for (damage, apply) in damages {
        let folder = Folder::new();
        {
            let mut host = host();
            let store = prepared(&mut host, &folder);
            let mut lease = self::lease(&host, store).unwrap();
            for index in 0..400 {
                lease = execute(
                    &host,
                    lease,
                    "INSERT INTO items (name, price) VALUES (?1, ?2)",
                    vec![
                        Parameter::Characters(format!("item number {index} with a longer name")),
                        Parameter::Approximate(index as f64),
                    ],
                )
                .unwrap()
                .0;
            }
            host.database_release(lease, 1).unwrap();
        }
        apply(&folder.0.join("orders.db"));
        let mut host = host();
        let parent = grant(
            &mut host,
            &folder,
            actions(true, true, false, false),
            DatabaseLimits::default(),
        );
        let selected = host
            .narrow_database(
                parent,
                DatabaseNarrowing::Select {
                    name: "orders.db".into(),
                    create: false,
                },
            )
            .unwrap();
        let failure = match self::lease(&host, selected) {
            Err(failure) => failure,
            Ok(lease) => rows(&host, lease, "SELECT count(*), sum(price) FROM items")
                .and_then(|(lease, _)| {
                    execute(&host, lease, "UPDATE items SET price = price + 1", vec![])
                })
                .map(|(lease, _)| {
                    host.database_release(lease, 1).unwrap();
                })
                .unwrap_err(),
        };
        assert_eq!(
            failure.issue,
            DatabaseIssue::Storage,
            "{damage}: {failure:?}"
        );
        let code = failure.code.as_deref().unwrap_or_default();
        assert!(
            code.starts_with("SQLITE_CORRUPT") || code.starts_with("SQLITE_NOTADB"),
            "{damage}: {failure:?}"
        );
        let pool = &host.databases.grants[&parent.index].pool;
        let state = pool.state.lock().unwrap();
        assert!(state.live == 0 && state.idle.is_empty(), "{damage}");
    }
}

/// DB32: a thousand statements of seeded garbage are each refused or run, with a commitment the
/// failure can state, and the database still answers afterwards.
#[test]
fn a_thousand_garbage_statements_leave_the_database_answering() {
    const WORDS: [&str; 24] = [
        "SELECT", "INSERT", "UPDATE", "DELETE", "FROM", "INTO", "VALUES", "WHERE", "items", "name",
        "price", "id", "(", ")", ",", "*", "=", "'x'", "1", "?1", "NULL", "AND", ";", "--",
    ];
    let folder = Folder::new();
    let mut host = host();
    let store = prepared(&mut host, &folder);
    let mut state = 0x2545_F491_4F6C_DD1Du64;
    let mut next = || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state
    };
    let (mut refused, mut ran) = (0, 0);
    for _ in 0..1000 {
        let length = 1 + next() % 9;
        let sql = (0..length)
            .map(|_| match next() % 5 {
                0 => char::from_u32(0x20 + (next() % 0x5F) as u32)
                    .unwrap()
                    .to_string(),
                _ => WORDS[(next() % WORDS.len() as u64) as usize].to_string(),
            })
            .collect::<Vec<_>>()
            .join(" ");
        let lease = self::lease(&host, store).unwrap();
        let parameters = if sql.contains("?1") {
            vec![Parameter::Integer(1)]
        } else {
            vec![]
        };
        match execute(&host, lease, &sql, parameters) {
            Ok((lease, _)) => {
                ran += 1;
                host.database_release(lease, 1).unwrap();
            }
            Err(failure) => {
                refused += 1;
                assert!(
                    matches!(
                        failure.commitment,
                        Commitment::NotSubmitted | Commitment::RolledBack
                    ),
                    "{sql:?}: {failure:?}"
                );
            }
        }
    }
    assert_eq!(refused + ran, 1000);
    assert!(refused > 900, "{refused} refused");
    let lease = self::lease(&host, store).unwrap();
    let (lease, answer) = rows(&host, lease, "SELECT 1").unwrap();
    assert_eq!(answer.len(), 1);
    host.database_release(lease, 1).unwrap();
    // Every live session is an idle one kept for reuse: no lease holds one.
    let pool = &host.databases.grants[&store.index].pool;
    let state = pool.state.lock().unwrap();
    assert!(state.live == state.idle.len() && state.live <= 1);
}

/// A statement SQLite cannot read reports the byte where it found the error; a constraint
/// failure has no such byte.
#[test]
fn a_refused_statement_reports_where_sqlite_found_the_error() {
    let folder = Folder::new();
    let mut host = host();
    let store = prepared(&mut host, &folder);
    let lease = self::lease(&host, store).unwrap();
    let failure = execute(&host, lease, "SELECT name FRM items", vec![]).unwrap_err();
    assert_eq!(
        failure.issue,
        DatabaseIssue::InvalidStatement,
        "{failure:?}"
    );
    // `FRM` reads as an alias of `name`, so SQLite stops at `items`.
    assert_eq!(failure.sql_offset, Some(16), "{failure:?}");
    let lease = self::lease(&host, store).unwrap();
    let failure = execute(
        &host,
        lease,
        "INSERT INTO items (name) VALUES (NULL)",
        vec![],
    )
    .unwrap_err();
    assert_eq!(failure.issue, DatabaseIssue::Constraint, "{failure:?}");
    assert_eq!(failure.sql_offset, None);
}

/// Closing one session's file must not release the locks another session of the same process
/// holds on that file: POSIX locks belong to the process, and closing any descriptor of the file
/// drops them all.
#[test]
fn a_discarded_session_leaves_another_sessions_lock_in_place() {
    let folder = Folder::new();
    let mut host = host();
    let store = prepared(&mut host, &folder);
    let database = folder.0.join("orders.db");
    let cancellation = Cancellation::default();
    let writing = TransactionOptions {
        isolation: Isolation::Serializable,
        read_only: false,
    };
    let holding = self::lease(&host, store).unwrap();
    let holding = host
        .database_begin(
            holding,
            writing,
            SOON,
            &cancellation,
            1,
            &mut budget(&cancellation),
        )
        .unwrap();
    let (holding, _) = execute(
        &host,
        holding,
        "INSERT INTO items (name) VALUES ('held')",
        vec![],
    )
    .unwrap();
    let peer_takes_the_lock = || {
        let output = peer("try", &database).wait_with_output().unwrap();
        let text = String::from_utf8_lossy(&output.stdout).into_owned();
        assert!(text.contains("refused") || text.contains("took"), "{text}");
        text.contains("took")
    };
    assert!(!peer_takes_the_lock());
    // A second session on the same file opens, fails a statement and is discarded.
    let other = self::lease(&host, store).unwrap();
    assert!(execute(&host, other, "SELECT nothing FROM nowhere", vec![]).is_err());
    assert!(!peer_takes_the_lock());
    let (holding, _) = host
        .database_end_transaction(
            holding,
            false,
            SOON,
            &cancellation,
            1,
            &mut budget(&cancellation),
        )
        .unwrap();
    host.database_close(holding, 1).unwrap();
}

#[test]
fn a_default_reaching_the_clock_randomness_or_history_is_refused() {
    use super::sqlite::forbidden_default;
    for refused in [
        "CURRENT_TIMESTAMP",
        "current_date",
        "(random())",
        "(  RandomBlob (4))",
        "(last_insert_rowid())",
        "(\"datetime\"('now'))",
        "([julianday]('now'))",
        "(abs(changes()))",
        // SQLite keeps a default's comments, and a quote inside one must not hide what follows.
        "/* ' */ random()",
        "-- '\n random()",
        "/* \" */ random()",
        "/*[*/ datetime('now')",
        "/* ` */ (unixepoch())",
        // Text the scanner cannot close is refused rather than read past.
        "'unclosed",
        "/* unclosed",
        "\"unclosed",
        "[unclosed",
    ] {
        assert!(forbidden_default(refused), "{refused:?}");
    }
    for admitted in [
        "0",
        "-1.5",
        "'date'",
        "'it''s random()'",
        "x'00ff'",
        "NULL",
        "TRUE",
        "(1 + 2)",
        "(abs(-3))",
        "('a' || 'b')",
        "(1 /* random() */)",
        "-- datetime('now')\n 2",
    ] {
        assert!(!forbidden_default(admitted), "{admitted}");
    }
    // A migration that makes such a default is refused, and nothing of it remains.
    let folder = Folder::new();
    let mut host = host();
    let store = prepared(&mut host, &folder);
    let cancellation = Cancellation::default();
    let stamped = plan(&[
        ITEMS,
        (
            "stamped",
            "CREATE TABLE stamped (x INTEGER, at TEXT DEFAULT CURRENT_TIMESTAMP)",
        ),
    ]);
    let failure = host
        .database_migrate(store, stamped, true, SOON, &cancellation)
        .unwrap_err();
    assert!(format!("{failure:?}").contains("Denied"), "{failure:?}");
    let commented = plan(&[
        ITEMS,
        (
            "commented",
            "CREATE TABLE commented (x INTEGER, r INTEGER DEFAULT (/* ' */ random()))",
        ),
    ]);
    let failure = host
        .database_migrate(store, commented, true, SOON, &cancellation)
        .unwrap_err();
    assert!(format!("{failure:?}").contains("Denied"), "{failure:?}");
    let constant = plan(&[
        ITEMS,
        (
            "constant",
            "CREATE TABLE constant (x INTEGER, label TEXT DEFAULT 'random')",
        ),
    ]);
    host.database_migrate(store, constant, true, SOON, &cancellation)
        .unwrap()
        .unwrap_err();
    // A database made elsewhere with such a default is refused when a session opens on it.
    let foreign = rusqlite::Connection::open(folder.0.join("foreign.db")).unwrap();
    foreign
        .execute_batch("CREATE TABLE t (x INTEGER, r INTEGER DEFAULT (random()))")
        .unwrap();
    drop(foreign);
    let (_, selected) = existing(
        &mut host,
        &folder,
        "foreign.db",
        actions(true, true, false, false),
        DatabaseLimits::default(),
    );
    assert_eq!(
        self::lease(&host, selected).unwrap_err().issue,
        DatabaseIssue::Denied
    );
}

#[test]
fn the_linked_engine_has_the_recorded_compile_options() {
    assert!(super::sqlite_vfs::recorded_engine());
    // The linked engine is the one the SQLite record names.
    let record: serde_json::Value = serde_json::from_slice(
        &std::fs::read(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../stdlib/backends.json"
        ))
        .unwrap(),
    )
    .unwrap();
    let engine = record["backends"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["crate"] == "libsqlite3-sys")
        .unwrap()["engine"]
        .clone();
    assert_eq!(
        Some(super::sqlite_vfs::linked_source_id().as_str()),
        engine["source_id"].as_str()
    );
    let config = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../.cargo/config.toml"
    ))
    .unwrap();
    assert!(
        config.contains(&format!("LIBSQLITE3_FLAGS = \"{}\"", super::SQLITE_FLAGS)),
        "the workspace's Cargo configuration carries SQLITE_FLAGS"
    );
}

/// Every session asks the drive itself to flush a commit (`fullfsync`): on macOS a plain `fsync`
/// leaves the data in the drive's cache.
#[test]
fn every_session_flushes_commits_to_the_drive() {
    let folder = Folder::new();
    let mut host = host();
    let store = prepared(&mut host, &folder);
    let cancellation = Cancellation::default();
    let operation = DatabaseOperation::Migrate;
    let state = host.database_state(store, operation).unwrap();
    let (name, create) = match (&state.selected, state.policy.single()) {
        (Some((name, create)), _) => (name.clone(), *create),
        (None, Some(name)) => (name.to_owned(), false),
        (None, None) => unreachable!("the grant selects one database"),
    };
    let active = host.file_active(store, Kind::Database).unwrap();
    let mut session = host
        .database_session(
            &state,
            name,
            create,
            SOON,
            &cancellation,
            &active,
            operation,
        )
        .unwrap();
    let fullfsync = session
        .migrate(
            Instant::now() + Duration::from_secs(10),
            &|| false,
            |migrator| migrator.count("PRAGMA fullfsync"),
        )
        .unwrap()
        .unwrap();
    assert_eq!(fullfsync, 1);
    let _ = session.discard(None);
}
