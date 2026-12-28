use super::{
    codecs::{self, ColumnCodec, ParamCodec},
    describe,
};
use crate::{Column, Error, Statement, client::InnerClient, statement::WeakStatement, types::Type};
use std::{
    collections::HashMap,
    num::NonZeroUsize,
    sync::{Arc, Weak},
};
use turso_pg::{PgConnection, StatementResultKind};

pub(crate) struct Prepared {
    pub(crate) id: u64,
    pub(crate) params: Vec<Type>,
    pub(crate) columns: Vec<Column>,
    pub(crate) parameter_codecs: Arc<[ParamCodec]>,
}

pub(super) struct Entry {
    handle: WeakStatement,
    pub(super) statement: turso_pg::Statement,
    pub(super) parameter_slots: Box<[NonZeroUsize]>,
    pub(super) result_codecs: Box<[ColumnCodec]>,
    pub(super) transaction_boundary: bool,
    // Retain the exact compiled program described to the public Statement.
    // Keeping the Arc also prevents pointer reuse from hiding a reprepare.
    described_program: Arc<turso_core::PreparedProgram>,
    described_schema_version: u32,
}

impl Entry {
    pub(super) fn metadata_is_current(&self) -> bool {
        Arc::ptr_eq(
            &self.described_program,
            self.statement.get_program().prepared(),
        )
    }

    fn validate_context(&self, connection: &PgConnection) -> Result<(), Error> {
        // Another connection can publish a newer schema while this worker is
        // idle. Respect the native transaction snapshot when refreshing it.
        connection.inner().maybe_update_schema();
        // Same-connection DDL can advance the cookie without bumping the
        // prepare-context generation. Catch it before a write can reach the
        // engine's SchemaUpdated/reprepare path inside step.
        let schema_version = connection
            .inner()
            .with_schema(turso_core::MAIN_DB_ID, |schema| schema.schema_version);
        if !self.metadata_is_current()
            || self.described_schema_version != schema_version
            || !self
                .described_program
                .is_compatible_with(connection.inner())
        {
            return Err(Error::turso_statement_invalidated());
        }
        Ok(())
    }
}

#[derive(Default)]
pub(super) struct Store {
    entries: HashMap<u64, Entry>,
    next_id: u64,
}
impl Store {
    // [spec:pgorm:req:turso.parameters] declared or natively inferred types are established before client codecs run
    // [spec:pgorm:sem:turso.execution] native parsing enforces one command and retained handles avoid reparsing
    // [spec:pgorm:req:turso.capabilities] native result semantics govern public metadata and COPY refusal
    pub(super) fn prepare(
        &mut self,
        connection: &PgConnection,
        owner: Weak<InnerClient>,
        sql: &str,
        types: Vec<Type>,
    ) -> Result<Statement, Error> {
        if turso_pg::split_statements(sql).map_err(Error::turso)?.len() > 1 {
            return Err(Error::turso_unsupported(
                "native prepared statements accept exactly one SQL command",
            ));
        }
        // Validate any explicitly declared types before preparing so unsupported
        // parameter types (such as domains or unknown) fail cleanly without
        // inventing a database SQLSTATE.
        let _ = codecs::parameter_codecs(&types)?;
        let declared_oids: Vec<u32> = types.iter().map(Type::oid).collect();
        let statement = connection
            .prepare_with_types(sql, &declared_oids)
            .map_err(Error::turso)?;
        if statement.result_kind() == StatementResultKind::CopyOut {
            return Err(Error::turso_unsupported("COPY TO STDOUT"));
        }
        let count = statement.parameters_count();
        if types.len() > count {
            return Err(Error::parameters(types.len(), count));
        }
        let resolved_types = if types.len() == count {
            types
        } else {
            let inferred = turso_pg::TextType::of_parameters(&statement);
            if inferred.len() < count {
                return Err(Error::turso_unsupported(
                    "native parameter inference could not determine every parameter type; supply types with prepare_typed",
                ));
            }
            let mut resolved = types;
            resolved.reserve(count - resolved.len());
            for dialect in &inferred[resolved.len()..count] {
                let ty = turso_pg::client_type(dialect.id.0, statement.connection())
                    .map_err(|error| Error::turso(error.into()))?;
                resolved.push(ty);
            }
            resolved
        };
        let parameter_codecs = codecs::parameter_codecs(&resolved_types)?;
        let parameter_slots: Box<[NonZeroUsize]> = (1..=count)
            .map(|position| {
                statement
                    .parameter_index(&format!("${position}"))
                    .unwrap_or_else(|| NonZeroUsize::new(position).expect("1-based index"))
            })
            .collect();
        let (columns, result_codecs) = if statement.result_kind() == StatementResultKind::Command {
            (Vec::new(), Box::default())
        } else {
            describe::describe_columns(&statement)?
        };
        let described_program = Arc::clone(statement.get_program().prepared());
        let transaction_boundary = super::transaction::is_boundary(&statement);
        let described_schema_version = connection
            .inner()
            .with_schema(turso_core::MAIN_DB_ID, |schema| schema.schema_version);
        let id = self.next_id.checked_add(1).ok_or_else(|| {
            Error::turso_worker(std::io::Error::other("native statement ID space exhausted"))
        })?;
        self.next_id = id;
        let handle = Statement::from_native(
            owner,
            Prepared {
                id,
                params: resolved_types,
                columns,
                parameter_codecs,
            },
        );
        self.entries.insert(
            id,
            Entry {
                handle: WeakStatement::new(&handle),
                statement,
                parameter_slots,
                result_codecs,
                transaction_boundary,
                described_program,
                described_schema_version,
            },
        );
        Ok(handle)
    }

    // [spec:pgorm:sem:turso.cleanup] context changes invalidate public handles before completion or rollback handoff
    pub(super) fn publish_invalidations(&mut self, connection: &PgConnection) {
        if self.entries.is_empty() {
            return;
        }
        let schema_version = connection
            .inner()
            .with_schema(turso_core::MAIN_DB_ID, |schema| schema.schema_version);
        for entry in self.entries.values() {
            if !entry.metadata_is_current()
                || entry.described_schema_version != schema_version
                || !entry
                    .described_program
                    .is_compatible_with(connection.inner())
            {
                entry.handle.mark_invalidated();
            }
        }
    }

    // [spec:pgorm:sem:turso.execution] reject stale context before binding or stepping a cached handle
    pub(super) fn get(&mut self, id: u64, connection: &PgConnection) -> Result<&mut Entry, Error> {
        let entry = self.entries.get_mut(&id).ok_or_else(|| {
            Error::turso_worker(std::io::Error::other(
                "native statement was closed or does not belong to this connection",
            ))
        })?;
        entry.validate_context(connection)?;
        Ok(entry)
    }

    pub(super) fn close(&mut self, id: u64) -> Result<(), Error> {
        if let Some(mut entry) = self.entries.remove(&id) {
            entry.statement.reset().map_err(Error::turso)?;
        }
        Ok(())
    }

    pub(super) fn close_all(&mut self) -> Result<(), Error> {
        let mut failure = None;
        for (_, mut entry) in self.entries.drain() {
            if let Err(error) = entry.statement.reset().map_err(Error::turso) {
                failure = Some(match failure {
                    None => error,
                    Some(primary) => Error::turso_cleanup(primary, error),
                });
            }
        }
        match failure {
            Some(error) => Err(error),
            None => Ok(()),
        }
    }
}
