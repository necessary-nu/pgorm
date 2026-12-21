#![cfg(feature = "with-json")]
//! The generated layer applied to a scratch database and its functions
//! called as a support engineer in `psql` calls them, through raw SQL: what
//! the export reads by each link, what the erasure erases, keeps and
//! reports, in which order and how often, the key it pseudonymises by and
//! never keeps, the scopes every statement is held to, the roles each
//! function security lets reach the data, the catalog a file replaces and
//! the functions it drops.

use pgorm::types::ToSql;
use pgorm::{
    Connection, DatabaseConnection, Error, Schema, TableShape, personal::FunctionSecurity,
};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::common::{TestContext, setup::scoped_db_name};
use crate::personal_declare_tests::same;
use crate::personal_layer_tests::{platform, platform_inventory, school, school_inventory};

/// The school's rows: two educators, Ada with an email, Bo without; their
/// CV answers, invoices of every age, invoice lines and messages; a
/// student, Cy, enrolled once; a note Cy shares with Ada and one Ada keeps
/// alone; remarks about Ada and Bo; Ada's API token; and Ada's choices and
/// disclosures recorded once each.
pub(crate) const SCHOOL_ROWS: &str = "
    INSERT INTO educator VALUES (1, 'Ada', 'ada@example.com'), (2, 'Bo', NULL);
    INSERT INTO cv_answer VALUES (1, 1, 'PhD', 'strong'), (2, 2, 'MSc', NULL);
    INSERT INTO invoice VALUES
        (1, 1, now() - interval '7 years', '100'),
        (2, 1, '2026-01-01 00:00:00+00', '200'),
        (3, 1, NULL, '300'),
        (4, 2, '2026-06-01 00:00:00+00', '400');
    INSERT INTO invoice_line VALUES (1, 1, 'line a'), (2, 4, 'line d');
    INSERT INTO message VALUES (1, 1, 2, 'from ada'), (2, 2, 1, 'from bo');
    INSERT INTO student VALUES (10, 'Cy');
    INSERT INTO enrolment VALUES (1, 10, 'A');
    INSERT INTO joint_note VALUES (1, 10, 1, 'shared'), (2, NULL, 1, 'alone');
    INSERT INTO remark VALUES (1, 10, 1, 'about ada'), (2, 10, 2, 'about bo');
    INSERT INTO api_token VALUES (1, 1, 'secret');
    INSERT INTO pgorm_personal.choices_educator (id, activity, kind) VALUES (1, 'teaching', 'opt_out');
    INSERT INTO pgorm_personal.disclosed_educator (id, recipient, activity, categories, source)
        VALUES (1, 'hosting', 'teaching', '{contact}', 'support desk');
";

/// The keys the tests pseudonymise by, 32 bytes each.
pub(crate) const KEY: [u8; 32] = [7; 32];
const OTHER_KEY: [u8; 32] = [9; 32];

/// The school's rows as erasure leaves them, table by table, each row's
/// key and the columns erasure writes.
const LEFT: &str = "SELECT jsonb_build_array(
    (SELECT jsonb_agg(jsonb_build_array(id, name, email) ORDER BY id) FROM educator),
    (SELECT jsonb_agg(jsonb_build_array(id, qualifications, reviewer_note) ORDER BY id) FROM cv_answer),
    (SELECT jsonb_agg(jsonb_build_array(id, amount) ORDER BY id) FROM invoice),
    (SELECT jsonb_agg(jsonb_build_array(id, detail) ORDER BY id) FROM invoice_line),
    (SELECT jsonb_agg(jsonb_build_array(id, body) ORDER BY id) FROM message),
    (SELECT jsonb_agg(jsonb_build_array(id, name) ORDER BY id) FROM student),
    (SELECT jsonb_agg(jsonb_build_array(id, grade) ORDER BY id) FROM enrolment),
    (SELECT jsonb_agg(jsonb_build_array(id, student_id, teacher_id, note) ORDER BY id) FROM joint_note),
    (SELECT jsonb_agg(jsonb_build_array(id, body) ORDER BY id) FROM remark),
    (SELECT jsonb_agg(jsonb_build_array(id, token) ORDER BY id) FROM api_token))";

/// A connection to `ctx`'s database in UTC, its tables created from
/// `tables` and the layer `file` applied over them.
pub(crate) async fn migrated(
    ctx: &TestContext,
    tables: &[TableShape],
    file: &pgorm::MigrationFile,
) -> Result<DatabaseConnection, Error> {
    let db = ctx.db.get().await?;
    db.batch_execute("SET TIME ZONE 'UTC'").await?;
    let schema = Schema::new();
    for shape in tables {
        db.batch_execute(&schema.create_table_from_shape(shape)?.to_string())
            .await?;
    }
    db.batch_execute(file.text()).await?;
    Ok(db)
}

/// The one `jsonb` value `sql` returns given `params`.
async fn json_of(
    db: &DatabaseConnection,
    sql: &str,
    params: &[&(dyn ToSql + Sync)],
) -> Result<Value, Error> {
    Ok(db.query_one(sql, params).await?.get::<_, Value>(0))
}

/// Every row of each of `tables`, as JSON, which an unchanged database
/// gives again.
async fn snapshot(db: &DatabaseConnection, tables: &[&str]) -> Result<Vec<Value>, Error> {
    let mut rows = Vec::new();
    for table in tables {
        let sql = format!(
            "SELECT COALESCE(jsonb_agg(to_jsonb(t) ORDER BY to_jsonb(t)::text), '[]') FROM {table} AS t"
        );
        rows.push(json_of(db, &sql, &[]).await?);
    }
    Ok(rows)
}

