#![cfg(feature = "with-json")]
//! An inventory's calls of its layer through pgorm's API, against a scratch
//! database the layer is applied to: the export and its field names, its
//! masked `Debug` and its serialization; the erasure and its report; the
//! key a pseudonymising erasure is given; the digest check every call makes
//! and the refusals made before anything is sent; the `_for` forms under a
//! context; `verify` over the database's catalogs; and the ledger's reports
//! over an export and an erasure.

use pgorm::{
    Connection, ConnectionMut, DatabaseConnection, Error, Every, Schema, Transact,
    personal::{
        ErasureReport, FunctionSecurity, Gap, Inventory, LayerSource, Period, PeriodEnd,
        PersonalError, PseudonymKey, ReportOfErasure, ReportOfExport, SubjectExport, SubjectValue,
    },
    tests_cfg::scoped::{CompanyAdmin, CompanyId, Member, UserId},
};
use pgorm_test_regime::{ErasureNotice, Ledger, Portable};
use serde_json::{Value, json};

use crate::common::TestContext;
use crate::personal_declare_tests::same;
use crate::personal_layer_live_tests::{KEY, PLATFORM_ROWS, SCHOOL_ROWS, migrated, pseudonym};
use crate::personal_layer_tests::{platform, platform_inventory, school, school_inventory};
use crate::personal_regime_tests::{educator, invoice, privacy};

/// A club's members, declared through the derives: a member's name read
/// into the field `name` from the column `full_name`.
pub(crate) mod club {
    pub mod privacy {
        use pgorm::ValueType;
        use pgorm::personal::*;

        #[derive(Clone, Copy, Debug, PartialEq, Eq, ValueType, Subject)]
        #[pgorm(subject(name = "member", label = "Members"))]
        pub struct MemberId(pub i64);

        #[derive(Recipient)]
        #[pgorm(kind = Processor, countries = ["NO"])]
        pub struct Hosting;

        #[derive(Activity)]
        #[pgorm(
            purposes = ["running the club"],
            recipients = (Hosting,),
            gate = none,
            automated_decisions = [],
        )]
        pub struct Membership;

        #[derive(PersonalData)]
        #[pgorm(label = "Contact", activity = Membership, retain = until_erasure, erase = null)]
        pub struct Contact;
    }

    pub mod member {
        use pgorm::entity::prelude::*;

        #[derive(Clone, Debug, PartialEq, Entity)]
        #[pgorm(table_name = "member")]
        pub struct Model {
            #[pgorm(primary_key, auto_increment = false)]
            pub id: super::privacy::MemberId,
            #[pgorm(column_name = "full_name", personal = super::privacy::Contact)]
            pub name: Option<String>,
        }

        #[derive(Copy, Clone, Debug, Relation)]
        pub enum Relation {}
    }

    pub(crate) fn inventory() -> pgorm::personal::Inventory {
        pgorm::personal::Inventory::new()
            .entity::<member::Entity>()
            .functions(pgorm::personal::FunctionSecurity::Invoker)
            .evidence(
                pgorm::personal::Period::Years(3),
                pgorm::personal::HoldDef::new("consent_records"),
            )
            .build()
            .expect("the club's inventory builds")
    }
}

/// Every scope's every value: a platform acting as the controller of its
/// own processing.
#[derive(Clone, Copy, Debug, pgorm::ScopeContext)]
struct Controller {
    companies: Every<CompanyId>,
    users: Every<UserId>,
}

/// The school's personal values, table by table, which an unchanged
/// database gives again.
const VALUES: &str = "SELECT jsonb_build_array(
    (SELECT jsonb_agg(jsonb_build_array(id, name, email) ORDER BY id) FROM educator),
    (SELECT jsonb_agg(jsonb_build_array(id, qualifications) ORDER BY id) FROM cv_answer),
    (SELECT jsonb_agg(jsonb_build_array(id, amount) ORDER BY id) FROM invoice),
    (SELECT jsonb_agg(jsonb_build_array(id, body) ORDER BY id) FROM message))";

