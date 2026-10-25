//! `Rava.Database`: leases, cursors, transactions and migrations over a database grant, the
//! pure row helpers, and narrowing. The host checks rights and runs SQLite; these kernels
//! convert values and keep each lease and cursor in this runtime's handle table.
use super::*;
use num_traits::ToPrimitive;
use rava_host::database::{
    CloseReceipt, Column as HostColumn, CommandReceipt, Commitment, DatabaseFailure, DatabaseIssue,
    DatabaseLimit, DatabaseNarrowing, DatabaseOperation, Isolation, Parameter, Row, SqlType,
    SqlValue, Statement, TransactionOptions,
    migrations::{
        Migration, MigrationFailure, MigrationIssue, MigrationPlan, MigrationRecord,
        MigrationReport, MigrationStatus,
    },
};
use rava_host::database_policy::DatabaseActions;
use rava_host::extensions::ResourceRef;
use rava_host::{EffectiveWait, Kind};

const SQL_TYPES: [SqlType; 6] = [
    SqlType::Boolean,
    SqlType::Integer,
    SqlType::Decimal,
    SqlType::Approximate,
    SqlType::Characters,
    SqlType::Binary,
];

fn limit_name(limit: DatabaseLimit) -> &'static str {
    match limit {
        DatabaseLimit::SqlBytes => "SqlBytes",
        DatabaseLimit::Parameters => "Parameters",
        DatabaseLimit::Columns => "Columns",
        DatabaseLimit::ValueBytes => "ValueBytes",
        DatabaseLimit::RowBytes => "RowBytes",
        DatabaseLimit::Rows => "Rows",
        DatabaseLimit::ResultBytes => "ResultBytes",
        DatabaseLimit::NativeBytes => "NativeBytes",
        DatabaseLimit::Work => "Work",
        DatabaseLimit::Pool => "Pool",
        DatabaseLimit::Migrations => "Migrations",
        DatabaseLimit::Storage => "Storage",
    }
}

fn commitment_name(commitment: Commitment) -> &'static str {
    match commitment {
        Commitment::NotSubmitted => "NotSubmitted",
        Commitment::InTransaction => "InTransaction",
        Commitment::Committed => "Committed",
        Commitment::RolledBack => "RolledBack",
        Commitment::Unknown => "Unknown",
    }
}

impl Runtime {
    pub(super) fn database_operation(
        &mut self,
        code: u32,
        args: &[(u64, u32)],
        out: u32,
    ) -> Result<u64, RuntimeError> {
        let kinds: Vec<_> = args.iter().map(|p| p.1).collect();
        rava_core::database::validate_operation(self, code, &kinds, out)
            .map_err(|e| RuntimeError::Verification(Box::new(e)))?;
        let op = rava_core::database::OPERATIONS
            .iter()
            .find(|op| op.code == code)
            .ok_or(RuntimeError::InvalidKind)?;
        let allowed = self.effect_frames.last().copied().unwrap_or(0);
        if op.effects & !allowed != 0 {
            return Err(RuntimeError::Host(rava_host::HostError::effects(
                op.name,
                effect_names(op.effects),
                effect_names(allowed),
            )));
        }
        self.tick()?;
        match code {
            418 => self.database_lease(args, out),
            419..=428 => self.database_owner_operation(code, args, out),
            429..=435 => self.database_row_operation(code, args, out),
            436 | 437 => self.database_migration(code == 437, args, out),
            438..=440 => self.database_narrowing(code, args, out),
            _ => Err(RuntimeError::InvalidKind),
        }
    }

    /// An Index value: a record holding a Nat, which holds the number.
    fn database_index(&self, value: u64, kind: u32) -> Result<usize, RuntimeError> {
        let nat = self.rf(value, kind, 0)?;
        Ok(self
            .ri(nat, self.field_kind(kind, 0)?)?
            .to_usize()
            .unwrap_or(usize::MAX))
    }

    /// A String value's text; a String is a string handle, not a record.
    fn database_text(&mut self, value: u64, _kind: u32) -> Result<String, RuntimeError> {
        let n = self.get_string(value)?.len();
        self.codec_work(n)?;
        self.temporary(n, 1)?;
        Ok(self.get_string(value)?.to_owned())
    }

    /// The deadline a wait gives, or the issue a wait the host cannot honour gives.
    fn database_wait(
        &self,
        value: u64,
        kind: u32,
    ) -> Result<Result<EffectiveWait, DatabaseIssue>, RuntimeError> {
        Ok(self
            .io_wait(value, kind)?
            .map_err(|_| DatabaseIssue::InvalidWait))
    }