/// The SQLSTATE `result` failed with, or what it returned.
fn state<T: std::fmt::Debug>(result: Result<T, Error>) -> String {
    match result {
        Err(Error::Postgres(error)) => error
            .code()
            .map_or_else(|| error.to_string(), |code| code.code().to_owned()),
        other => format!("{other:?}"),
    }
}

/// `value`'s pseudonym under `key`: `pseudonym:` and the hexadecimal
/// HMAC-SHA-256 of its UTF-8 bytes, computed here rather than by pgcrypto.
pub(crate) fn pseudonym(value: &str, key: &[u8; 32]) -> String {
    let mut block = [0u8; 64];
    block[..32].copy_from_slice(key);
    let inner: Vec<u8> = block
        .iter()
        .map(|byte| byte ^ 0x36)
        .chain(value.bytes())
        .collect();
    let inner = Sha256::digest(&inner);
    let outer: Vec<u8> = block
        .iter()
        .map(|byte| byte ^ 0x5c)
        .chain(inner.iter().copied())
        .collect();
    let hex: String = Sha256::digest(&outer)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    format!("pseudonym:{hex}")
}

/// What an erasure report says of each table, without its counts' JSON
/// structure: the table, the rows deleted and updated, and each field it
/// erased, pseudonymised, held or shared.
fn reported(report: &Value) -> Vec<Value> {
    let tables = report["tables"].as_array().cloned().unwrap_or_default();
    tables
        .iter()
        .map(|table| {
            json!([
                table["table"],
                table["deleted"],
                table["updated"],
                table["erased"],
                table["pseudonymised"],
                table["held"],
                table["shared"],
            ])
        })
        .collect()
}

/// What an export holds of each table: its rows' keys and the columns of
/// the fields each row gives the subject.
fn exported(export: &Value) -> Vec<Value> {
    let tables = export["tables"].as_array().cloned().unwrap_or_default();
    tables
        .iter()
        .map(|table| {
            let rows: Vec<Value> = table["rows"]
                .as_array()
                .cloned()
                .unwrap_or_default()
                .iter()
                .map(|row| {
                    let columns: Vec<Value> = row["fields"]
                        .as_array()
                        .cloned()
                        .unwrap_or_default()
                        .iter()
                        .map(|field| field["column"].clone())
                        .collect();
                    json!([row["key"]["id"], columns])
                })
                .collect();
            json!([table["table"], rows])
        })
        .collect()
}

/// The names of the catalog entries an export or a report lists under
/// `key`.
fn names(of: &Value, key: &str) -> Vec<Value> {
    of[key]
        .as_array()
        .cloned()
        .unwrap_or_default()
        .iter()
        .map(|entry| entry["name"].clone())
        .collect()
}