fn educator_one() -> SubjectValue {
    SubjectValue::new("educator", 1_i64)
}

async fn values(db: &DatabaseConnection) -> Result<Value, Error> {
    Ok(db.query_one(VALUES, &[]).await?.get::<_, Value>(0))
}

/// What an export holds of each table: its rows' keys and, for each field,
/// its field, column, label and category.
fn exported(export: &SubjectExport) -> Vec<Value> {
    export
        .tables
        .iter()
        .map(|table| {
            let rows: Vec<Value> = table
                .rows
                .iter()
                .map(|row| {
                    let fields: Vec<Value> = row
                        .fields
                        .iter()
                        .map(|f| json!([f.field, f.column, f.label, f.category]))
                        .collect();
                    json!([row.key, fields])
                })
                .collect();
            json!([table.table, rows])
        })
        .collect()
}

/// What an erasure report says of each table: the rows deleted and
/// updated, and each field erased, pseudonymised, held and shared.
fn reported(report: &ErasureReport) -> Vec<Value> {
    report
        .tables
        .iter()
        .map(|t| {
            json!([
                t.table,
                t.deleted,
                t.updated,
                t.erased
                    .iter()
                    .map(|f| json!([f.field, f.column, f.category, f.erasure, f.rows]))
                    .collect::<Vec<_>>(),
                t.pseudonymised
                    .iter()
                    .map(|f| json!([f.field, f.category, f.rows]))
                    .collect::<Vec<_>>(),
                t.held
                    .iter()
                    .map(|f| json!([f.field, f.hold, f.rows, f.until.map(|u| u.to_string())]))
                    .collect::<Vec<_>>(),
                t.shared
                    .iter()
                    .map(|f| json!([f.field, f.rows, f.links]))
                    .collect::<Vec<_>>(),
            ])
        })
        .collect()
}

fn names<T>(items: &[T], name: fn(&T) -> &str) -> Vec<String> {
    items.iter().map(|item| name(item).to_owned()).collect()
}