    /// A `DatabaseIssue` value.
    fn database_issue(&mut self, kind: u32, issue: DatabaseIssue) -> Result<u64, RuntimeError> {
        rava_core::standard::validate_pattern(
            self,
            &rava_core::resources::Pattern::parse("Rava.Database.DatabaseIssue"),
            kind,
        )
        .map_err(|e| RuntimeError::Verification(Box::new(e)))?;
        let indexed = |runtime: &mut Self, name: &str, at: usize| {
            let case = runtime
                .variant_schema(kind)?
                .cases
                .iter()
                .position(|c| c.name == name)
                .ok_or(RuntimeError::InvalidKind)?;
            let index = runtime.string_new_index(runtime.payload_kind(kind, case)?, at)?;
            runtime.tagged(kind, case, index)
        };
        match issue {
            DatabaseIssue::ParameterType(at) => indexed(self, "ParameterType", at),
            DatabaseIssue::OutOfRange(at) => indexed(self, "OutOfRange", at),
            DatabaseIssue::UnsupportedType(at) => indexed(self, "UnsupportedType", at),
            DatabaseIssue::InvalidEncoding(at) => indexed(self, "InvalidEncoding", at),
            DatabaseIssue::LimitExceeded(limit) => {
                let case = self
                    .variant_schema(kind)?
                    .cases
                    .iter()
                    .position(|c| c.name == "LimitExceeded")
                    .ok_or(RuntimeError::InvalidKind)?;
                let limit_kind = self.payload_kind(kind, case)?;
                let limit = self.named_case(limit_kind, limit_name(limit), 0)?;
                self.tagged(kind, case, limit)
            }
            other => self.named_case(kind, &format!("{other:?}"), 0),
        }
    }

    /// A `DatabaseFailure` value: its issue and context.
    fn database_failure_value(
        &mut self,
        kind: u32,
        failure: &DatabaseFailure,
    ) -> Result<u64, RuntimeError> {
        let issue_kind = self.field_kind(kind, 0)?;
        let context_kind = self.field_kind(kind, 1)?;
        let issue = self.database_issue(issue_kind, failure.issue)?;
        let operation = self.named_case(
            self.field_kind(context_kind, 0)?,
            &format!("{:?}", failure.operation),
            0,
        )?;
        let driver = self.named_case(self.field_kind(context_kind, 1)?, "SQLite", 0)?;
        let commitment = self.named_case(
            self.field_kind(context_kind, 2)?,
            commitment_name(failure.commitment),
            0,
        )?;
        let delivered = self.natural(
            self.field_kind(context_kind, 3)?,
            failure.delivered_rows as usize,
        )?;
        let code_kind = self.field_kind(context_kind, 4)?;
        let code = match &failure.code {
            Some(code) => {
                let text = self.allocate_string(code.clone())?;
                self.tagged(code_kind, 0, text)?
            }
            None => self.new_variant(code_kind, 1, 0, NO_PAYLOAD)?,
        };
        let offset_kind = self.field_kind(context_kind, 5)?;
        let sql_offset = match failure.sql_offset {
            Some(offset) => {
                let offset = self.natural(self.payload_kind(offset_kind, 0)?, offset as usize)?;
                self.tagged(offset_kind, 0, offset)?
            }
            None => self.new_variant(offset_kind, 1, 0, NO_PAYLOAD)?,
        };
        // A failure whose call has no line in the program's own source (none is known before
        // the program's first instruction) names no source and line zero.
        let origin_kind = self.field_kind(context_kind, 6)?;
        let found = self.failure_origin();
        let (source, line, column) = found.map_or((String::new(), 0, 0), |found| {
            (found.source, found.line, found.column)
        });
        let source = self.allocate_string(source)?;
        let line = self.natural(self.field_kind(origin_kind, 1)?, line)?;
        let column = self.natural(self.field_kind(origin_kind, 2)?, column)?;
        let origin = self.build_record(origin_kind, &[source, line, column])?;
        let cleanup_kind = self.field_kind(context_kind, 7)?;
        let cleanup_element = self.list_shape(cleanup_kind)?.1;
        let mut cleanups = Vec::new();
        for item in &failure.cleanup {
            let phase = self.named_case(
                self.field_kind(cleanup_element, 0)?,
                &format!("{:?}", item.phase),
                0,
            )?;
            let reason = self.database_issue(self.field_kind(cleanup_element, 1)?, item.reason)?;
            cleanups.push(self.build_record(cleanup_element, &[phase, reason])?);
        }
        let cleanup = self.build_list(cleanup_kind, &cleanups)?;
        let context = self.build_record(
            context_kind,
            &[
                operation, driver, commitment, delivered, code, sql_offset, origin, cleanup,
            ],
        )?;
        self.build_record(kind, &[issue, context])
    }