// [spec:pgorm:sem:personal.export-function/test]    the export reads every row holding a field of the subject by the field's link, a row's subject column, an `of`, a `via` through another table's row, each link of an `any` and an `all`, held fields included and a classified field never, a message's body for its sender alone; it carries the catalog's categories, activities, recipients and holds those fields name with their facts, the subject's choices and disclosures, and the layer's digest, and is `STABLE`
#[pgorm_macros::test]
async fn the_export_reads_every_link_of_the_subject() -> Result<(), String> {
    struct Exports {
        ada: Value,
        bo: Value,
        digest: String,
        volatility: String,
    }
    async fn exports(ctx: &TestContext) -> Result<Exports, String> {
        let produced: Result<Exports, Error> = async {
            let inventory = school_inventory(school(), FunctionSecurity::Invoker);
            let db = migrated(ctx, &school(), &inventory.migration_file("m1")).await?;
            db.batch_execute(SCHOOL_ROWS).await?;
            let export = "SELECT pgorm_personal.export_educator($1)";
            Ok(Exports {
                ada: json_of(&db, export, &[&1_i64]).await?,
                bo: json_of(&db, export, &[&2_i64]).await?,
                digest: inventory.digest(),
                volatility: db
                    .query_one(
                        "SELECT provolatile::text FROM pg_proc WHERE oid = \
                         'pgorm_personal.export_educator(bigint)'::regprocedure",
                        &[],
                    )
                    .await?
                    .get(0),
            })
        }
        .await;
        produced.map_err(|error| error.to_string())
    }
    fn every_link(exports: Result<Exports, String>) -> Result<(), String> {
        let Exports {
            ada,
            bo,
            digest,
            volatility,
        } = exports?;
        same(
            "Ada's rows",
            exported(&ada),
            vec![
                json!(["cv_answer", [[1, ["qualifications", "reviewer_note"]]]]),
                json!(["invoice_line", [[1, ["detail"]]]]),
                json!([
                    "invoice",
                    [[1, ["amount"]], [2, ["amount"]], [3, ["amount"]]]
                ]),
                json!(["educator", [[1, ["name", "email"]]]]),
                json!([
                    "joint_note",
                    [[1, ["teacher_id", "note"]], [2, ["teacher_id", "note"]]]
                ]),
                json!(["message", [[1, ["body"]]]]),
                json!(["remark", [[1, ["body"]]]]),
            ],
        )?;
        same(
            "Bo's rows",
            exported(&bo),
            vec![
                json!(["cv_answer", [[2, ["qualifications", "reviewer_note"]]]]),
                json!(["invoice_line", [[2, ["detail"]]]]),
                json!(["invoice", [[4, ["amount"]]]]),
                json!(["educator", [[2, ["name", "email"]]]]),
                json!(["message", [[2, ["body"]]]]),
                json!(["remark", [[2, ["body"]]]]),
            ],
        )?;
        same(
            "a field's value and label",
            ada["tables"][3]["rows"][0]["fields"][1].clone(),
            json!({"column": "email", "label": "contact_email: email", "category": "contact_email", "value": "ada@example.com"}),
        )?;
        same(
            "the categories",
            names(&ada, "categories"),
            [
                "contact",
                "contact_email",
                "cv_answer",
                "invoice",
                "joint_note",
                "link",
                "message_body",
                "remark",
            ]
            .map(Value::from)
            .to_vec(),
        )?;
        same(
            "the activities",
            names(&ada, "activities"),
            vec![json!("teaching")],
        )?;
        same(
            "the recipients",
            names(&ada, "recipients"),
            vec![json!("hosting")],
        )?;
        same(
            "the holds",
            names(&ada, "holds"),
            vec![json!("tax_records")],
        )?;
        same(
            "a hold's entry",
            ada["holds"][0].clone(),
            json!({"name": "tax_records", "label": "Tax records", "facts": {}}),
        )?;
        same(
            "the choices",
            ada["choices"]
                .as_array()
                .map(|c| c.iter().map(|c| c["kind"].clone()).collect::<Vec<_>>()),
            Some(vec![json!("opt_out")]),
        )?;
        same(
            "the disclosures",
            ada["disclosures"].as_array().map(|d| {
                d.iter()
                    .map(|d| json!([d["recipient"], d["categories"], d["source"]]))
                    .collect::<Vec<_>>()
            }),
            Some(vec![json!(["hosting", ["contact"], "support desk"])]),
        )?;
        same("Bo's choices", bo["choices"].clone(), json!([]))?;
        same(
            "the subject",
            ada["subject"].clone(),
            json!({"name": "educator", "label": "Educators", "id": 1}),
        )?;
        same("the digest", ada["digest"].clone(), json!(digest))?;
        same(
            "the classified token",
            ada.to_string().contains("secret"),
            false,
        )?;
        same("the function's volatility", volatility, "s".to_owned())
    }
    let ctx = TestContext::new("personal_layer_export").await;
    let produced = exports(&ctx).await;
    ctx.delete().await;
    every_link(produced)
}