// [spec:pgorm:req:personal.export/test]    the export runs on a connection that may only read and returns the subject, the digest, the categories, activities, recipients and holds its fields name each once with their facts, table by table each row's key and each field's field and column name, label and category, and the subject's choices and disclosures; its `Debug` masks every value and its serialization writes them; a derived entity's field is named by its model's field beside its column
#[pgorm_macros::test]
async fn an_export_names_fields_and_masks_values() -> Result<(), String> {
    struct Exported {
        export: SubjectExport,
        digest: String,
        member: SubjectExport,
    }
    async fn exports(ctx: &TestContext) -> Result<Exported, String> {
        let produced: Result<Exported, Error> = async {
            let inventory = school_inventory(school(), FunctionSecurity::Invoker);
            let db = migrated(ctx, &school(), &inventory.migration_file("m1")).await?;
            db.batch_execute(SCHOOL_ROWS).await?;
            let export = inventory.export(&db.read_only(), &educator_one()).await?;
            let club = club::inventory();
            let tables = [pgorm::TableShape::of::<club::member::Entity>()];
            db.batch_execute("DROP SCHEMA pgorm_personal CASCADE")
                .await?;
            let schema = Schema::new();
            db.batch_execute(&schema.create_table_from_shape(&tables[0])?.to_string())
                .await?;
            db.batch_execute(club.migration_file("m2").text()).await?;
            db.batch_execute("INSERT INTO member VALUES (1, 'Kim')")
                .await?;
            let member = club.export(&db, &club::privacy::MemberId(1)).await?;
            Ok(Exported {
                export,
                digest: inventory.digest(),
                member,
            })
        }
        .await;
        produced.map_err(|error| error.to_string())
    }
    fn named_and_masked(produced: Result<Exported, String>) -> Result<(), String> {
        let Exported {
            export,
            digest,
            member,
        } = produced?;
        let field = |name: &str, category: &str| {
            json!([name, name, format!("{category}: {name}"), category])
        };
        same(
            "Ada's educator row",
            exported(&export)[3].clone(),
            json!(["educator", [[{"id": 1}, [field("name", "contact"), field("email", "contact_email")]]]]),
        )?;
        same(
            "the tables",
            exported(&export)
                .iter()
                .map(|table| table[0].clone())
                .collect::<Vec<_>>(),
            [
                "cv_answer",
                "invoice_line",
                "invoice",
                "educator",
                "joint_note",
                "message",
                "remark",
            ]
            .map(Value::from)
            .to_vec(),
        )?;
        same(
            "the subject",
            (
                export.subject.name.as_str(),
                export.subject.label.as_str(),
                export.subject.id.clone(),
            ),
            ("educator", "Educators", json!(1)),
        )?;
        same("the digest", export.digest.clone(), digest)?;
        same(
            "the declarations named",
            (
                names(&export.categories, |c| c.name()),
                names(&export.activities, |a| a.name()),
                names(&export.recipients, |r| r.name()),
                names(&export.holds, |h| h.name()),
            ),
            (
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
                .map(str::to_owned)
                .to_vec(),
                vec!["teaching".to_owned()],
                vec!["hosting".to_owned()],
                vec!["tax_records".to_owned()],
            ),
        )?;
        same(
            "the choices and disclosures",
            (
                export
                    .choices
                    .iter()
                    .map(|choice| format!("{:?} {:?}", choice.kind, choice.activity))
                    .collect::<Vec<_>>(),
                export
                    .disclosures
                    .iter()
                    .map(|d| format!("{} {:?} {:?}", d.recipient, d.categories, d.source))
                    .collect::<Vec<_>>(),
            ),
            (
                vec!["OptOut Some(\"teaching\")".to_owned()],
                vec!["hosting [\"contact\"] Some(\"support desk\")".to_owned()],
            ),
        )?;
        let debug = format!("{export:?}");
        same(
            "the Debug masks every value",
            (
                debug.contains("ada@example.com"),
                debug.contains("PhD"),
                debug.contains("<personal>"),
            ),
            (false, false, true),
        )?;
        let serialized = serde_json::to_value(&export).map_err(|e| e.to_string())?;
        same(
            "the serialization writes them",
            (
                serialized["tables"][3]["rows"][0]["fields"][1]["value"].clone(),
                serialized["categories"][3]["retain_for"].clone(),
                serialized["holds"][0]["label"].clone(),
                serialized["subject"]["id"].clone(),
            ),
            (
                json!("ada@example.com"),
                json!("6 years"),
                json!("Tax records"),
                json!(1),
            ),
        )?;
        same(
            "a derived field and its column",
            exported(&member),
            vec![
                json!(["member", [[{"id": 1}, [["name", "full_name", "Contact: name", "contact"]]]]]),
            ],
        )
    }
    let ctx = TestContext::new("personal_api_export").await;
    let produced = exports(&ctx).await;
    ctx.delete().await;
    named_and_masked(produced)
}