    fn database_failed(&mut self, out: u32, failure: DatabaseFailure) -> Result<u64, RuntimeError> {
        let kind = self.payload_kind(out, 1)?;
        let value = self.database_failure_value(kind, &failure)?;
        self.tagged(out, 1, value)
    }

    fn database_refused(
        &mut self,
        out: u32,
        operation: DatabaseOperation,
        issue: DatabaseIssue,
    ) -> Result<u64, RuntimeError> {
        self.database_failed(out, DatabaseFailure::new(operation, issue))
    }

    /// A statement value as the host takes it.
    fn database_statement(&mut self, value: u64, kind: u32) -> Result<Statement, RuntimeError> {
        let sql = self.database_text(self.rf(value, kind, 0)?, self.field_kind(kind, 0)?)?;
        let list_kind = self.field_kind(kind, 1)?;
        let element = self.list_shape(list_kind)?.1;
        let mut parameters = Vec::new();
        for (index, item) in self
            .list_values(self.rf(value, kind, 1)?, list_kind)?
            .into_iter()
            .enumerate()
        {
            let node = self.variant(item, element)?;
            let (case, payload) = (node.case, node.payload);
            let payload_kind = self.payload_kind(element, case).unwrap_or(NO_PAYLOAD);
            let parameter = match (case, payload) {
                (0, Some(sql_type)) => {
                    let case = self.variant(sql_type, payload_kind)?.case;
                    Parameter::Null(*SQL_TYPES.get(case).ok_or(RuntimeError::InvalidKind)?)
                }
                (1, Some(flag)) => Parameter::Boolean(flag != 0),
                // An Int is a number handle; Nat, Index and Float64 wrap one.
                (2, Some(number)) => match self.get(number)?.to_i64() {
                    Some(value) => Parameter::Integer(value),
                    // An integer beyond 64 bits cannot be bound; the host refuses it by index.
                    None => Parameter::Decimal(format!("out of range at {index}")),
                },
                (3, Some(_)) => Parameter::Decimal(String::new()),
                (4, Some(float)) => Parameter::Approximate(self.float(float, payload_kind)?),
                (5, Some(text)) => Parameter::Characters(self.database_text(text, payload_kind)?),
                (6, Some(bytes)) => Parameter::Binary(self.byte_data(bytes, payload_kind)?),
                _ => return Err(RuntimeError::InvalidKind),
            };
            parameters.push(parameter);
        }
        Ok(Statement { sql, parameters })
    }

    /// An integer parameter beyond 64 bits, which SQLite cannot bind.
    fn database_unbindable(statement: &Statement) -> Option<usize> {
        statement.parameters.iter().position(|parameter| {
            matches!(parameter, Parameter::Decimal(text) if text.starts_with("out of range"))
        })
    }

    fn database_cell(&mut self, kind: u32, value: &SqlValue) -> Result<u64, RuntimeError> {
        let named = |runtime: &mut Self, name: &str| {
            runtime
                .variant_schema(kind)?
                .cases
                .iter()
                .position(|c| c.name == name)
                .ok_or(RuntimeError::InvalidKind)
        };
        match value {
            SqlValue::Null => self.named_case(kind, "Null", 0),
            SqlValue::Boolean(flag) => {
                let case = named(self, "Boolean")?;
                self.tagged(kind, case, u64::from(*flag))
            }
            SqlValue::Integer(number) => {
                let case = named(self, "Integer")?;
                let value = self.allocate(BigInt::from(*number))?;
                self.tagged(kind, case, value)
            }
            SqlValue::Approximate(float) => {
                let case = named(self, "Approximate")?;
                let value = self.wrapped_float(self.payload_kind(kind, case)?, *float)?;
                self.tagged(kind, case, value)
            }
            SqlValue::Characters(text) => {
                let case = named(self, "Characters")?;
                self.codec_work(text.len())?;
                let value = self.allocate_string(text.clone())?;
                self.tagged(kind, case, value)
            }
            SqlValue::Binary(bytes) => {
                let case = named(self, "Binary")?;
                let value = self.wrapped_bytes(self.payload_kind(kind, case)?, bytes)?;
                self.tagged(kind, case, value)
            }
            // SQLite returns no decimal cells.
            SqlValue::Decimal(_) => Err(RuntimeError::InvalidKind),
        }
    }

