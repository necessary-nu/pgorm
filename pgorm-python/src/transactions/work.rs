//! Owned commands cross the task boundary; database borrows never do.

use crate::{config::DIALECT, execution::Database, expressions::Compiled};
use futures_util::future::BoxFuture;
use pgorm::{Connection, Error, ValueHolder};
use pgorm_bindings::entity::{
    Active, EntityBackend, GraphQuery, Insertion, Insertions, Model, Read as Terminal,
    Row as GraphRow, Select, Selected, VersionWrite, Versions, Write, Written,
};
use pgorm_bindings::personal::{ScrubbedSql, SubjectExport};
use pgorm_bindings::scope::Scoping;
use pgorm_bindings::{BatchItem, BatchResult, Failure, Redactions, classify, execute_batch};
use pgorm_driver::{Row, types::ToSql};
use pgorm_migration::Migrator;
use std::sync::Arc;

pub(crate) type PersonalWork = Box<
    dyn for<'a> FnOnce(Database<'a>, &'a Redactions) -> BoxFuture<'a, Result<Output, Failure>>
        + Send,
>;

pub(crate) enum Work {
    Execute(Compiled),
    Fetch(Compiled),
    Entity(Select, Terminal),
    /// A raw statement decoded into a registration's models.
    EntityRaw(Select, Compiled, Terminal),
    Write(Active, Write, Arc<Scoping>),
    Versions(Arc<dyn EntityBackend>, Box<VersionWrite>, Arc<Scoping>),
    Insert(Arc<dyn EntityBackend>, Box<Insertion>, Arc<Scoping>),
    Graph(GraphQuery, bool),
    /// A registered read's page, count, cursor window or grouped rows, run
    /// on whichever database the target holds.
    Read(Read),
    Sources(Selected, Terminal),
    /// `pgorm::notify`'s channel and payload.
    Notify(String, String),
    /// A script run through `batch_execute`.
    Batch(String),
    /// Pipelined batch operations executed via `pgorm_bindings::execute_batch`.
    PipelinedBatch(Vec<BatchItem<ValueHolder>>),
    /// A statement described through `VerifyStatement::describe`.
    Describe(String),
    /// pgorm-migration's `install`, or its reading of every migration's
    /// status, on what the caller holds.
    Ledger(Box<pgorm_bindings::migrations::Migrator>, Ledger),
    /// A personal-data inventory call routed through `pgorm_bindings::personal`.
    Personal(PersonalWork),
}

/// What [`Work::Ledger`] does with a migrator's ledger.
pub(crate) enum Ledger {
    Install,
    Status,
}

pub(crate) type Read =
    Box<dyn for<'a> FnOnce(Database<'a>) -> BoxFuture<'a, Result<Output, Error>> + Send>;

pub(crate) enum Output {
    Count(u64),
    /// A paginator's rows and the pages they fill.
    Counted(u64, u64),
    Rows(Vec<Row>),
    Models(Vec<Model>),
    Written(Written),
    Versions(Vec<Versions>),
    Inserted(Insertions),
    Graph(Vec<GraphRow>),
    Described(Vec<pgorm::DescribedColumn>),
    /// Each root of a grouped graph read with its slot's models.
    Grouped(Vec<(Model, Vec<Model>)>),
    /// Each migration's name, and whether the ledger records it applied,
    /// and the warnings the read gave.
    Migrations(pgorm_bindings::migrations::Statuses),
    /// A JSON-serialized personal-data report or gap list.
    Json(String),
    /// A subject export, kept typed for `pgorm.gdpr.portable`.
    Export(Box<SubjectExport>),
    /// Outcomes of a pipelined `batch(...)` call in submission order.
    BatchResults(Vec<BatchResult>),
    Finished,
}