// [spec:pgorm:req:personal.erase/test]    the erasure returns table by table the rows deleted and updated and each field's field, category, erasure and rows, a pseudonymised field as pseudonymised, a held field's hold, rows and the end of its period, absent while one has not started, a shared field's rows and links, the categories reached, the recipients declared and disclosed to, and the records kept; a second erasure changes nothing; on a transaction it rolls back with the program's work; and a subject who pseudonymises given no key is refused before anything is sent
// [spec:pgorm:req:personal.key/test]    a key shorter than 32 bytes is refused, its `Debug` is `<redacted>`, and the keyed erasure pseudonymises under it, keeping nothing of it
#[pgorm_macros::test]
async fn erasure_reports_each_field_and_takes_its_key() -> Result<(), String> {
    struct Erased {
        unkeyed: String,
        untouched: bool,
        rolled_back: bool,
        ada: ErasureReport,
        again: ErasureReport,
        bo: ErasureReport,
        left: Value,
        short: String,
        key: String,
    }
    async fn erasures(ctx: &TestContext) -> Result<Erased, String> {
        let produced: Result<Erased, Error> = async {
            let inventory = school_inventory(school(), FunctionSecurity::Invoker);
            let db = migrated(ctx, &school(), &inventory.migration_file("m1")).await?;
            db.batch_execute(SCHOOL_ROWS).await?;
            let before = values(&db).await?;
            let unkeyed = match inventory.erase(&db, &educator_one()).await {
                Err(Error::Personal(refusal)) => refusal.to_string(),
                other => format!("{other:?}"),
            };
            let untouched = values(&db).await? == before;
            let key = PseudonymKey::new(KEY)?;
            let keyed = inventory.key(&key);
            let bo = SubjectValue::new("educator", 2_i64);
            let mut conn = ctx.db.get().await?;
            let rolled = conn
                .transaction(async |tx| {
                    keyed.erase(&*tx, &bo).await?;
                    Err::<(), Error>(Error::Custom("the request was withdrawn".to_owned()))
                })
                .await;
            drop(conn);
            let rolled_back = rolled.is_err() && values(&db).await? == before;
            let ada = keyed.erase(&db, &educator_one()).await?;
            let again = keyed.erase(&db, &educator_one()).await?;
            let bo = keyed.erase(&db, &bo).await?;
            Ok(Erased {
                unkeyed,
                untouched,
                rolled_back,
                ada,
                again,
                bo,
                left: values(&db).await?,
                short: match PseudonymKey::new([1; 8]) {
                    Err(refusal) => refusal.to_string(),
                    Ok(key) => format!("{key:?}"),
                },
                key: format!("{key:?}"),
            })
        }
        .await;
        produced.map_err(|error| error.to_string())
    }
    fn by_field(erased: Result<Erased, String>) -> Result<(), String> {
        let Erased {
            unkeyed,
            untouched,
            rolled_back,
            ada,
            again,
            bo,
            left,
            short,
            key,
        } = erased?;
        same(
            "the unkeyed erasure",
            (unkeyed.as_str(), untouched),
            (
                "erasing the subject `educator` pseudonymises `contact_email`, so it is given the \
                 key: `inventory.key(&key).erase(..)`",
                true,
            ),
        )?;
        same("the rolled-back erasure", rolled_back, true)?;
        let erased = |name: &str, category: &str, erasure: &str, rows: u64| {
            json!([name, name, category, erasure, rows])
        };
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
                json!([
                    "invoice",
                    0,
                    1,
                    [erased("amount", "invoice", "null", 1)],
                    [],
                    [["amount", "tax_records", 2, null]],
                    []
                ]),
                json!([
                    "educator",
                    0,
                    1,
                    [erased("name", "contact", "null", 1)],
                    [["email", "contact_email", 1]],
                    [],
                    []
                ]),
                json!([
                    "joint_note",
                    0,
                    2,
                    [
                        erased("teacher_id", "link", "null", 2),
                        erased("note", "joint_note", "null", 1)
                    ],
                    [],
                    [],
                    [["note", 1, ["student_id"]]]
                ]),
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
            "the report's other parts",
            (
                ada.outside.len(),
                names(&ada.categories, |c| c.name()),
                names(&ada.recipients.declared, |r| r.name()),
                ada.recipients
                    .disclosed
                    .iter()
                    .map(|d| (d.recipient.clone(), d.times.len(), d.categories.clone()))
                    .collect::<Vec<_>>(),
                (
                    ada.records.hold.as_str(),
                    ada.records.choices,
                    ada.records.disclosures,
                ),
                ada.subject.id.clone(),
            ),
            (
                0,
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
                .map(str::to_owned)
                .to_vec(),
                vec!["hosting".to_owned()],
                vec![("hosting".to_owned(), 1, vec!["contact".to_owned()])],
                ("consent_records", 2, 1),
                json!(1),
            ),
        )?;
        same(
            "a second erasure changes nothing",
            again
                .tables
                .iter()
                .map(|t| (t.deleted, t.updated, t.erased.len(), t.pseudonymised.len()))
                .filter(|counts| *counts != (0, 0, 0, 0))
                .count(),
            0,
        )?;
        same(
            "Bo's held invoice",
            bo.tables
                .iter()
                .find(|t| t.table == "invoice")
                .map(|t| t.held.iter().map(|h| h.until).collect::<Vec<_>>()),
            Some(vec![Some(PeriodEnd::At(
                "2032-06-01T00:00:00Z".parse().map_err(|e| format!("{e}"))?,
            ))]),
        )?;
        same(
            "the values left",
            left,
            json!([
                [
                    [1, null, pseudonym("ada@example.com", &KEY)],
                    [2, null, null]
                ],
                null,
                [[1, null], [2, "200"], [3, "300"], [4, "400"]],
                [[1, null], [2, null]]
            ]),
        )?;
        same(
            "the key",
            (short.as_str(), key.as_str()),
            (
                "a pseudonymisation key holds at least 32 bytes, and this one holds 8",
                "<redacted>",
            ),
        )
    }
    let ctx = TestContext::new("personal_api_erase").await;
    let produced = erasures(&ctx).await;
    ctx.delete().await;
    by_field(produced)
}