    fn database_row(&mut self, kind: u32, row: &Row) -> Result<u64, RuntimeError> {
        let columns_kind = self.field_kind(kind, 0)?;
        let column_kind = self.list_shape(columns_kind)?.1;
        let values_kind = self.field_kind(kind, 1)?;
        let value_kind = self.list_shape(values_kind)?.1;
        let mut columns = self.vector(row.columns.len())?;
        for HostColumn { name, native_type } in &row.columns {
            let name = self.allocate_string(name.clone())?;
            let native = self.allocate_string(native_type.clone())?;
            columns.push(self.build_record(column_kind, &[name, native])?);
        }
        let mut values = self.vector(row.values.len())?;
        for value in &row.values {
            values.push(self.database_cell(value_kind, value)?);
        }
        let columns = self.build_list(columns_kind, &columns)?;
        let values = self.build_list(values_kind, &values)?;
        self.build_record(kind, &[columns, values])
    }

    fn database_receipt(
        &mut self,
        kind: u32,
        receipt: CommandReceipt,
    ) -> Result<u64, RuntimeError> {
        let affected_kind = self.field_kind(kind, 0)?;
        let affected = match receipt.affected {
            Some(count) => {
                let count = self.natural(self.payload_kind(affected_kind, 0)?, count as usize)?;
                self.tagged(affected_kind, 0, count)?
            }
            None => self.new_variant(affected_kind, 1, 0, NO_PAYLOAD)?,
        };
        let commitment = self.named_case(
            self.field_kind(kind, 1)?,
            commitment_name(receipt.commitment),
            0,
        )?;
        self.build_record(kind, &[affected, commitment])
    }

    fn database_close_receipt(
        &mut self,
        kind: u32,
        receipt: CloseReceipt,
    ) -> Result<u64, RuntimeError> {
        let commitment = self.named_case(
            self.field_kind(kind, 1)?,
            commitment_name(receipt.transaction),
            0,
        )?;
        self.build_record(kind, &[u64::from(receipt.reused), commitment])
    }

    /// A lease or cursor value naming `token`, charged like a stream until it settles.
    pub(super) fn database_owner_value(
        &mut self,
        kind: u32,
        token: ResourceRef,
        bytes: usize,
    ) -> Result<u64, RuntimeError> {
        let slot = self.files_resource_slot()?;
        self.collection_temporary = self.collection_temporary.saturating_add(bytes);
        let mut handle = None;
        let result = (|| {
            self.collection_temporary = self
                .collection_temporary
                .checked_sub(bytes)
                .ok_or(RuntimeError::InvalidKind)?;
            self.charged_bytes = self.revised_charge(0, bytes)?;
            let value = self.io_value(kind, token)?;
            let (id, _) = self.io_resource(value, kind)?;
            handle = Some(id);
            self.file_resource_charges[slot] = (id, bytes);
            Ok(value)
        })();
        if result.is_err() {
            self.host.discard_file_resource(token, self.resource_task);
            if let Some(id) = handle {
                self.io_handles.remove(&id);
                self.files_release_charge(id);
            }
        }
        result
    }

    /// Forget a consumed lease or cursor in this runtime.
    fn database_consume(&mut self, value: u64, kind: u32) -> Result<ResourceRef, RuntimeError> {
        let (handle, token) = self.io_resource(value, kind)?;
        self.io_handles.remove(&handle);
        self.files_release_charge(handle);
        Ok(token)
    }

    /// `lease database`.
    fn database_lease(&mut self, args: &[(u64, u32)], out: u32) -> Result<u64, RuntimeError> {
        let operation = DatabaseOperation::Acquire;
        let grant = match self.grant_value(args[0].0, args[0].1, Kind::Database) {
            Ok(grant) => grant,
            Err(_) => return self.database_refused(out, operation, DatabaseIssue::Denied),
        };
        let wait = match self.database_wait(args[1].0, args[1].1)? {
            Ok(wait) => wait,
            Err(issue) => return self.database_refused(out, operation, issue),
        };
        let cancellation = self.task_cancellation();
        let task = self.resource_task;
        let leased = self.host_resource_call(4096, "database", |h, b| {
            Ok((
                h.database_lease(grant, wait, &cancellation, task, b),
                b.bytes,
            ))
        })?;
        match leased {
            Ok((Ok(token), bytes)) => {
                let value = self.database_owner_value(self.payload_kind(out, 0)?, token, bytes)?;
                self.tagged(out, 0, value)
            }
            Ok((Err(failure), _)) => self.database_failed(out, failure),
            Err(_) => self.database_refused(out, operation, DatabaseIssue::Denied),
        }
    }