// [spec:pgorm:sem:personal.erasure/test]    each field is erased by its own category, `null`, `replace`, `pseudonymise` and `delete_row`, a row one of whose erased fields deletes it deleted rather than updated; a held field is kept while its period runs and erased once it has ended; `any` erases on one link; `all` keeps a field another link holds, reported shared naming it, and erases it with the last; a pseudonymised field is reported pseudonymised, never erased; and a classified field is left
// [spec:pgorm:sem:personal.erase-function/test]    the erasure takes the tables children first, so a row referenced under `RESTRICT` is deleted after the row referencing it, reports the rows deleted and updated and each field's category, erasure, hold, links and dates, appends `erased` to the subject's choices, and is `VOLATILE`
#[pgorm_macros::test]
async fn erasure_erases_each_field_by_its_category() -> Result<(), String> {
    struct Erased {
        ada: Value,
        bo: Value,
        cy: Value,
        rows: Value,
        choices: Vec<String>,
        volatility: String,
    }
    async fn erased(ctx: &TestContext) -> Result<Erased, String> {
        let produced: Result<Erased, Error> = async {
            let inventory = school_inventory(school(), FunctionSecurity::Invoker);
            let db = migrated(ctx, &school(), &inventory.migration_file("m1")).await?;
            db.batch_execute(SCHOOL_ROWS).await?;
            let erase = "SELECT pgorm_personal.erase_educator($1, $2)";
            let key = KEY.to_vec();
            let ada = json_of(&db, erase, &[&1_i64, &key]).await?;
            let bo = json_of(&db, erase, &[&2_i64, &key]).await?;
            let cy = json_of(&db, "SELECT pgorm_personal.erase_student($1)", &[&10_i64]).await?;
            let choices = db
                .query_all(
                    "SELECT id || ' ' || kind FROM pgorm_personal.choices_educator ORDER BY seq",
                    &[],
                )
                .await?
                .iter()
                .map(|row| row.get(0))
                .collect();
            Ok(Erased {
                ada,
                bo,
                cy,
                rows: json_of(&db, LEFT, &[]).await?,
                choices,
                volatility: db
                    .query_one(
                        "SELECT provolatile::text FROM pg_proc WHERE oid = \
                         'pgorm_personal.erase_educator(bigint, bytea)'::regprocedure",
                        &[],
                    )
                    .await?
                    .get(0),
            })
        }
        .await;
        produced.map_err(|error| error.to_string())
    }
    fn by_category(erased: Result<Erased, String>) -> Result<(), String> {
        let Erased {
            ada,
            bo,
            cy,
            rows,
            choices,
            volatility,
        } = erased?;
        let erased = |column: &str, category: &str, erasure: &str, rows: u32| json!({"column": column, "category": category, "erasure": erasure, "rows": rows});
        same(
            "Ada's erasure",
            reported(&ada),
            vec![
                json!([
                    "cv_answer",
                    1,
                    0,
                    [erased("qualifications", "cv_answer", "delete_row", 1)],
                    [],
                    [],
                    []
                ]),
                json!([
                    "invoice_line",
                    0,
                    1,
                    [erased("detail", "contact", "null", 1)],
                    [],
                    [],
                    []
                ]),
                json!(["invoice", 0, 1, [erased("amount", "invoice", "null", 1)], [],
                    [{"column": "amount", "category": "invoice", "hold": "tax_records", "rows": 2, "until": null}], []]),
                json!(["educator", 0, 1, [erased("name", "contact", "null", 1)],
                    [{"column": "email", "category": "contact_email", "rows": 1}], [], []]),
                json!(["joint_note", 0, 2, [erased("teacher_id", "link", "null", 2), erased("note", "joint_note", "null", 1)], [], [],
                    [{"column": "note", "category": "joint_note", "rows": 1, "links": ["student_id"]}]]),
                json!([
                    "message",
                    0,
                    1,
                    [erased("body", "message_body", "null", 1)],
                    [],
                    [],
                    []
                ]),
                json!([
                    "remark",
                    0,
                    1,
                    [erased("body", "remark", "replace", 1)],
                    [],
                    [],
                    []
                ]),
            ],
        )?;
        same(
            "Bo's held invoice",
            reported(&bo)[2].clone(),
            json!(["invoice", 0, 0, [], [],
                [{"column": "amount", "category": "invoice", "hold": "tax_records", "rows": 1, "until": "2032-06-01T00:00:00+00:00"}], []]),
        )?;
        same(
            "Cy's erasure",
            reported(&cy),
            vec![
                json!([
                    "enrolment",
                    1,
                    0,
                    [erased("grade", "enrolment", "delete_row", 1)],
                    [],
                    [],
                    []
                ]),
                json!([
                    "joint_note",
                    0,
                    1,
                    [
                        erased("student_id", "link", "null", 1),
                        erased("note", "joint_note", "null", 1)
                    ],
                    [],
                    [],
                    []
                ]),
                json!([
                    "student",
                    1,
                    0,
                    [erased("name", "student_profile", "delete_row", 1)],
                    [],
                    [],
                    []
                ]),
            ],
        )?;
        same(
            "the report's other parts",
            json!([
                ada["outside"],
                ada["categories"],
                names(&ada, "recipients"),
                ada["records"]["hold"],
                ada["records"]["choices"],
                ada["records"]["disclosures"],
                ada["subject"]
            ]),
            json!([[], ["contact", "contact_email", "cv_answer", "invoice", "joint_note", "link", "message_body", "remark"],
                ["hosting"], "consent_records", 2, 1, {"name": "educator", "label": "Educators", "id": 1}]),
        )?;
        same(
            "the rows left",
            rows,
            json!([
                [
                    [1, null, pseudonym("ada@example.com", &KEY)],
                    [2, null, null]
                ],
                null,
                [[1, null], [2, "200"], [3, "300"], [4, "400"]],
                [[1, null], [2, null]],
                [[1, null], [2, null]],
                null,
                null,
                [[1, null, null, null], [2, null, null, null]],
                [[1, "[erased]"], [2, "[erased]"]],
                [[1, "secret"]],
            ]),
        )?;
        same(
            "the choices",
            choices,
            ["1 opt_out", "1 erased", "2 erased"]
                .map(str::to_owned)
                .to_vec(),
        )?;
        same("the function's volatility", volatility, "v".to_owned())
    }
    let ctx = TestContext::new("personal_layer_erase").await;
    let produced = erased(&ctx).await;
    ctx.delete().await;
    by_category(produced)
}