// [spec:pgorm:req:personal.export/test]    a call is one statement that compares the catalog's digest with the inventory's and calls the function only where they agree: a database with no layer, and one whose layer holds another digest, are `Drift` naming both, nothing read or changed; and a subject the inventory does not hold is `UnknownSubject`
#[pgorm_macros::test]
async fn calls_refuse_a_drifted_layer() -> Result<(), String> {
    struct Refused {
        missing: Result<SubjectExport, Error>,
        other: Result<SubjectExport, Error>,
        erased: Result<ErasureReport, Error>,
        untouched: bool,
        unknown: Result<SubjectExport, Error>,
        digests: (String, String),
    }
    async fn refusals(ctx: &TestContext) -> Result<Refused, String> {
        let produced: Result<Refused, Error> = async {
            let frozen = school_inventory(school(), FunctionSecurity::Invoker);
            let current = school_inventory(school(), FunctionSecurity::Definer);
            let db = ctx.db.get().await?;
            let schema = Schema::new();
            for shape in &school() {
                db.batch_execute(&schema.create_table_from_shape(shape)?.to_string())
                    .await?;
            }
            let missing = current.export(&db, &educator_one()).await;
            db.batch_execute(frozen.migration_file("m1").text()).await?;
            db.batch_execute(SCHOOL_ROWS).await?;
            let before = values(&db).await?;
            let other = current.export(&db, &educator_one()).await;
            let key = PseudonymKey::new(KEY)?;
            let erased = current.key(&key).erase(&db, &educator_one()).await;
            Ok(Refused {
                missing,
                other,
                erased,
                untouched: values(&db).await? == before,
                unknown: frozen
                    .export(&db, &SubjectValue::new("visitor", 1_i64))
                    .await,
                digests: (frozen.digest(), current.digest()),
            })
        }
        .await;
        produced.map_err(|error| error.to_string())
    }
    fn as_drift(refused: Result<Refused, String>) -> Result<(), String> {
        let Refused {
            missing,
            other,
            erased,
            untouched,
            unknown,
            digests: (frozen, current),
        } = refused?;
        let drift = |from: Option<&str>| {
            Some(PersonalError::Drift {
                from: LayerSource::Database,
                frozen: from.map(str::to_owned),
                current: current.clone(),
            })
        };
        let personal = |result: Result<(), Error>| match result {
            Err(Error::Personal(refusal)) => Some(refusal),
            _ => None,
        };
        same("no layer", personal(missing.map(drop)), drift(None))?;
        same(
            "another digest",
            personal(other.map(drop)),
            drift(Some(&frozen)),
        )?;
        same(
            "the erasure",
            personal(erased.map(drop)),
            drift(Some(&frozen)),
        )?;
        same("nothing changed", untouched, true)?;
        same(
            "an unknown subject",
            personal(unknown.map(drop)),
            Some(PersonalError::UnknownSubject {
                subject: "visitor".to_owned(),
            }),
        )
    }
    let ctx = TestContext::new("personal_api_drift").await;
    let produced = refusals(&ctx).await;
    ctx.delete().await;
    as_drift(produced)
}