    /// The operations that consume a lease or a cursor.
    fn database_owner_operation(
        &mut self,
        code: u32,
        args: &[(u64, u32)],
        out: u32,
    ) -> Result<u64, RuntimeError> {
        let task = self.resource_task;
        let cancellation = self.task_cancellation();
        let owner_at = match code {
            419 | 420 => 1,
            _ => 0,
        };
        let (owner, owner_kind) = args[owner_at];
        let token = self.database_consume(owner, owner_kind)?;
        let wait_at = match code {
            419 | 420 | 424 => Some(2),
            421 | 422 | 425..=427 => Some(1),
            _ => None,
        };
        let wait = match wait_at {
            Some(at) => match self.database_wait(args[at].0, args[at].1)? {
                Ok(wait) => wait,
                Err(issue) => {
                    // The consumed owner is settled before the failure returns.
                    let _ = self.host.database_close(token, task);
                    return self.database_refused(out, DatabaseOperation::Execute, issue);
                }
            },
            None => EffectiveWait::Unbounded,
        };
        let success_kind = self.payload_kind(out, 0)?;
        match code {
            419 | 420 => {
                let statement = self.database_statement(args[0].0, args[0].1)?;
                let operation = if code == 419 {
                    DatabaseOperation::Execute
                } else {
                    DatabaseOperation::Query
                };
                if let Some(index) = Self::database_unbindable(&statement) {
                    let _ = self.host.database_close(token, task);
                    return self.database_refused(out, operation, DatabaseIssue::OutOfRange(index));
                }
                let result = self.host_resource_call(4096, "database", |h, b| {
                    Ok((
                        if code == 419 {
                            h.database_execute(token, statement, wait, &cancellation, task, b)
                                .map(|(lease, receipt)| (lease, Some(receipt)))
                        } else {
                            h.database_query(token, statement, wait, &cancellation, task, b)
                                .map(|cursor| (cursor, None))
                        },
                        b.bytes,
                    ))
                })?;
                match result {
                    Ok((Ok((next, Some(receipt))), bytes)) => {
                        let lease = self.database_owner_value(
                            self.field_kind(success_kind, 0)?,
                            next,
                            bytes,
                        )?;
                        let receipt =
                            self.database_receipt(self.field_kind(success_kind, 1)?, receipt)?;
                        let value = self.build_record(success_kind, &[lease, receipt])?;
                        self.tagged(out, 0, value)
                    }
                    Ok((Ok((next, None)), bytes)) => {
                        let cursor = self.database_owner_value(success_kind, next, bytes)?;
                        self.tagged(out, 0, cursor)
                    }
                    Ok((Err(failure), _)) => self.database_failed(out, failure),
                    Err(_) => self.database_refused(out, operation, DatabaseIssue::Denied),
                }
            }
            421 => {
                let result = self.host_resource_call(4096, "database", |h, b| {
                    Ok((
                        h.database_next(token, wait, &cancellation, task, b),
                        b.bytes,
                    ))
                })?;
                match result {
                    Ok((Ok((cursor, row)), bytes)) => {
                        let cursor = self.database_owner_value(
                            self.field_kind(success_kind, 0)?,
                            cursor,
                            bytes,
                        )?;
                        let option_kind = self.field_kind(success_kind, 1)?;
                        let row = match row {
                            Some(row) => {
                                let row =
                                    self.database_row(self.payload_kind(option_kind, 0)?, &row)?;
                                self.tagged(option_kind, 0, row)?
                            }
                            None => self.new_variant(option_kind, 1, 0, NO_PAYLOAD)?,
                        };
                        let value = self.build_record(success_kind, &[cursor, row])?;
                        self.tagged(out, 0, value)
                    }
                    Ok((Err(failure), _)) => self.database_failed(out, failure),
                    Err(_) => {
                        self.database_refused(out, DatabaseOperation::Next, DatabaseIssue::Denied)
                    }
                }
            }
            422 | 425 | 426 => {
                let result = self.host_resource_call(4096, "database", |h, b| {
                    Ok((
                        match code {
                            422 => h.database_finish(token, wait, &cancellation, task, b),
                            _ => h.database_end_transaction(
                                token,
                                code == 425,
                                wait,
                                &cancellation,
                                task,
                                b,
                            ),
                        },
                        b.bytes,
                    ))
                })?;
                match result {
                    Ok((Ok((lease, receipt)), bytes)) => {
                        let lease = self.database_owner_value(
                            self.field_kind(success_kind, 0)?,
                            lease,
                            bytes,
                        )?;
                        let receipt =
                            self.database_receipt(self.field_kind(success_kind, 1)?, receipt)?;
                        let value = self.build_record(success_kind, &[lease, receipt])?;
                        self.tagged(out, 0, value)
                    }
                    Ok((Err(failure), _)) => self.database_failed(out, failure),
                    Err(_) => {
                        self.database_refused(out, DatabaseOperation::Finish, DatabaseIssue::Denied)
                    }
                }
            }
            424 => {
                let (options, options_kind) = args[1];
                let isolation_kind = self.field_kind(options_kind, 0)?;
                let case = self
                    .variant(self.rf(options, options_kind, 0)?, isolation_kind)?
                    .case;
                let isolation = match case {
                    0 => Isolation::ReadCommitted,
                    1 => Isolation::RepeatableRead,
                    _ => Isolation::Serializable,
                };
                let read_only = self.rf(options, options_kind, 1)? != 0;
                let options = TransactionOptions {
                    isolation,
                    read_only,
                };
                let result = self.host_resource_call(4096, "database", |h, b| {
                    Ok((
                        h.database_begin(token, options, wait, &cancellation, task, b),
                        b.bytes,
                    ))
                })?;
                match result {
                    Ok((Ok(lease), bytes)) => {
                        let lease = self.database_owner_value(success_kind, lease, bytes)?;
                        self.tagged(out, 0, lease)
                    }
                    Ok((Err(failure), _)) => self.database_failed(out, failure),
                    Err(_) => {
                        self.database_refused(out, DatabaseOperation::Begin, DatabaseIssue::Denied)
                    }
                }
            }
            423 | 427 | 428 => {
                let result = match code {
                    423 => self.host.database_abandon(token, task),
                    427 => self.host.database_release(token, task),
                    _ => self.host.database_close(token, task),
                };
                match result {
                    Ok(receipt) => {
                        let value = self.database_close_receipt(success_kind, receipt)?;
                        self.tagged(out, 0, value)
                    }
                    Err(failure) => self.database_failed(out, failure),
                }
            }
            _ => Err(RuntimeError::InvalidKind),
        }
    }