// [spec:pgorm:req:personal.pseudonymise/test]    a pseudonym is `pseudonym:` and the hexadecimal HMAC-SHA-256 of the value's UTF-8 bytes under the key, through pgcrypto in its schema; `NULL` stays `NULL`; a pseudonym is left as it is by a later erasure under another key; and the key, bound as a parameter, is found nowhere the layer writes: not in a function, the catalog, the records or the report
// [spec:pgorm:sem:personal.erase-function/test]    an erasure of a subject who has a pseudonymised field, given no key, raises `22004` before anything changes, and a second erasure of the same person changes nothing and reports no row deleted, updated, erased or pseudonymised
#[pgorm_macros::test]
async fn pseudonymising_takes_a_key_it_never_keeps() -> Result<(), String> {
    struct Keyed {
        unkeyed: String,
        unchanged: bool,
        first: Value,
        again: Value,
        changed: bool,
        email: Option<String>,
        kept: i64,
        pgcrypto: String,
    }
    async fn keyed(ctx: &TestContext) -> Result<Keyed, String> {
        let produced: Result<Keyed, Error> = async {
            let inventory = school_inventory(school(), FunctionSecurity::Definer);
            let db = migrated(ctx, &school(), &inventory.migration_file("m1")).await?;
            db.batch_execute(SCHOOL_ROWS).await?;
            let tables = [
                "educator",
                "cv_answer",
                "invoice",
                "invoice_line",
                "message",
                "joint_note",
                "remark",
                "pgorm_personal.choices_educator",
            ];
            let before = snapshot(&db, &tables).await?;
            let erase = "SELECT pgorm_personal.erase_educator($1, $2)";
            let none: Option<Vec<u8>> = None;
            let unkeyed = state(json_of(&db, erase, &[&1_i64, &none]).await);
            let unchanged = snapshot(&db, &tables).await? == before;
            let first = json_of(&db, erase, &[&1_i64, &KEY.to_vec()]).await?;
            let erased = snapshot(&db, &tables[..7]).await?;
            let again = json_of(&db, erase, &[&1_i64, &OTHER_KEY.to_vec()]).await?;
            let changed = snapshot(&db, &tables[..7]).await? != erased;
            let hex: String = KEY.iter().map(|byte| format!("{byte:02x}")).collect();
            let kept: i64 = db
                .query_one(
                    "SELECT (SELECT count(*) FROM pg_proc WHERE prosrc LIKE '%' || $1 || '%') \
                     + (SELECT count(*) FROM pgorm_personal.choices_educator AS c \
                        WHERE to_jsonb(c)::text LIKE '%' || $1 || '%') \
                     + (SELECT count(*) FROM pgorm_personal.categories AS c \
                        WHERE to_jsonb(c)::text LIKE '%' || $1 || '%') \
                     + (SELECT count(*) FROM pgorm_personal.layer AS l \
                        WHERE to_jsonb(l)::text LIKE '%' || $1 || '%')",
                    &[&hex],
                )
                .await?
                .get(0);
            let email = db
                .query_one("SELECT email FROM educator WHERE id = 1", &[])
                .await?
                .get(0);
            let kept = kept
                + i64::from(first.to_string().contains(&hex))
                + i64::from(inventory.migration_file("m1").text().contains(&hex));
            Ok(Keyed {
                unkeyed,
                unchanged,
                first,
                again,
                changed,
                email,
                kept,
                pgcrypto: db
                    .query_one(
                        "SELECT n.nspname::text FROM pg_extension AS e JOIN pg_namespace AS n ON \
                         n.oid = e.extnamespace WHERE e.extname = 'pgcrypto'",
                        &[],
                    )
                    .await?
                    .get(0),
            })
        }
        .await;
        produced.map_err(|error| error.to_string())
    }
    fn never_kept(keyed: Result<Keyed, String>) -> Result<(), String> {
        let Keyed {
            unkeyed,
            unchanged,
            first,
            again,
            changed,
            email,
            kept,
            pgcrypto,
        } = keyed?;
        same("an erasure given no key", unkeyed, "22004".to_owned())?;
        same("the rows after it", unchanged, true)?;
        same(
            "the pseudonym",
            email,
            Some(pseudonym("ada@example.com", &KEY)),
        )?;
        same(
            "the pseudonymised field",
            reported(&first)[3][4].clone(),
            json!([{"column": "email", "category": "contact_email", "rows": 1}]),
        )?;
        let changes: Vec<Value> = reported(&again)
            .iter()
            .map(|table| json!([table[1], table[2], table[3], table[4]]))
            .collect();
        same(
            "the second erasure's changes",
            changes,
            vec![json!([0, 0, [], []])],
        )?;
        same("the rows after the second erasure", changed, false)?;
        same("the key, wherever the layer writes", kept, 0)?;
        same("pgcrypto's schema", pgcrypto, "public".to_owned())
    }
    let ctx = TestContext::new("personal_layer_pseudonymise").await;
    let produced = keyed(&ctx).await;
    ctx.delete().await;
    never_kept(produced)
}

/// The platform's rows: Ada's home row, shared by every company; company 7's
/// and 8's notes about her; tickets of company 7's users 3 and 4 and
/// company 8's user 3; and users 3's and 4's audit entries.
pub(crate) const PLATFORM_ROWS: &str = "
    INSERT INTO person VALUES (1, 'Ada');
    INSERT INTO note VALUES (1, 7, 1, 'n7'), (2, 8, 1, 'n8');
    INSERT INTO ticket VALUES (1, 7, 3, 1, 't7u3'), (2, 7, 4, 1, 't7u4'), (3, 8, 3, 1, 't8u3');
    INSERT INTO audit VALUES (1, 3, 1, 'a3'), (2, 4, 1, 'a4');
";

/// The platform's personal values left, table by table.
const PLATFORM_LEFT: &str = "SELECT jsonb_build_array(
    (SELECT jsonb_agg(jsonb_build_array(id, name) ORDER BY id) FROM person),
    (SELECT jsonb_agg(jsonb_build_array(id, body) ORDER BY id) FROM note),
    (SELECT jsonb_agg(jsonb_build_array(id, text) ORDER BY id) FROM ticket),
    (SELECT jsonb_agg(jsonb_build_array(id, entry) ORDER BY id) FROM audit))";