/// What an export reaches of each table: its name and its rows' keys.
fn reached(export: &SubjectExport) -> Vec<(String, Vec<Value>)> {
    export
        .tables
        .iter()
        .map(|t| {
            let keys = t.rows.iter().map(|row| row.key["id"].clone()).collect();
            (t.table.clone(), keys)
        })
        .collect()
}

// [spec:pgorm:req:personal.calls-for/test]    the `_for` forms pass the context's scope values to the layer and name each scope it holds under `Every` in `every`: a member's export reaches their company's and user's rows and no unscoped table, an administrator's every user of the company, a controller's every row; an erasure under a member reports the unscoped table kept outside and records their scope values
#[pgorm_macros::test]
async fn calls_for_pass_the_context_scope_values() -> Result<(), String> {
    struct Scoped {
        member: SubjectExport,
        admin: SubjectExport,
        controller: SubjectExport,
        erased: ErasureReport,
        entries: Vec<String>,
    }
    async fn scoped(ctx: &TestContext) -> Result<Scoped, String> {
        let produced: Result<Scoped, Error> = async {
            let inventory = platform_inventory();
            let db = migrated(ctx, &platform(), &inventory.migration_file("m1")).await?;
            db.batch_execute(PLATFORM_ROWS).await?;
            let ada = educator_one();
            let member = Member {
                company: CompanyId(7),
                user: UserId(3),
            };
            let admin = CompanyAdmin {
                company: CompanyId(7),
                users: Every::new(),
            };
            let controller = Controller {
                companies: Every::new(),
                users: Every::new(),
            };
            let exports = (
                inventory.export_for(&db, &member, &ada).await?,
                inventory.export_for(&db, &admin, &ada).await?,
                inventory.export_for(&db, &controller, &ada).await?,
            );
            let erased = inventory.erase_for(&db, &member, &ada).await?;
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
            Ok(Scoped {
                member: exports.0,
                admin: exports.1,
                controller: exports.2,
                erased,
                entries,
            })
        }
        .await;
        produced.map_err(|error| error.to_string())
    }
    fn under_each_context(scoped: Result<Scoped, String>) -> Result<(), String> {
        let Scoped {
            member,
            admin,
            controller,
            erased,
            entries,
        } = scoped?;
        let rows = |table: &str, keys: &[i64]| {
            (
                table.to_owned(),
                keys.iter().map(|k| json!(k)).collect::<Vec<_>>(),
            )
        };
        same(
            "a member's export",
            reached(&member),
            vec![
                rows("audit", &[1]),
                rows("note", &[1]),
                rows("ticket", &[1]),
            ],
        )?;
        same(
            "an administrator's export",
            reached(&admin),
            vec![rows("note", &[1]), rows("ticket", &[1, 2])],
        )?;
        same(
            "a controller's export",
            reached(&controller),
            vec![
                rows("audit", &[1, 2]),
                rows("note", &[1, 2]),
                rows("person", &[1]),
                rows("ticket", &[1, 2, 3]),
            ],
        )?;
        same(
            "a member's erasure",
            (
                erased
                    .tables
                    .iter()
                    .map(|t| (t.table.clone(), t.updated))
                    .collect::<Vec<_>>(),
                erased
                    .outside
                    .iter()
                    .map(|t| t.table.clone())
                    .collect::<Vec<_>>(),
            ),
            (
                vec![
                    ("audit".to_owned(), 1),
                    ("note".to_owned(), 1),
                    ("ticket".to_owned(), 1),
                ],
                vec!["person".to_owned()],
            ),
        )?;
        same("the erased entry", entries, vec!["erased 7 3".to_owned()])
    }
    let ctx = TestContext::new("personal_api_for").await;
    let produced = scoped(&ctx).await;
    ctx.delete().await;
    under_each_context(produced)
}