    /// The pure row helpers.
    fn database_row_operation(
        &mut self,
        code: u32,
        args: &[(u64, u32)],
        out: u32,
    ) -> Result<u64, RuntimeError> {
        // `Outcome of T because RowFailure`, or a RowFailure for `at database column`.
        let row_failure = |runtime: &mut Self,
                           failure_kind: u32,
                           issue: &str,
                           payload: u64,
                           at: Option<usize>| {
            let issue_kind = runtime.field_kind(failure_kind, 0)?;
            let issue = runtime.named_case(issue_kind, issue, payload)?;
            let context_kind = runtime.field_kind(failure_kind, 1)?;
            let option_kind = runtime.field_kind(context_kind, 0)?;
            let at = match at {
                Some(at) => {
                    let index =
                        runtime.string_new_index(runtime.payload_kind(option_kind, 0)?, at)?;
                    runtime.tagged(option_kind, 0, index)?
                }
                None => runtime.new_variant(option_kind, 1, 0, NO_PAYLOAD)?,
            };
            let context = runtime.build_record(context_kind, &[at])?;
            runtime.build_record(failure_kind, &[issue, context])
        };
        if code == 435 {
            let [(index, index_kind), (failure, failure_kind)] =
                args.try_into().map_err(|_| RuntimeError::InvalidKind)?;
            let at = self.database_index(index, index_kind)?;
            let reason = self.rf(failure, failure_kind, 0)?;
            let context_kind = self.field_kind(failure_kind, 1)?;
            let option_kind = self.field_kind(context_kind, 0)?;
            let index = self.string_new_index(self.payload_kind(option_kind, 0)?, at)?;
            let present = self.tagged(option_kind, 0, index)?;
            let context = self.build_record(context_kind, &[present])?;
            return self.build_record(out, &[reason, context]);
        }
        let failed = |runtime: &mut Self, issue: &str, payload: u64, at: Option<usize>| {
            let failure_kind = runtime.payload_kind(out, 1)?;
            let failure = row_failure(runtime, failure_kind, issue, payload, at)?;
            runtime.tagged(out, 1, failure)
        };
        match code {
            429 | 430 => {
                let (row, row_kind) = args[1];
                let columns_kind = self.field_kind(row_kind, 0)?;
                let values_kind = self.field_kind(row_kind, 1)?;
                let columns = self.list_values(self.rf(row, row_kind, 0)?, columns_kind)?;
                let values = self.list_values(self.rf(row, row_kind, 1)?, values_kind)?;
                if columns.len() != values.len() || columns.len() > 256 {
                    return failed(self, "MalformedRow", 0, None);
                }
                if code == 429 {
                    let at = self.database_index(args[0].0, args[0].1)?;
                    return match values.get(at) {
                        Some(value) => self.tagged(out, 0, *value),
                        None => failed(self, "MissingColumn", 0, Some(at)),
                    };
                }
                let wanted = self.database_text(args[0].0, args[0].1)?;
                let column_kind = self.list_shape(columns_kind)?.1;
                let name_kind = self.field_kind(column_kind, 0)?;
                let mut found = None;
                for (index, column) in columns.iter().enumerate() {
                    self.tick()?;
                    let name = self.rf(*column, column_kind, 0)?;
                    if self.database_text(name, name_kind)? == wanted {
                        if found.is_some() {
                            return failed(self, "AmbiguousColumn", 0, Some(index));
                        }
                        found = Some(index);
                    }
                }
                let option_kind = self.payload_kind(out, 0)?;
                let value = match found {
                    Some(index) => self.tagged(option_kind, 0, values[index])?,
                    None => self.new_variant(option_kind, 1, 0, NO_PAYLOAD)?,
                };
                self.tagged(out, 0, value)
            }
            431..=434 => {
                let (value, value_kind) = args[0];
                let node = self.variant(value, value_kind)?;
                let (case, payload) = (node.case, node.payload);
                let name = self.variant_schema(value_kind)?.cases[case].name.clone();
                let (wanted, sql_type) = match code {
                    431 => ("Integer", "Integer"),
                    432 => ("Characters", "Characters"),
                    433 => ("Binary", "Binary"),
                    _ => ("Decimal", "Decimal"),
                };
                if name == "Null" {
                    return failed(self, "NullDisallowed", 0, None);
                }
                if name != wanted {
                    let failure_kind = self.payload_kind(out, 1)?;
                    let issue_kind = self.field_kind(failure_kind, 0)?;
                    let wrong = self
                        .variant_schema(issue_kind)?
                        .cases
                        .iter()
                        .position(|c| c.name == "WrongKind")
                        .ok_or(RuntimeError::InvalidKind)?;
                    let sql_type =
                        self.named_case(self.payload_kind(issue_kind, wrong)?, sql_type, 0)?;
                    return failed(self, "WrongKind", sql_type, None);
                }
                self.tagged(out, 0, payload.ok_or(RuntimeError::InvalidKind)?)
            }
            _ => Err(RuntimeError::InvalidKind),
        }
    }