// [spec:pgorm:sem:personal.scoped-functions/test]    a `NULL` scope the `every` does not name raises `22004` before anything changes and an `every` naming no scope `22023`; a call holding a company and a user reaches the rows of tables scoped by either holding its values, a call under every user reaches each of the company's users' rows and none of a table the company does not scope, a call under every scope reaches every table, an unscoped one among them; the tables out of reach are reported kept; and each `erased` entry holds the call's scope values, `NULL` under `every`
#[pgorm_macros::test]
async fn every_statement_is_held_to_the_scopes() -> Result<(), String> {
    struct Held {
        refused: Vec<String>,
        untouched: bool,
        export: Value,
        erasures: Vec<Value>,
        left: Value,
        entries: Vec<String>,
    }
    async fn held(ctx: &TestContext) -> Result<Held, String> {
        let produced: Result<Held, Error> = async {
            let inventory = platform_inventory();
            let db = migrated(ctx, &platform(), &inventory.migration_file("m1")).await?;
            db.batch_execute(PLATFORM_ROWS).await?;
            let erase = "SELECT pgorm_personal.erase_educator($1, $2, $3, $4)";
            let before = json_of(&db, PLATFORM_LEFT, &[]).await?;
            let none: Option<i64> = None;
            let no_scope: Vec<String> = Vec::new();
            let tenant = vec!["tenant".to_owned()];
            let refused = vec![
                state(json_of(&db, erase, &[&1_i64, &none, &none, &no_scope]).await),
                state(json_of(&db, erase, &[&1_i64, &Some(7_i64), &none, &no_scope]).await),
                state(json_of(&db, erase, &[&1_i64, &Some(7_i64), &Some(3_i64), &tenant]).await),
            ];
            let untouched = json_of(&db, PLATFORM_LEFT, &[]).await? == before;
            let users = vec!["user_id".to_owned()];
            let export = json_of(
                &db,
                "SELECT pgorm_personal.export_educator($1, $2, $3, $4)",
                &[&1_i64, &Some(7_i64), &none, &users],
            )
            .await?;
            let every = vec!["company_id".to_owned(), "user_id".to_owned()];
            let mut erasures = Vec::new();
            for (company, user, under) in [
                (Some(7_i64), Some(3_i64), &no_scope),
                (Some(7), None, &users),
                (None, None, &every),
            ] {
                let report = json_of(&db, erase, &[&1_i64, &company, &user, under]).await?;
                erasures.push(json!([
                    reported(&report)
                        .iter()
                        .map(|t| json!([t[0], t[2]]))
                        .collect::<Vec<_>>(),
                    report["outside"]
                ]));
            }
            let entries = db
                .query_all(
                    "SELECT concat_ws(' ', kind, coalesce(company_id::text, 'every'), \
                     coalesce(user_id::text, 'every')) FROM pgorm_personal.choices_educator ORDER BY seq",
                    &[],
                )
                .await?
                .iter()
                .map(|row| row.get(0))
                .collect();
            Ok(Held {
                refused,
                untouched,
                export,
                erasures,
                left: json_of(&db, PLATFORM_LEFT, &[]).await?,
                entries,
            })
        }
        .await;
        produced.map_err(|error| error.to_string())
    }
    fn to_the_scopes(held: Result<Held, String>) -> Result<(), String> {
        let Held {
            refused,
            untouched,
            export,
            erasures,
            left,
            entries,
        } = held?;
        same(
            "the calls refused",
            refused,
            ["22004", "22004", "22023"].map(str::to_owned).to_vec(),
        )?;
        same("the rows after them", untouched, true)?;
        same(
            "company 7's export under every user",
            exported(&export),
            vec![
                json!(["note", [[1, ["body"]]]]),
                json!(["ticket", [[1, ["text"]], [2, ["text"]]]]),
            ],
        )?;
        let outside = |tables: &[&str]| {
            json!(
                tables
                    .iter()
                    .map(|t| json!({"schema": "public", "table": t}))
                    .collect::<Vec<_>>()
            )
        };
        same(
            "the erasures",
            erasures,
            vec![
                json!([
                    [["audit", 1], ["note", 1], ["ticket", 1]],
                    outside(&["person"])
                ]),
                json!([[["ticket", 1]], outside(&["audit", "person"])]),
                json!([
                    [["audit", 1], ["note", 1], ["person", 1], ["ticket", 1]],
                    outside(&[])
                ]),
            ],
        )?;
        same(
            "the rows left",
            left,
            json!([
                [[1, null]],
                [[1, null], [2, null]],
                [[1, null], [2, null], [3, null]],
                [[1, null], [2, null]]
            ]),
        )?;
        same(
            "the erased entries",
            entries,
            ["erased 7 3", "erased 7 every", "erased every every"]
                .map(str::to_owned)
                .to_vec(),
        )
    }
    let ctx = TestContext::new("personal_layer_scopes").await;
    let produced = held(&ctx).await;
    ctx.delete().await;
    to_the_scopes(produced)
}

/// What each role reaching the school's export saw, as text: its rows of
/// `cv_answer`, or the SQLSTATE refusing it.
async fn reached(db: &DatabaseConnection, role: &str) -> Result<String, Error> {
    db.batch_execute(&format!("SET ROLE \"{role}\"")).await?;
    let export = json_of(db, "SELECT pgorm_personal.export_educator($1)", &[&1_i64]).await;
    db.batch_execute("RESET ROLE").await?;
    Ok(match export {
        Ok(export) => exported(&export)
            .first()
            .map_or_else(String::new, ToString::to_string),
        Err(error) => state::<()>(Err(error)),
    })
}

/// Each generated function's security, `search_path` and whether `role`
/// may execute it.
async fn functions_of(db: &DatabaseConnection, role: &str) -> Result<Vec<String>, Error> {
    let rows = db
        .query_all(
            "SELECT p.proname || ' ' || p.prosecdef || ' ' || array_to_string(p.proconfig, ',') \
             || ' ' || has_function_privilege($1, p.oid, 'EXECUTE') FROM pg_proc AS p \
             WHERE p.pronamespace = 'pgorm_personal'::regnamespace ORDER BY p.proname",
            &[&role],
        )
        .await?;
    Ok(rows.iter().map(|row| row.get(0)).collect())
}

