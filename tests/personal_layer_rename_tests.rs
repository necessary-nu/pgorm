#![cfg(feature = "with-json")]
//! Replacing layer functions when scope parameter names change with their SQL
//! types unchanged, preserving owner and `EXECUTE` grants while keeping
//! `PUBLIC` revoked.

use pgorm::{
    ColumnTypeExt, Connection, DatabaseConnection, Error, Scope, TableColumn, TableShape,
    ValueType,
    personal::{
        ActivityDef, CategoryDef, Erase, FunctionSecurity, Gate, HoldDef, Inventory, Link, Period,
        RecipientDef, RecipientKind, Retain,
    },
    pgorm_query::ColumnType,
    tests_cfg::scoped::CompanyId,
};
use serde_json::{Value, json};

use crate::common::{TestContext, setup::scoped_db_name};
use crate::personal_declare_tests::{same, table};
use crate::personal_layer_live_tests::migrated;
use crate::personal_layer_tests::educator;

/// A scope of the same SQL type (`bigint`) as [`CompanyId`] under another
/// parameter name (`org_id`), keeping every function's signature unchanged.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, ValueType, Scope)]
pub struct OrgId(pub i64);

fn note_tables<S: Scope + Into<pgorm::Value>>() -> Vec<TableShape> {
    let act = ActivityDef::new("teaching", ["teaching"], Gate::None, Vec::<String>::new())
        .with_recipient(RecipientDef::new(
            "hosting",
            RecipientKind::Processor,
            ["AU"],
        ));
    let cat = |name| CategoryDef::personal(name, [act.clone()], Retain::UntilErasure, Erase::Null);
    let col = |name, c| {
        TableColumn::new(
            name,
            ColumnType::Text.def().nullable().personal(c, Link::Row),
        )
    };
    let subj = |name| TableColumn::new(name, ColumnType::BigInteger.def().subject(educator()));
    let person = TableShape::new(
        table("person"),
        vec![subj("id"), col("name", cat("contact"))],
    )
    .and_then(|s| s.with_primary_key(&["id"]))
    .expect("person shape");
    let note = TableShape::new(
        table("note"),
        vec![
            TableColumn::new("id", ColumnType::Integer.def()),
            TableColumn::new("company_id", ColumnType::BigInteger.def()),
            subj("educator_id"),
            col("body", cat("note_body")),
        ],
    )
    .and_then(|s| s.with_primary_key(&["id"]))
    .and_then(|s| s.with_scope::<S>("company_id"))
    .expect("note shape");
    vec![person, note]
}

fn scoped_inventory<S: Scope + pgorm::ScopeContext>(tables: Vec<TableShape>) -> Inventory<(), S> {
    tables
        .into_iter()
        .fold(Inventory::<(), S>::new(), |b, s| b.shape(s))
        .functions(FunctionSecurity::Definer)
        .evidence(Period::Years(3), HoldDef::new("consent_records"))
        .build()
        .expect("scoped inventory builds")
}

type ProcMeta = (String, Vec<String>, String, bool, bool, bool);

async fn proc_meta(db: &DatabaseConnection, role: &str) -> Result<Vec<ProcMeta>, Error> {
    let rows = db
        .query_all(
            "SELECT p.proname::text, p.proargnames, r.rolname::text, \
             has_function_privilege($1, p.oid, 'EXECUTE'), \
             has_function_privilege($1, p.oid, 'EXECUTE WITH GRANT OPTION'), \
             has_function_privilege('public', p.oid, 'EXECUTE') \
             FROM pg_catalog.pg_proc AS p JOIN pg_catalog.pg_roles AS r ON r.oid = p.proowner \
             WHERE p.pronamespace = 'pgorm_personal'::regnamespace ORDER BY p.proname",
            &[&role],
        )
        .await?;
    Ok(rows
        .iter()
        .map(|r| (r.get(0), r.get(1), r.get(2), r.get(3), r.get(4), r.get(5)))
        .collect())
}

async fn proc_oids(db: &DatabaseConnection) -> Result<Vec<u32>, Error> {
    let rows = db
        .query_all(
            "SELECT p.oid FROM pg_catalog.pg_proc AS p \
             WHERE p.pronamespace = 'pgorm_personal'::regnamespace ORDER BY p.proname",
            &[],
        )
        .await?;
    Ok(rows.iter().map(|row| row.get(0)).collect())
}