    fn database_record(
        &mut self,
        kind: u32,
        record: &MigrationRecord,
    ) -> Result<u64, RuntimeError> {
        let id = self.allocate_string(record.id.clone())?;
        let checksum = self.wrapped_bytes(self.field_kind(kind, 1)?, &record.checksum)?;
        self.build_record(kind, &[id, checksum])
    }

    fn database_records(
        &mut self,
        kind: u32,
        records: &[MigrationRecord],
    ) -> Result<u64, RuntimeError> {
        let element = self.list_shape(kind)?.1;
        let mut values = self.vector(records.len())?;
        for record in records {
            values.push(self.database_record(element, record)?);
        }
        self.build_list(kind, &values)
    }

    /// `migration status` and `apply migrations`.
    fn database_migration(
        &mut self,
        apply: bool,
        args: &[(u64, u32)],
        out: u32,
    ) -> Result<u64, RuntimeError> {
        let (plan, plan_kind) = args[0];
        let namespace =
            self.database_text(self.rf(plan, plan_kind, 0)?, self.field_kind(plan_kind, 0)?)?;
        let steps_kind = self.field_kind(plan_kind, 1)?;
        let step_kind = self.list_shape(steps_kind)?.1;
        let statements_kind = self.field_kind(step_kind, 1)?;
        let statement_kind = self.list_shape(statements_kind)?.1;
        let mut steps = Vec::new();
        for step in self.list_values(self.rf(plan, plan_kind, 1)?, steps_kind)? {
            let id =
                self.database_text(self.rf(step, step_kind, 0)?, self.field_kind(step_kind, 0)?)?;
            let mut statements = Vec::new();
            for statement in self.list_values(self.rf(step, step_kind, 1)?, statements_kind)? {
                statements.push(self.database_text(statement, statement_kind)?);
            }
            steps.push(Migration { id, statements });
        }
        let plan = MigrationPlan { namespace, steps };
        let failure_kind = self.payload_kind(out, 1)?;
        let migration_failed = |runtime: &mut Self, failure: MigrationFailure| {
            let issue_kind = runtime.field_kind(failure_kind, 0)?;
            let issue = match &failure.issue {
                MigrationIssue::Database(inner) => {
                    let case = runtime
                        .variant_schema(issue_kind)?
                        .cases
                        .iter()
                        .position(|c| c.name == "Database")
                        .ok_or(RuntimeError::InvalidKind)?;
                    let inner = runtime
                        .database_failure_value(runtime.payload_kind(issue_kind, case)?, inner)?;
                    runtime.tagged(issue_kind, case, inner)?
                }
                other => runtime.named_case(issue_kind, &format!("{other:?}"), 0)?,
            };
            let context_kind = runtime.field_kind(failure_kind, 1)?;
            let completed = runtime
                .database_records(runtime.field_kind(context_kind, 0)?, &failure.completed)?;
            let uncertain_kind = runtime.field_kind(context_kind, 1)?;
            let uncertain = match &failure.uncertain {
                Some(record) => {
                    let record = runtime
                        .database_record(runtime.payload_kind(uncertain_kind, 0)?, record)?;
                    runtime.tagged(uncertain_kind, 0, record)?
                }
                None => runtime.new_variant(uncertain_kind, 1, 0, NO_PAYLOAD)?,
            };
            let context = runtime.build_record(context_kind, &[completed, uncertain])?;
            let value = runtime.build_record(failure_kind, &[issue, context])?;
            runtime.tagged(out, 1, value)
        };
        let grant = match self.grant_value(args[1].0, args[1].1, Kind::Database) {
            Ok(grant) => grant,
            Err(_) => {
                return migration_failed(
                    self,
                    MigrationFailure::of(MigrationIssue::Database(Box::new(DatabaseFailure::new(
                        DatabaseOperation::Migrate,
                        DatabaseIssue::Denied,
                    )))),
                );
            }
        };
        let wait = match self.database_wait(args[2].0, args[2].1)? {
            Ok(wait) => wait,
            Err(issue) => {
                return migration_failed(
                    self,
                    MigrationFailure::of(MigrationIssue::Database(Box::new(DatabaseFailure::new(
                        DatabaseOperation::Migrate,
                        issue,
                    )))),
                );
            }
        };
        let cancellation = self.task_cancellation();
        match self
            .host
            .database_migrate(grant, plan, apply, wait, &cancellation)
        {
            Ok(Ok(MigrationStatus { applied, pending })) => {
                let kind = self.payload_kind(out, 0)?;
                let applied = self.database_records(self.field_kind(kind, 0)?, &applied)?;
                let pending_kind = self.field_kind(kind, 1)?;
                let mut ids = Vec::new();
                for id in pending {
                    ids.push(self.allocate_string(id)?);
                }
                let pending = self.build_list(pending_kind, &ids)?;
                let value = self.build_record(kind, &[applied, pending])?;
                self.tagged(out, 0, value)
            }
            Ok(Err(MigrationReport {
                applied_now,
                already_applied,
            })) => {
                let kind = self.payload_kind(out, 0)?;
                let applied = self.database_records(self.field_kind(kind, 0)?, &applied_now)?;
                let already = self.natural(self.field_kind(kind, 1)?, already_applied as usize)?;
                let value = self.build_record(kind, &[applied, already])?;
                self.tagged(out, 0, value)
            }
            Err(failure) => migration_failed(self, failure),
        }
    }