// [spec:pgorm:req:personal.function-security/test]    under `Invoker` a role granted `EXECUTE` alone is refused the tables, and granted them reads under their row-level security; a later file under `Definer` replaces every function keeping its grants, and the same role exports through the owner's privileges with none of its own; each function sets `search_path` to `pg_catalog, pg_temp`, and a role never granted `EXECUTE` is refused it, `PUBLIC`'s revoked
#[pgorm_macros::test]
async fn function_security_decides_whom_a_function_reaches() -> Result<(), String> {
    struct Reach {
        invoker: Vec<String>,
        definer: Vec<String>,
        functions: Vec<Vec<String>>,
        stranger: String,
    }
    async fn reach(ctx: &TestContext, reader: &str, stranger: &str) -> Result<Reach, String> {
        let produced: Result<Reach, Error> = async {
            let invoker = school_inventory(school(), FunctionSecurity::Invoker);
            let db = migrated(ctx, &school(), &invoker.migration_file("m1")).await?;
            db.batch_execute(SCHOOL_ROWS).await?;
            db.batch_execute(
                "UPDATE cv_answer SET qualifications = 'hidden' WHERE id = 1; \
                              INSERT INTO cv_answer VALUES (3, 1, 'BA', NULL)",
            )
            .await?;
            db.batch_execute(&format!(
                "CREATE ROLE \"{reader}\" NOLOGIN; CREATE ROLE \"{stranger}\" NOLOGIN; \
                 GRANT USAGE ON SCHEMA pgorm_personal TO \"{reader}\", \"{stranger}\"; \
                 GRANT EXECUTE ON FUNCTION pgorm_personal.export_educator(bigint) TO \"{reader}\""
            ))
            .await?;
            let mut invoked = vec![reached(&db, reader).await?];
            db.batch_execute(&format!(
                "GRANT SELECT ON ALL TABLES IN SCHEMA public, pgorm_personal TO \"{reader}\"; \
                 ALTER TABLE cv_answer ENABLE ROW LEVEL SECURITY; \
                 CREATE POLICY shown ON cv_answer FOR SELECT TO \"{reader}\" \
                 USING (qualifications <> 'hidden')"
            ))
            .await?;
            invoked.push(reached(&db, reader).await?);
            let mut functions = vec![functions_of(&db, reader).await?];
            let definer = school_inventory(school(), FunctionSecurity::Definer);
            db.batch_execute(definer.migration_file("m2").text())
                .await?;
            db.batch_execute(&format!(
                "REVOKE SELECT ON ALL TABLES IN SCHEMA public, pgorm_personal FROM \"{reader}\""
            ))
            .await?;
            let defined = vec![reached(&db, reader).await?];
            functions.push(functions_of(&db, reader).await?);
            db.batch_execute(&format!("SET ROLE \"{stranger}\""))
                .await?;
            let stranger_called = json_of(
                &db,
                "SELECT pgorm_personal.erase_educator($1, $2)",
                &[&1_i64, &KEY.to_vec()],
            )
            .await;
            db.batch_execute("RESET ROLE").await?;
            Ok(Reach {
                invoker: invoked,
                definer: defined,
                functions,
                stranger: state(stranger_called),
            })
        }
        .await;
        produced.map_err(|error| error.to_string())
    }
    fn whom_it_reaches(reach: Result<Reach, String>) -> Result<(), String> {
        let Reach {
            invoker,
            definer,
            functions,
            stranger,
        } = reach?;
        same(
            "the invoker's reach",
            invoker,
            vec![
                "42501".to_owned(),
                json!(["cv_answer", [[3, ["qualifications", "reviewer_note"]]]]).to_string(),
            ],
        )?;
        same(
            "the definer's reach",
            definer,
            vec![
                json!([
                    "cv_answer",
                    [
                        [1, ["qualifications", "reviewer_note"]],
                        [3, ["qualifications", "reviewer_note"]]
                    ]
                ])
                .to_string(),
            ],
        )?;
        let path = "search_path=pg_catalog, pg_temp";
        let listed = |security: bool| {
            [
                ("disclose_educator", false),
                ("disclose_student", false),
                ("erase_educator", false),
                ("erase_student", false),
                ("export_educator", true),
                ("export_student", false),
                ("opt_in_educator", false),
                ("opt_in_student", false),
                ("opt_out_educator", false),
                ("opt_out_student", false),
                ("recipients_educator", false),
                ("recipients_student", false),
                ("sweep", false),
            ]
            .map(|(name, granted)| format!("{name} {security} {path} {granted}"))
            .to_vec()
        };
        same(
            "the functions",
            functions,
            vec![listed(false), listed(true)],
        )?;
        same(
            "a role never granted the erasure",
            stranger,
            "42501".to_owned(),
        )
    }
    let ctx = TestContext::new("personal_layer_security").await;
    let reader = scoped_db_name("personal_layer_reader");
    let stranger = scoped_db_name("personal_layer_stranger");
    let produced = reach(&ctx, &reader, &stranger).await;
    if let Ok(db) = ctx.db.get().await {
        for role in [&reader, &stranger] {
            let _ = db
                .batch_execute(&format!(
                    "RESET ROLE; DROP OWNED BY \"{role}\"; DROP ROLE IF EXISTS \"{role}\""
                ))
                .await;
        }
    }
    ctx.delete().await;
    whom_it_reaches(produced)
}