impl Work {
    /// Run `self` on `db`, returning a classified [`Failure`] scrubbed against
    /// `secrets`.
    pub(crate) async fn run_classified(
        self,
        db: Database<'_>,
        secrets: &Redactions,
    ) -> Result<Output, Failure> {
        match self {
            Self::Personal(call) => call(db, secrets).await,
            Self::PipelinedBatch(items) => execute_batch(db, items, secrets, DIALECT)
                .await
                .map(Output::BatchResults),
            other => other
                .run(db)
                .await
                .map_err(|error| classify(&error, secrets, DIALECT)),
        }
    }

    pub(crate) async fn run(self, db: Database<'_>) -> Result<Output, Error> {
        match self {
            Self::Execute(compiled) => {
                let values: Vec<_> = compiled.values.0.into_iter().map(ValueHolder).collect();
                let params: Vec<_> = values.iter().map(|v| v as &(dyn ToSql + Sync)).collect();
                let has_redacted =
                    !compiled.masked.is_empty() || values.iter().any(|v| v.0.contains_redacted());
                if has_redacted {
                    let scrubbed = ScrubbedSql::new(&compiled.sql, &values, &compiled.masked);
                    db.execute(&scrubbed, &params).await.map(Output::Count)
                } else {
                    #[cfg(feature = "turso")]
                    let sql = pgorm::ValueSql::new(&compiled.sql, &values);
                    #[cfg(not(feature = "turso"))]
                    let sql = compiled.sql;
                    db.execute(&sql, &params).await.map(Output::Count)
                }
            }
            Self::Fetch(compiled) => {
                let values: Vec<_> = compiled.values.0.into_iter().map(ValueHolder).collect();
                let params: Vec<_> = values.iter().map(|v| v as &(dyn ToSql + Sync)).collect();
                let has_redacted =
                    !compiled.masked.is_empty() || values.iter().any(|v| v.0.contains_redacted());
                if has_redacted {
                    let scrubbed = ScrubbedSql::new(&compiled.sql, &values, &compiled.masked);
                    db.query_all(&scrubbed, &params).await.map(Output::Rows)
                } else {
                    #[cfg(feature = "turso")]
                    let sql = pgorm::ValueSql::new(&compiled.sql, &values);
                    #[cfg(not(feature = "turso"))]
                    let sql = compiled.sql;
                    db.query_all(&sql, &params).await.map(Output::Rows)
                }
            }
            Self::Entity(query, terminal) => query.run(db, terminal).await.map(Output::Models),
            Self::EntityRaw(query, compiled, terminal) => query
                .run_raw(db, compiled.sql, compiled.values, terminal)
                .await
                .map(Output::Models),
            Self::Write(active, write, cx) => active.run(db, write, &cx).await.map(Output::Written),
            Self::Versions(entity, write, cx) => {
                entity.versions(db, *write, &cx).await.map(Output::Versions)
            }
            Self::Insert(entity, insertion, cx) => entity
                .insert(db, *insertion, &cx)
                .await
                .map(Output::Inserted),
            Self::Graph(query, optional) => query.run(db, optional).await.map(Output::Graph),
            Self::Read(read) => read(db).await,
            Self::Sources(query, terminal) => query.run(db, terminal).await.map(Output::Graph),
            Self::Notify(channel, payload) => pgorm::notify(&db, &channel, &payload)
                .await
                .map(|()| Output::Finished),
            Self::Batch(script) => db.batch_execute(&script).await.map(|()| Output::Finished),
            Self::Describe(sql) => pgorm_bindings::describe(db, &sql)
                .await
                .map(Output::Described),
            // [spec:pgorm:req:bindings.migrations+1]    the runner's own install and reads
            Self::Ledger(migrations, Ledger::Install) => {
                migrations.install(&db).await.map(|()| Output::Finished)
            }
            Self::Ledger(migrations, Ledger::Status) => {
                pgorm_bindings::migrations::statuses(&migrations, &db)
                    .await
                    .map(Output::Migrations)
            }
            Self::Personal(_) | Self::PipelinedBatch(_) => Err(Error::Custom(
                "classified work must execute through run_classified".to_owned(),
            )),
        }
    }
}