// [spec:pgorm:req:personal.verify/test]    `verify` lists nothing for a database migrated to the inventory's layer, and lists the layer missing or at another digest, a table the inventory lacks referencing a home table, a personal column missing or of another type, a foreign key into a table erasure deletes from undeclared or declared with another action, and pgcrypto missing where the layer pseudonymises
#[pgorm_macros::test]
async fn verify_lists_what_the_inventory_cannot_see() -> Result<(), String> {
    struct Verified {
        none: Vec<Gap>,
        migrated: Vec<Gap>,
        drifted: Vec<Gap>,
        digest: String,
    }
    async fn verified(ctx: &TestContext) -> Result<Verified, String> {
        let produced: Result<Verified, Error> = async {
            let inventory = school_inventory(school(), FunctionSecurity::Invoker);
            let db = ctx.db.get().await?;
            let schema = Schema::new();
            for shape in &school() {
                db.batch_execute(&schema.create_table_from_shape(shape)?.to_string())
                    .await?;
            }
            let none = inventory.verify(&db).await?;
            db.batch_execute(inventory.migration_file("m1").text()).await?;
            let migrated = inventory.verify(&db.read_only()).await?;
            db.batch_execute(
                "UPDATE pgorm_personal.layer SET digest = 'elsewhere';
                 CREATE TABLE badge (id int PRIMARY KEY, holder bigint CONSTRAINT badge_holder REFERENCES educator (id));
                 ALTER TABLE cv_answer DROP COLUMN reviewer_note;
                 ALTER TABLE educator ALTER COLUMN name TYPE varchar(10);
                 ALTER TABLE remark ADD CONSTRAINT remark_student FOREIGN KEY (student_id) REFERENCES student (id);
                 DO $$ DECLARE c text; BEGIN
                   SELECT conname INTO c FROM pg_constraint WHERE conrelid = 'enrolment'::regclass AND contype = 'f';
                   EXECUTE format('ALTER TABLE enrolment DROP CONSTRAINT %I', c);
                 END $$;
                 ALTER TABLE enrolment ADD CONSTRAINT enrolment_student FOREIGN KEY (student_id) REFERENCES student (id) ON DELETE CASCADE;
                 DROP EXTENSION pgcrypto;",
            )
            .await?;
            Ok(Verified {
                none,
                migrated,
                drifted: inventory.verify(&db).await?,
                digest: inventory.digest(),
            })
        }
        .await;
        produced.map_err(|error| error.to_string())
    }
    fn each_gap(verified: Result<Verified, String>) -> Result<(), String> {
        let Verified {
            none,
            migrated,
            drifted,
            digest,
        } = verified?;
        same(
            "a database with no layer",
            none.first().map(ToString::to_string),
            Some(format!(
                "the database holds no personal-data layer in `pgorm_personal`, and the \
                 declarations write the digest {digest}: migrate it to the file freezing them"
            )),
        )?;
        same("a migrated database", migrated, Vec::new())?;
        same(
            "a drifted database",
            drifted.iter().map(ToString::to_string).collect::<Vec<_>>(),
            vec![
                format!(
                    "the database's personal-data layer is at the digest elsewhere, and the \
                     declarations write {digest}: migrate it to the file freezing them"
                ),
                "`badge` references `educator`, the subject `educator`'s home table, through \
                 `badge_holder`, and the inventory lacks it: add it to the inventory and say what \
                 in it is personal"
                    .to_owned(),
                "`enrolment`'s foreign key `enrolment_student` into `student` is ON DELETE \
                 CASCADE, and the inventory's relation declares it ON DELETE RESTRICT"
                    .to_owned(),
                "`remark`'s foreign key `remark_student` references `student`, which erasure, the \
                 sweep or a disposal deletes from, ON DELETE NO ACTION, and no relation of the \
                 inventory declares it"
                    .to_owned(),
                "the database holds `educator`.`name` as character varying(10), and the inventory \
                 declares it text"
                    .to_owned(),
                "the database's `cv_answer` has no column `reviewer_note`, which the inventory \
                 declares of the category `contact`"
                    .to_owned(),
                "the layer pseudonymises by pgcrypto in `public`, and the database holds no \
                 pgcrypto"
                    .to_owned(),
            ],
        )
    }
    let ctx = TestContext::new("personal_api_verify").await;
    let produced = verified(&ctx).await;
    ctx.delete().await;
    each_gap(produced)
}