fn sqlstate<T: std::fmt::Debug>(result: Result<T, Error>) -> String {
    match result {
        Err(Error::Postgres(e)) => e
            .code()
            .map_or_else(|| e.to_string(), |c| c.code().to_owned()),
        other => format!("{other:?}"),
    }
}

#[pgorm_macros::test]
async fn renamed_scope_parameter_replaces_functions_keeping_grants() -> Result<(), String> {
    struct Renamed {
        parses: Vec<Result<(), String>>,
        oids_kept_without_rename: bool,
        current_user: String,
        owner: String,
        before: Vec<ProcMeta>,
        after: Vec<ProcMeta>,
        exported_body: Option<String>,
        erased_tables: Value,
        stranger_state: String,
        gaps: Vec<String>,
    }
    async fn run(
        ctx: &TestContext,
        owner: &str,
        reader: &str,
        stranger: &str,
    ) -> Result<Renamed, String> {
        let produced: Result<Renamed, Error> = async {
            let v1_tables = note_tables::<CompanyId>();
            let v1 = scoped_inventory::<CompanyId>(note_tables::<CompanyId>());
            let v2 = scoped_inventory::<OrgId>(note_tables::<OrgId>());
            let m1 = v1.migration_file("m20261221_000001_company");
            let m2 = v2.migration_file("m20261221_000002_org");
            let parses = [m1.text(), m2.text()]
                .iter()
                .map(|sql| pgorm::sql_check::check_sql(sql).map_err(|err| err.to_string()))
                .collect();

            let db = migrated(ctx, &v1_tables, &m1).await?;
            let current_user: String = db.query_one("SELECT current_user::text", &[]).await?.get(0);
            db.batch_execute(
                "INSERT INTO person VALUES (1, 'Ada'); \
                 INSERT INTO note VALUES (10, 7, 1, 'for org 7'), (11, 8, 1, 'for org 8');",
            )
            .await?;
            db.batch_execute(&format!(
                "CREATE ROLE \"{owner}\" NOLOGIN; CREATE ROLE \"{reader}\" NOLOGIN; \
                 CREATE ROLE \"{stranger}\" NOLOGIN; \
                 GRANT USAGE ON SCHEMA pgorm_personal TO \"{owner}\", \"{reader}\", \"{stranger}\"; \
                 GRANT SELECT ON ALL TABLES IN SCHEMA public, pgorm_personal TO \"{owner}\"; \
                 ALTER FUNCTION pgorm_personal.export_educator(bigint, bigint, text[]) OWNER TO \"{owner}\"; \
                 GRANT EXECUTE ON FUNCTION pgorm_personal.export_educator(bigint, bigint, text[]) TO \"{reader}\"; \
                 GRANT EXECUTE ON FUNCTION pgorm_personal.erase_educator(bigint, bigint, text[], bytea) TO \"{reader}\" WITH GRANT OPTION"
            ))
            .await?;

            let oids_before = proc_oids(&db).await?;
            db.batch_execute(m1.text()).await?;
            let oids_kept_without_rename = proc_oids(&db).await? == oids_before;
            let before = proc_meta(&db, reader).await?;

            db.batch_execute(m2.text()).await?;
            let after = proc_meta(&db, reader).await?;

            db.batch_execute(&format!("SET ROLE \"{reader}\"")).await?;
            let export: Value = db
                .query_one(
                    "SELECT pgorm_personal.export_educator(id => $1, org_id => $2)",
                    &[&1_i64, &7_i64],
                )
                .await?
                .get(0);
            let erase: Value = db
                .query_one(
                    "SELECT pgorm_personal.erase_educator(id => $1, org_id => $2)",
                    &[&1_i64, &7_i64],
                )
                .await?
                .get(0);
            db.batch_execute("RESET ROLE").await?;

            db.batch_execute(&format!("SET ROLE \"{stranger}\"")).await?;
            let stranger_call = db
                .query_one(
                    "SELECT pgorm_personal.export_educator(id => $1, org_id => $2)",
                    &[&1_i64, &7_i64],
                )
                .await;
            db.batch_execute("RESET ROLE").await?;

            let gaps = v2.verify(&db).await?.into_iter().map(|g| g.to_string()).collect();
            let exported_body = export["tables"][0]["rows"][0]["fields"][0]["value"]
                .as_str()
                .map(str::to_owned);
            let erased_tables = json!(
                erase["tables"]
                    .as_array()
                    .cloned()
                    .unwrap_or_default()
                    .iter()
                    .map(|t| json!([t["table"], t["updated"]]))
                    .collect::<Vec<_>>()
            );
            Ok(Renamed {
                parses,
                oids_kept_without_rename,
                current_user,
                owner: owner.to_owned(),
                before,
                after,
                exported_body,
                erased_tables,
                stranger_state: sqlstate(stranger_call),
                gaps,
            })
        }
        .await;
        produced.map_err(|error| error.to_string())
    }
    fn verify(renamed: Result<Renamed, String>) -> Result<(), String> {
        let Renamed {
            parses,
            oids_kept_without_rename,
            current_user,
            owner,
            before,
            after,
            exported_body,
            erased_tables,
            stranger_state,
            gaps,
        } = renamed?;
        same("the generated SQL parses", parses, vec![Ok(()), Ok(())])?;
        same(
            "unchanged parameter names replace in place",
            oids_kept_without_rename,
            true,
        )?;
        let expected = |scope: &str| {
            vec![
                (
                    "disclose_educator".to_owned(),
                    [
                        "id",
                        "recipient",
                        "activity",
                        "categories",
                        "source",
                        "authority",
                        scope,
                        "every",
                    ]
                    .map(str::to_owned)
                    .to_vec(),
                    current_user.clone(),
                    false,
                    false,
                    false,
                ),
                (
                    "dispose_scope".to_owned(),
                    [scope, "key"].map(str::to_owned).to_vec(),
                    current_user.clone(),
                    false,
                    false,
                    false,
                ),
                (
                    "erase_educator".to_owned(),
                    ["id", scope, "every", "key"].map(str::to_owned).to_vec(),
                    current_user.clone(),
                    true,
                    true,
                    false,
                ),
                (
                    "export_educator".to_owned(),
                    ["id", scope, "every"].map(str::to_owned).to_vec(),
                    owner.clone(),
                    true,
                    false,
                    false,
                ),
                (
                    "export_scope".to_owned(),
                    [scope].map(str::to_owned).to_vec(),
                    current_user.clone(),
                    false,
                    false,
                    false,
                ),
                (
                    "opt_in_educator".to_owned(),
                    ["id", "activity", scope, "every", "statement", "by"]
                        .map(str::to_owned)
                        .to_vec(),
                    current_user.clone(),
                    false,
                    false,
                    false,
                ),
                (
                    "opt_out_educator".to_owned(),
                    ["id", "activity", scope, "every", "statement", "by"]
                        .map(str::to_owned)
                        .to_vec(),
                    current_user.clone(),
                    false,
                    false,
                    false,
                ),
                (
                    "recipients_educator".to_owned(),
                    ["id", scope, "every"].map(str::to_owned).to_vec(),
                    current_user.clone(),
                    false,
                    false,
                    false,
                ),
                (
                    "sweep".to_owned(),
                    ["batch", scope, "every", "key"].map(str::to_owned).to_vec(),
                    current_user.clone(),
                    false,
                    false,
                    false,
                ),
            ]
        };
        same("before rename", before, expected("company_id"))?;
        same("after rename", after, expected("org_id"))?;
        same(
            "reader exports through renamed parameter",
            exported_body,
            Some("for org 7".to_owned()),
        )?;
        same(
            "reader erases through renamed parameter",
            erased_tables,
            json!([["note", 1]]),
        )?;
        same(
            "stranger remains refused",
            stranger_state,
            "42501".to_owned(),
        )?;
        same("verify gaps", gaps, Vec::<String>::new())
    }
    let ctx = TestContext::new("personal_layer_rename").await;
    let owner = scoped_db_name("personal_rename_owner");
    let reader = scoped_db_name("personal_rename_reader");
    let stranger = scoped_db_name("personal_rename_stranger");
    let produced = run(&ctx, &owner, &reader, &stranger).await;
    if let Ok(db) = ctx.db.get().await {
        for role in [&owner, &reader, &stranger] {
            let _ = db
                .batch_execute(&format!(
                    "RESET ROLE; DROP OWNED BY \"{role}\"; DROP ROLE IF EXISTS \"{role}\""
                ))
                .await;
        }
    }
    ctx.delete().await;
    verify(produced)
}