// [spec:pgorm:def:personal.catalog/test]    applied, the catalog holds each declaration's row, each column of a table linking a subject, its security and the layer's digest, and each personal and classified column carries the comment its shape gives; a later file replaces the catalog's rows whole, so it states that file's declarations and no other
// [spec:pgorm:req:personal.function-security/test]    a later file drops the layer's functions it does not declare and keeps a function of the program's own in the layer's schema
#[pgorm_macros::test]
async fn a_new_file_replaces_the_catalog_whole() -> Result<(), String> {
    struct Replaced {
        first: Value,
        comments: Vec<(Option<String>, Option<String>)>,
        second: Value,
        functions: Vec<String>,
    }
    async fn catalog(db: &DatabaseConnection) -> Result<Value, Error> {
        json_of(
            db,
            "SELECT jsonb_build_array(
                (SELECT jsonb_agg(name ORDER BY name) FROM pgorm_personal.subjects),
                (SELECT jsonb_agg(name ORDER BY name) FROM pgorm_personal.categories),
                (SELECT count(*) FROM pgorm_personal.columns),
                (SELECT jsonb_agg(jsonb_build_array(digest, security)) FROM pgorm_personal.layer),
                (SELECT to_jsonb(c) - 'table_schema' FROM pgorm_personal.columns AS c
                  WHERE table_name = 'joint_note' AND column_name = 'note'))",
            &[],
        )
        .await
    }
    async fn replaced(ctx: &TestContext) -> Result<Replaced, String> {
        let produced: Result<Replaced, Error> = async {
            let tables = school();
            let first = school_inventory(school(), FunctionSecurity::Invoker);
            let db = migrated(ctx, &tables, &first.migration_file("m1")).await?;
            let mut catalogs = vec![catalog(&db).await?];
            let mut comments = Vec::new();
            for (table, column) in [
                ("educator", "email"),
                ("joint_note", "note"),
                ("api_token", "token"),
                ("message", "sender_id"),
            ] {
                let shape = tables
                    .iter()
                    .find(|shape| shape.table().table().to_string() == table);
                let stored: Option<String> = db
                    .query_one(
                        "SELECT col_description(($1 || '.' || $2)::regclass, \
                         (SELECT attnum FROM pg_attribute WHERE attrelid = ($1 || '.' || $2)::regclass \
                          AND attname = $3)::integer)",
                        &[&"public", &table, &column],
                    )
                    .await?
                    .get(0);
                comments.push((stored, shape.and_then(|shape| shape.column_comment(column))));
            }
            db.batch_execute(
                "CREATE FUNCTION pgorm_personal.helper() RETURNS integer LANGUAGE sql AS 'SELECT 1'",
            )
            .await?;
            let kept: Vec<TableShape> = school()
                .into_iter()
                .filter(|shape| {
                    !["student", "enrolment", "joint_note", "remark"]
                        .contains(&shape.table().table().to_string().as_str())
                })
                .collect();
            let second = school_inventory(kept, FunctionSecurity::Definer);
            db.batch_execute(second.migration_file("m2").text()).await?;
            catalogs.push(catalog(&db).await?);
            let functions = db
                .query_all(
                    "SELECT proname::text FROM pg_proc WHERE pronamespace = \
                     'pgorm_personal'::regnamespace ORDER BY proname",
                    &[],
                )
                .await?
                .iter()
                .map(|row| row.get(0))
                .collect();
            let digests = json!([first.digest(), second.digest()]);
            Ok(Replaced {
                first: json!([catalogs[0].clone(), digests[0]]),
                comments,
                second: json!([catalogs[1].clone(), digests[1]]),
                functions,
            })
        }
        .await;
        produced.map_err(|error| error.to_string())
    }
    fn whole(replaced: Result<Replaced, String>) -> Result<(), String> {
        let Replaced {
            first,
            comments,
            second,
            functions,
        } = replaced?;
        let digest = first[1].clone();
        same(
            "the first catalog",
            first[0].clone(),
            json!([
                ["educator", "student"],
                ["api_token", "contact", "contact_email", "cv_answer", "enrolment", "invoice", "joint_note", "link", "message_body", "remark", "student_profile"],
                34,
                [[digest, "invoker"]],
                {"table_name": "joint_note", "column_name": "note", "subject": null, "category": "joint_note",
                 "link": "all(student_id, teacher_id)", "label": "joint_note: note", "clock": false}
            ]),
        )?;
        for (stored, declared) in &comments {
            same("a column's comment", stored, declared)?;
        }
        same(
            "the subject column's comment",
            comments[3].clone(),
            (None, None),
        )?;
        let digest = second[1].clone();
        same(
            "the second catalog",
            second[0].clone(),
            json!([
                ["educator"],
                [
                    "api_token",
                    "contact",
                    "contact_email",
                    "cv_answer",
                    "invoice",
                    "message_body"
                ],
                21,
                [[digest, "definer"]],
                null
            ]),
        )?;
        same(
            "the functions left",
            functions,
            [
                "disclose_educator",
                "erase_educator",
                "export_educator",
                "helper",
                "opt_in_educator",
                "opt_out_educator",
                "recipients_educator",
                "sweep",
            ]
            .map(str::to_owned)
            .to_vec(),
        )
    }
    let ctx = TestContext::new("personal_layer_catalog").await;
    let produced = replaced(&ctx).await;
    ctx.delete().await;
    whole(produced)
}