// [spec:pgorm:def:personal.regime-reports/test]    the ledger computes a report from a subject's export, the fields they may take elsewhere, and one from an erasure report, the categories erased, those kept on their hold's ground and the recipients to tell, each from the facts the export's and the report's declarations carry
#[pgorm_macros::test]
async fn ledger_reports_on_an_export_and_erasure() -> Result<(), String> {
    struct Reports {
        portable: Portable,
        notice: ErasureNotice,
    }
    async fn reports(ctx: &TestContext) -> Result<Reports, String> {
        let produced: Result<Reports, Error> = async {
            let inventory = Inventory::<(Ledger,)>::new()
                .entity::<educator::Entity>()
                .entity::<invoice::Entity>()
                .functions(FunctionSecurity::Invoker)
                .evidence(Period::Years(3), privacy::ConsentRecords)
                .build()?;
            let db = ctx.db.get().await?;
            let schema = Schema::new();
            db.batch_execute(
                &schema
                    .create_table_from_entity(educator::Entity)?
                    .to_string(),
            )
            .await?;
            db.batch_execute(
                &schema
                    .create_table_from_entity(invoice::Entity)?
                    .to_string(),
            )
            .await?;
            db.batch_execute(inventory.migration_file("m1").text())
                .await?;
            db.batch_execute(
                "INSERT INTO educator VALUES (7, 'PhD', 'asthma');
                 INSERT INTO invoice VALUES (1, 7, 100, 'INV-1', now());",
            )
            .await?;
            let ada = privacy::EducatorId(7);
            let export = inventory.export(&db, &ada).await?;
            let erasure = inventory.erase(&db, &ada).await?;
            Ok(Reports {
                portable: <Portable as ReportOfExport>::of_export(&export, &()),
                notice: <ErasureNotice as ReportOfErasure>::of_erasure(&erasure, &()),
            })
        }
        .await;
        produced.map_err(|error| error.to_string())
    }
    fn from_their_facts(reports: Result<Reports, String>) -> Result<(), String> {
        let Reports { portable, notice } = reports?;
        same(
            "the portable data",
            portable.to_string(),
            "# Portable data of educator 7\n\n- CV answer: cv: \"PhD\"\n- Health note: note: \
             \"asthma\"\n- Invoice: amount: 100\n- Invoice: reference: \"INV-1\"\n"
                .to_owned(),
        )?;
        same(
            "the erasure notice",
            notice.to_string(),
            "# Erasure notice\n\n- Erased: CV answer, Health note\n- Kept: Invoice, on the ground \
             Law\n- Tell: hosting (vetted)\n- Tell: Mail service\n"
                .to_owned(),
        )
    }
    let ctx = TestContext::new("personal_api_ledger").await;
    let produced = reports(&ctx).await;
    ctx.delete().await;
    from_their_facts(produced)
}
