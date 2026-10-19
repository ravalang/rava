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
        assert!(
            matches!(
                failure.issue,
                DatabaseIssue::Denied | DatabaseIssue::InvalidStatement
            ),
            "{sql}: {failure:?}"
        );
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