    /// `select database`, `restrict database` and `limit database storage`.
    fn database_narrowing(
        &mut self,
        code: u32,
        args: &[(u64, u32)],
        out: u32,
    ) -> Result<u64, RuntimeError> {
        let (grant_value, grant_kind) = args[args.len() - 1];
        let operation = DatabaseOperation::Acquire;
        let grant = match self.grant_value(grant_value, grant_kind, Kind::Database) {
            Ok(grant) => grant,
            Err(_) => return self.database_refused(out, operation, DatabaseIssue::Denied),
        };
        let narrowing = match code {
            438 => {
                let name = self.database_text(args[0].0, args[0].1)?;
                DatabaseNarrowing::Select {
                    name,
                    create: args[1].0 != 0,
                }
            }
            439 => {
                let (list, list_kind) = args[0];
                let element = self.list_shape(list_kind)?.1;
                let mut actions = DatabaseActions::default();
                for value in self.list_values(list, list_kind)? {
                    match self.variant(value, element)?.case {
                        0 => actions.read = true,
                        1 => actions.write = true,
                        2 => actions.create = true,
                        3 => actions.migrate = true,
                        _ => return Err(RuntimeError::InvalidKind),
                    }
                }
                DatabaseNarrowing::Restrict(actions)
            }
            // A total beyond 64 bits is no tighter than no total.
            _ => DatabaseNarrowing::Storage(
                self.ri(args[0].0, args[0].1)?.to_u64().unwrap_or(u64::MAX),
            ),
        };
        match self.host.narrow_database(grant, narrowing) {
            Ok(narrowed) => {
                let value = self.narrowed_value(self.payload_kind(out, 0)?, narrowed, 0)?;
                self.tagged(out, 0, value)
            }
            Err(failure) => self.database_failed(out, failure),
        }
    }
}
