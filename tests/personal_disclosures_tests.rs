#![cfg(feature = "with-json")]
//! Disclosures and recipients: `Disclosure::new` and `Disclosure::of`
//! refusing undeclared recipients and categories before anything is sent,
//! the generated `disclose_<subject>` and `recipients_<subject>` layer
//! functions, `Inventory::disclose` and `Inventory::recipients` plain and
//! under a context (`_for`), digest checks, transactions, and erasure
//! reports naming every recipient reached.

use pgorm::{
    ColumnTypeExt, Connection, ConnectionMut, DatabaseConnection, Error, Every, Schema,
    TableColumn, TableShape, Transact,
    personal::{
        ActivityDef, CategoryDef, DataCategory, Disclosure, DisclosureRecord, Erase,
        FunctionSecurity, Gate, HoldDef, Inventory, LayerSource, Link, Period, PersonalError,
        PseudonymKey, RecipientDef, RecipientKind, Recipients, Retain, SubjectDef, SubjectValue,
    },
    pgorm_query::ColumnType,
    tests_cfg::scoped::{CompanyAdmin, CompanyId, Member, UserId},
};
use serde_json::{Value, json};

use crate::common::TestContext;
use crate::personal_declare_tests::{same, table};
use crate::personal_layer_live_tests::{KEY, migrated};
use crate::personal_layer_tests::{platform_inventory, school, school_inventory};

/// A small derived domain with three activities and three recipients so
/// tests can tell which categories' recipients each subject reached, plus
/// declarations outside the inventory to exercise `Undeclared` refusals.
mod domain {
    pub mod privacy {
        use pgorm::ValueType;
        use pgorm::personal::*;

        #[derive(Clone, Copy, Debug, PartialEq, Eq, ValueType, Subject)]
        #[pgorm(subject(name = "customer", label = "Customers"))]
        pub struct CustomerId(pub i64);

        #[derive(Recipient)]
        #[pgorm(label = "Primary hosting", kind = Processor, countries = ["NO"])]
        pub struct Hosting;

        #[derive(Recipient)]
        #[pgorm(label = "Newsletter service", kind = Processor, countries = ["IE"])]
        pub struct Mailer;

        #[derive(Recipient)]
        #[pgorm(label = "Support desk", kind = ThirdParty, countries = ["US", "GB"])]
        pub struct SupportDesk;

        #[derive(Recipient)]
        #[pgorm(label = "Unlisted partner", kind = ThirdParty, countries = ["DE"])]
        pub struct Stranger;

        #[derive(Activity)]
        #[pgorm(
            purposes = ["fulfilling orders"],
            recipients = (Hosting,),
            gate = none,
            automated_decisions = [],
        )]
        pub struct Orders;

        #[derive(Activity)]
        #[pgorm(
            purposes = ["sending newsletters"],
            recipients = (Hosting, Mailer),
            gate = opt_in,
            automated_decisions = [],
        )]
        pub struct Newsletter;

        #[derive(Activity)]
        #[pgorm(
            purposes = ["answering support tickets"],
            recipients = (Hosting, SupportDesk),
            gate = none,
            automated_decisions = [],
        )]
        pub struct Support;

        #[derive(Activity)]
        #[pgorm(
            purposes = ["unlisted activity"],
            recipients = (Stranger,),
            gate = none,
            automated_decisions = [],
        )]
        pub struct UnlistedActivity;

        #[derive(Hold)]
        #[pgorm(label = "Consent records")]
        pub struct ConsentRecords;

        #[derive(PersonalData)]
        #[pgorm(activity = Orders, retain = until_erasure, erase = null)]
        pub struct Contact;

        #[derive(PersonalData)]
        #[pgorm(activity = (Orders, Newsletter), retain = until_erasure, erase = pseudonymise)]
        pub struct Email;

        #[derive(PersonalData)]
        #[pgorm(activity = Support, retain = until_erasure, erase = delete_row)]
        pub struct TicketNote;

        #[derive(PersonalData)]
        #[pgorm(activity = UnlistedActivity, retain = until_erasure, erase = null)]
        pub struct UnlistedCategory;

        #[derive(ClassifiedData)]
        #[pgorm(retain = until_deleted, erase = null)]
        pub struct ApiToken;
    }

    pub mod customer {
        use super::privacy::{Contact, CustomerId, Email};
        use pgorm::entity::prelude::*;

        #[derive(Clone, Debug, PartialEq, Eq, Entity)]
        #[pgorm(table_name = "customer")]
        pub struct Model {
            #[pgorm(primary_key, auto_increment = false)]
            pub id: CustomerId,
            #[pgorm(personal = Contact)]
            pub name: Option<String>,
            #[pgorm(personal = Email)]
            pub email: Option<String>,
        }

        #[derive(Copy, Clone, Debug, Relation)]
        pub enum Relation {}
    }

    pub mod ticket {
        use super::privacy::{CustomerId, TicketNote};
        use pgorm::entity::prelude::*;

        #[derive(Clone, Debug, PartialEq, Eq, Entity)]
        #[pgorm(table_name = "ticket")]
        pub struct Model {
            #[pgorm(primary_key)]
            pub id: i32,
            pub customer_id: CustomerId,
            #[pgorm(personal = TicketNote)]
            pub note: Option<String>,
        }

        #[derive(Copy, Clone, Debug, Relation)]
        pub enum Relation {}
    }

    pub mod token {
        use super::privacy::{ApiToken, CustomerId};
        use pgorm::entity::prelude::*;

        #[derive(Clone, Debug, PartialEq, Eq, Entity)]
        #[pgorm(table_name = "token", no_personal_data)]
        pub struct Model {
            #[pgorm(primary_key)]
            pub id: i32,
            pub customer_id: CustomerId,
            #[pgorm(classified = ApiToken)]
            pub secret: Option<String>,
        }

        #[derive(Copy, Clone, Debug, Relation)]
        pub enum Relation {}
    }

    pub fn shapes() -> Vec<pgorm::TableShape> {
        vec![
            pgorm::TableShape::of::<customer::Entity>(),
            pgorm::TableShape::of::<ticket::Entity>(),
            pgorm::TableShape::of::<token::Entity>(),
        ]
    }

    pub fn inventory(security: pgorm::personal::FunctionSecurity) -> pgorm::personal::Inventory {
        pgorm::personal::Inventory::new()
            .entity::<customer::Entity>()
            .entity::<ticket::Entity>()
            .entity::<token::Entity>()
            .functions(security)
            .evidence(pgorm::personal::Period::Years(3), privacy::ConsentRecords)
            .build()
            .expect("the disclosures domain inventory builds")
    }
}

#[derive(Clone, Copy, Debug, pgorm::ScopeContext)]
struct Controller {
    companies: Every<CompanyId>,
    users: Every<UserId>,
}

/// A scoped domain where each table's category serves an activity with a
/// distinct recipient, so `recipients_for` proves both table reach and
/// record scoping.
fn scoped_shapes() -> Vec<TableShape> {
    let educator = SubjectDef::new("educator", ColumnType::BigInteger).with_label("Educators");
    let activity = |name: &str, recipient: &str, country: &str| {
        ActivityDef::new(name, [name], Gate::None, Vec::<String>::new()).with_recipient(
            RecipientDef::new(recipient, RecipientKind::Processor, [country]),
        )
    };
    let category = |name: &str, act: ActivityDef| {
        CategoryDef::personal(name, [act], Retain::UntilErasure, Erase::Null)
    };
    let keyed = |name: &str, columns: Vec<TableColumn>| {
        TableShape::new(table(name), columns)
            .and_then(|shape| shape.with_primary_key(&["id"]))
            .expect("a shape")
    };
    let id = || TableColumn::new("id", ColumnType::Integer.def());
    let scope = |name: &str| TableColumn::new(name, ColumnType::BigInteger.def());
    let subject_col =
        |name: &str| TableColumn::new(name, ColumnType::BigInteger.def().subject(educator.clone()));
    let field = |name: &str, cat: CategoryDef| {
        TableColumn::new(
            name,
            ColumnType::Text.def().nullable().personal(cat, Link::Row),
        )
    };
    vec![
        keyed(
            "person",
            vec![
                subject_col("id"),
                field(
                    "name",
                    category("core_contact", activity("core", "core_host", "NO")),
                ),
            ],
        ),
        keyed(
            "note",
            vec![
                id(),
                scope("company_id"),
                subject_col("educator_id"),
                field(
                    "body",
                    category("note_body", activity("notes", "note_host", "DE")),
                ),
            ],
        )
        .with_scope::<CompanyId>("company_id")
        .expect("a scope"),
        keyed(
            "ticket",
            vec![
                id(),
                scope("company_id"),
                scope("user_id"),
                subject_col("educator_id"),
                field(
                    "text",
                    category("ticket_text", activity("tickets", "ticket_host", "IE")),
                ),
            ],
        )
        .with_scope::<CompanyId>("company_id")
        .and_then(|s| s.with_scope::<UserId>("user_id"))
        .expect("scopes"),
    ]
}

fn scoped_inventory() -> Inventory<(), Member> {
    let mut builder = Inventory::<(), Member>::new();
    for shape in scoped_shapes() {
        builder = builder.shape(shape);
    }
    builder
        .functions(FunctionSecurity::Invoker)
        .evidence(Period::Years(3), HoldDef::new("consent_records"))
        .build()
        .expect("the scoped disclosures inventory builds")
}

async fn count_disclosures(db: &DatabaseConnection, table: &str) -> Result<i64, Error> {
    Ok(db
        .query_one(&format!("SELECT count(*) FROM {table}"), &[])
        .await?
        .get(0))
}

fn sqlstate<T: std::fmt::Debug>(result: Result<T, Error>) -> String {
    match result {
        Err(Error::Postgres(error)) => error
            .code()
            .map_or_else(|| error.to_string(), |code| code.code().to_owned()),
        other => format!("{other:?}"),
    }
}

// [spec:pgorm:req:personal.disclose/test]    `Disclosure::new::<A, R>(categories)` accepts typed categories, tuples, `CategoryDef`s and names, deduplicating categories and attaching source and authority, and refuses with `PersonalError::Undeclared` when `R` is not one of `A`'s declared recipients, when a category is not personal or not served by `A`, or when no category is named
#[test]
fn disclosure_validates_declared_recipients_and_categories() -> Result<(), String> {
    use domain::privacy::{
        ApiToken, Contact, Email, Hosting, Mailer, Newsletter, Orders, Stranger,
    };

    struct Built {
        single: Disclosure,
        tuple: Disclosure,
        deduped: Disclosure,
        defs: Disclosure,
        names: Disclosure,
        refusals: Vec<(bool, String)>,
    }
    fn build() -> Result<Built, PersonalError> {
        let single = Disclosure::new::<Orders, Hosting>(Contact)?
            .with_source("support desk")
            .with_authority("ticket #42");
        let tuple = Disclosure::new::<Orders, Hosting>((Contact, Email))?;
        let deduped = Disclosure::new::<Orders, Hosting>((Contact, Email, Contact))?;
        let defs = Disclosure::new::<Orders, Hosting>([Contact::def(), Email::def()])?;
        let names = Disclosure::new::<Orders, Hosting>(["contact", "email"])?;
        let refused = |result: Result<Disclosure, PersonalError>| match result {
            Err(PersonalError::Undeclared(msg)) => (true, msg),
            other => (false, format!("{other:?}")),
        };
        let refusals = vec![
            refused(Disclosure::new::<Orders, Mailer>(Contact)),
            refused(Disclosure::new::<Orders, Stranger>(Contact)),
            refused(Disclosure::new::<Newsletter, Mailer>(Contact)),
            refused(Disclosure::new::<Newsletter, Mailer>((Email, Contact))),
            refused(Disclosure::new::<Orders, Hosting>(ApiToken::def())),
            refused(Disclosure::new::<Orders, Hosting>(Vec::<&str>::new())),
            refused(Disclosure::new::<Orders, Hosting>([""])),
            refused(Disclosure::of("", "hosting", ["contact"])),
            refused(Disclosure::of("orders", "", ["contact"])),
            refused(Disclosure::of("orders", "hosting", Vec::<String>::new())),
        ];
        Ok(Built {
            single,
            tuple,
            deduped,
            defs,
            names,
            refusals,
        })
    }
    fn checks(built: Result<Built, PersonalError>) -> Result<(), String> {
        let Built {
            single,
            tuple,
            deduped,
            defs,
            names,
            refusals,
        } = built.map_err(|e| e.to_string())?;
        same(
            "a single disclosure",
            (
                single.activity(),
                single.recipient(),
                single.categories(),
                single.source(),
                single.authority(),
            ),
            (
                "orders",
                "hosting",
                &["contact".to_owned()][..],
                Some("support desk"),
                Some("ticket #42"),
            ),
        )?;
        same(
            "tuple, deduped, defs and names agree",
            (
                tuple.categories(),
                deduped.categories(),
                defs.categories(),
                names.categories(),
            ),
            (
                &["contact".to_owned(), "email".to_owned()][..],
                &["contact".to_owned(), "email".to_owned()][..],
                &["contact".to_owned(), "email".to_owned()][..],
                &["contact".to_owned(), "email".to_owned()][..],
            ),
        )?;
        same(
            "every refusal is Undeclared",
            refusals.iter().map(|(ok, _)| *ok).collect::<Vec<_>>(),
            vec![true; 10],
        )?;
        same(
            "recipient refusal names both",
            (
                refusals[0].1.contains("mailer"),
                refusals[0].1.contains("orders"),
            ),
            (true, true),
        )?;
        same(
            "category refusal names both",
            (
                refusals[2].1.contains("contact"),
                refusals[2].1.contains("newsletter"),
            ),
            (true, true),
        )
    }
    checks(build())
}

// [spec:pgorm:req:personal.disclose/test]    the layer generates `<layer>.disclose_<subject>(id, recipient, activity, categories, source, authority, <scopes>)` (`VOLATILE`), revoked from `PUBLIC` and kept by the drop block, parsing under PostgreSQL 19
// [spec:pgorm:req:personal.recipients/test]    the layer generates `<layer>.recipients_<subject>(id, <scopes>)` (`STABLE`), revoked from `PUBLIC` and kept by the drop block, parsing under PostgreSQL 19
#[test]
fn disclose_and_recipients_layer_functions_match_spec() -> Result<(), String> {
    struct LayerSql {
        unscoped_disclose: bool,
        unscoped_recipients: bool,
        scoped_disclose: bool,
        scoped_recipients: bool,
        parses: Vec<Result<(), String>>,
    }
    fn generate() -> LayerSql {
        let unscoped = school_inventory(school(), FunctionSecurity::Invoker)
            .migration_file("m1")
            .text()
            .to_owned();
        let scoped = platform_inventory().migration_file("m2").text().to_owned();
        LayerSql {
            unscoped_disclose: unscoped.contains(
                "CREATE OR REPLACE FUNCTION \"pgorm_personal\".\"disclose_educator\"(\"id\" \
                 bigint, \"recipient\" text, \"activity\" text, \"categories\" text[], \"source\" \
                 text, \"authority\" text)\nRETURNS jsonb\nLANGUAGE plpgsql\nVOLATILE\n",
            ),
            unscoped_recipients: unscoped.contains(
                "CREATE OR REPLACE FUNCTION \"pgorm_personal\".\"recipients_educator\"(\"id\" \
                 bigint)\nRETURNS jsonb\nLANGUAGE plpgsql\nSTABLE\n",
            ),
            scoped_disclose: scoped.contains(
                "CREATE OR REPLACE FUNCTION \"pgorm_personal\".\"disclose_educator\"(\"id\" \
                 bigint, \"recipient\" text, \"activity\" text, \"categories\" text[], \"source\" \
                 text, \"authority\" text, \"company_id\" bigint, \"user_id\" bigint, \"every\" \
                 text[] DEFAULT '{}')\nRETURNS jsonb\nLANGUAGE plpgsql\nVOLATILE\n",
            ),
            scoped_recipients: scoped.contains(
                "CREATE OR REPLACE FUNCTION \"pgorm_personal\".\"recipients_educator\"(\"id\" \
                 bigint, \"company_id\" bigint, \"user_id\" bigint, \"every\" text[] DEFAULT \
                 '{}')\nRETURNS jsonb\nLANGUAGE plpgsql\nSTABLE\n",
            ),
            parses: [unscoped.as_str(), scoped.as_str()]
                .iter()
                .map(|sql| pgorm::sql_check::check_sql(sql).map_err(|e| e.to_string()))
                .collect(),
        }
    }
    fn verified(
        LayerSql {
            unscoped_disclose,
            unscoped_recipients,
            scoped_disclose,
            scoped_recipients,
            parses,
        }: LayerSql,
    ) -> Result<(), String> {
        same(
            "signatures and volatilities",
            (
                unscoped_disclose,
                unscoped_recipients,
                scoped_disclose,
                scoped_recipients,
            ),
            (true, true, true, true),
        )?;
        same("PostgreSQL 19 grammar", parses, vec![Ok(()), Ok(())])
    }
    verified(generate())
}

// [spec:pgorm:req:personal.disclose/test]    `Inventory::disclose` records the subject, categories, recipient, activity, time, source and authority into `<layer>.disclosed_<subject>` and returns the `DisclosureRecord` with no personal values stored; refuses undeclared activities, recipients and categories with `PersonalError::Undeclared` before anything is sent (even with no layer installed), refuses drift and unknown subjects, rolls back with a transaction, and the layer function enforces the same checks when called directly from SQL
#[pgorm_macros::test]
async fn disclose_records_entries_and_refuses_undeclared() -> Result<(), String> {
    use domain::privacy::{
        Contact, CustomerId, Email, Hosting, Mailer, Newsletter, Orders, Stranger,
        UnlistedActivity, UnlistedCategory,
    };

    struct Recorded {
        pre_migration_undeclared: Vec<bool>,
        first: DisclosureRecord,
        second: DisclosureRecord,
        rolled_back: bool,
        post_undeclared: Vec<bool>,
        unknown_subject: Option<PersonalError>,
        drift: Option<PersonalError>,
        row_count_after_refusals: i64,
        direct_sql_states: Vec<String>,
        exported_disclosures: Vec<DisclosureRecord>,
        stored_contains_value: bool,
    }
    async fn run(ctx: &TestContext) -> Result<Recorded, String> {
        let produced: Result<Recorded, Error> = async {
            let inventory = domain::inventory(FunctionSecurity::Invoker);
            let db = ctx.db.get().await?;
            let schema = Schema::new();
            for shape in &domain::shapes() {
                db.batch_execute(&schema.create_table_from_shape(shape)?.to_string())
                    .await?;
            }
            let kim = CustomerId(1);
            // Before any layer is installed, undeclared disclosures MUST be
            // refused with Undeclared (not Drift), proving nothing was sent.
            let is_undeclared = |r: Result<DisclosureRecord, Error>| {
                matches!(r, Err(Error::Personal(PersonalError::Undeclared(_))))
            };
            let unlisted_act =
                Disclosure::new::<UnlistedActivity, Stranger>(UnlistedCategory)?;
            let bad_cat_name = Disclosure::new::<Orders, Hosting>(["no_such_category"])?;
            let classified_name = Disclosure::new::<Orders, Hosting>(["api_token"])?;
            let wrong_activity_name = Disclosure::new::<Newsletter, Mailer>(["contact"])?;
            let pre_migration_undeclared = vec![
                is_undeclared(inventory.disclose(&db, &kim, &unlisted_act).await),
                is_undeclared(inventory.disclose(&db, &kim, &bad_cat_name).await),
                is_undeclared(inventory.disclose(&db, &kim, &classified_name).await),
                is_undeclared(inventory.disclose(&db, &kim, &wrong_activity_name).await),
            ];

            db.batch_execute(inventory.migration_file("m1").text())
                .await?;
            db.batch_execute(
                "INSERT INTO customer VALUES (1, 'Kim', 'kim@example.com'); \
                 INSERT INTO ticket VALUES (1, 1, 'need help');",
            )
            .await?;

            let d1 = Disclosure::new::<Orders, Hosting>((Contact, Email))?
                .with_source("support desk")
                .with_authority("ticket #42");
            let first = inventory.disclose(&db, &kim, &d1).await?;

            let d2 = Disclosure::new::<Newsletter, Mailer>(Email)?;
            let second = inventory.disclose(&db, &kim, &d2).await?;

            let mut conn = ctx.db.get().await?;
            let rolled = conn
                .transaction(async |tx| {
                    inventory.disclose(&*tx, &kim, &d2).await?;
                    Err::<(), Error>(Error::Custom("aborted".to_owned()))
                })
                .await;
            drop(conn);
            let rolled_back =
                rolled.is_err() && count_disclosures(&db, "pgorm_personal.disclosed_customer").await? == 2;

            let bad_recipient = Disclosure::of("orders", "mailer", ["contact"])?;
            let post_undeclared = vec![
                is_undeclared(inventory.disclose(&db, &kim, &bad_recipient).await),
                is_undeclared(inventory.disclose(&db, &kim, &bad_cat_name).await),
                is_undeclared(inventory.disclose(&db, &kim, &wrong_activity_name).await),
            ];

            let unknown_subject = match inventory
                .disclose(&db, &SubjectValue::new("visitor", 1_i64), &d1)
                .await
            {
                Err(Error::Personal(e)) => Some(e),
                _ => None,
            };

            let other = domain::inventory(FunctionSecurity::Definer);
            let drift = match other.disclose(&db, &kim, &d1).await {
                Err(Error::Personal(e)) => Some(e),
                _ => None,
            };

            let none_text: Option<String> = None;
            let empty_cats: Vec<String> = Vec::new();
            let contact_cats = vec!["contact".to_owned()];
            let direct_sql_states = vec![
                sqlstate(
                    db.query_one(
                        "SELECT pgorm_personal.disclose_customer($1, $2, $3, $4, $5, $6)",
                        &[&1_i64, &none_text, &"orders", &contact_cats, &none_text, &none_text],
                    )
                    .await,
                ),
                sqlstate(
                    db.query_one(
                        "SELECT pgorm_personal.disclose_customer($1, $2, $3, $4, $5, $6)",
                        &[&1_i64, &"hosting", &"orders", &empty_cats, &none_text, &none_text],
                    )
                    .await,
                ),
                sqlstate(
                    db.query_one(
                        "SELECT pgorm_personal.disclose_customer($1, $2, $3, $4, $5, $6)",
                        &[&1_i64, &"mailer", &"orders", &contact_cats, &none_text, &none_text],
                    )
                    .await,
                ),
                sqlstate(
                    db.query_one(
                        "SELECT pgorm_personal.disclose_customer($1, $2, $3, $4, $5, $6)",
                        &[&1_i64, &"mailer", &"newsletter", &contact_cats, &none_text, &none_text],
                    )
                    .await,
                ),
                sqlstate(
                    db.query_one(
                        "SELECT pgorm_personal.disclose_customer($1, $2, $3, $4, $5, $6)",
                        &[
                            &1_i64,
                            &"hosting",
                            &"orders",
                            &vec!["api_token".to_owned()],
                            &none_text,
                            &none_text,
                        ],
                    )
                    .await,
                ),
            ];

            let row_count_after_refusals =
                count_disclosures(&db, "pgorm_personal.disclosed_customer").await?;
            let exported_disclosures = inventory.export(&db, &kim).await?.disclosures;
            let stored_text: String = db
                .query_one(
                    "SELECT jsonb_agg(to_jsonb(d))::text FROM pgorm_personal.disclosed_customer AS d",
                    &[],
                )
                .await?
                .get(0);
            let stored_contains_value =
                stored_text.contains("kim@example.com") || stored_text.contains("Kim");

            Ok(Recorded {
                pre_migration_undeclared,
                first,
                second,
                rolled_back,
                post_undeclared,
                unknown_subject,
                drift,
                row_count_after_refusals,
                direct_sql_states,
                exported_disclosures,
                stored_contains_value,
            })
        }
        .await;
        produced.map_err(|error| error.to_string())
    }
    fn verify(recorded: Result<Recorded, String>) -> Result<(), String> {
        let Recorded {
            pre_migration_undeclared,
            first,
            second,
            rolled_back,
            post_undeclared,
            unknown_subject,
            drift,
            row_count_after_refusals,
            direct_sql_states,
            exported_disclosures,
            stored_contains_value,
        } = recorded?;
        same(
            "undeclared refused before anything is sent",
            pre_migration_undeclared,
            vec![true; 4],
        )?;
        same(
            "first disclosure record",
            (
                first.seq,
                first.recipient.as_str(),
                first.activity.as_str(),
                first.categories.clone(),
                first.source.as_deref(),
                first.authority.as_deref(),
                first.scopes.is_empty(),
            ),
            (
                1,
                "hosting",
                "orders",
                vec!["contact".to_owned(), "email".to_owned()],
                Some("support desk"),
                Some("ticket #42"),
                true,
            ),
        )?;
        same(
            "second disclosure record",
            (
                second.seq,
                second.recipient.as_str(),
                second.activity.as_str(),
                second.categories.clone(),
                second.source.as_deref(),
                second.authority.as_deref(),
            ),
            (
                2,
                "mailer",
                "newsletter",
                vec!["email".to_owned()],
                None,
                None,
            ),
        )?;
        same("second timestamp >= first", second.at >= first.at, true)?;
        same("rolled back transaction", rolled_back, true)?;
        same("post-migration undeclared", post_undeclared, vec![true; 3])?;
        same(
            "unknown subject",
            unknown_subject,
            Some(PersonalError::UnknownSubject {
                subject: "visitor".to_owned(),
            }),
        )?;
        same(
            "drifted layer refused",
            matches!(
                drift,
                Some(PersonalError::Drift {
                    from: LayerSource::Database,
                    frozen: Some(_),
                    ..
                })
            ),
            true,
        )?;
        same(
            "row count untouched by refusals",
            row_count_after_refusals,
            2,
        )?;
        same(
            "direct SQL checks",
            direct_sql_states,
            ["22004", "22004", "22023", "22023", "22023"]
                .map(str::to_owned)
                .to_vec(),
        )?;
        same(
            "export holds the recorded disclosures",
            exported_disclosures,
            vec![first, second],
        )?;
        same(
            "no personal value stored in disclosed table",
            stored_contains_value,
            false,
        )
    }
    let ctx = TestContext::new("personal_disclosures_record").await;
    let produced = run(&ctx).await;
    ctx.delete().await;
    verify(produced)
}

// [spec:pgorm:req:personal.recipients/test]    `Inventory::recipients` runs on a read-only connection and returns every declared recipient of each activity serving a category the subject holds a field of (with its kind and countries) and every recipient recorded by a disclosure of the subject (grouped in order first disclosed, with its times and deduplicated categories); a subject holding fewer categories sees only their recipients, a subject with no rows sees no declared recipients while keeping recorded disclosures, `ErasureReport::recipients` names the recipients reached by erasure, and drift and unknown subjects are refused
#[pgorm_macros::test]
async fn recipients_names_every_declared_and_disclosed_recipient() -> Result<(), String> {
    use domain::privacy::{
        Contact, CustomerId, Email, Hosting, Mailer, Newsletter, Orders, Support, SupportDesk,
        TicketNote,
    };

    struct Checked {
        kim: Recipients,
        lee: Recipients,
        nobody_before: Recipients,
        nobody_after: Recipients,
        erased_recipients: Recipients,
        erased_disclosures_count: u64,
        kim_after_erasure: Recipients,
        drift: Option<PersonalError>,
        unknown: Option<PersonalError>,
        volatilities: (String, String),
    }
    async fn run(ctx: &TestContext) -> Result<Checked, String> {
        let produced: Result<Checked, Error> = async {
            let inventory = domain::inventory(FunctionSecurity::Invoker);
            let db = migrated(ctx, &domain::shapes(), &inventory.migration_file("m1")).await?;
            db.batch_execute(
                "INSERT INTO customer VALUES (1, 'Kim', 'kim@example.com'), (2, 'Lee', 'lee@example.com'); \
                 INSERT INTO ticket VALUES (1, 1, 'delivery question');",
            )
            .await?;

            let kim_id = CustomerId(1);
            let lee_id = CustomerId(2);
            let nobody_id = CustomerId(99);

            let mail = Disclosure::new::<Newsletter, Mailer>(Email)?.with_source("campaign");
            let desk = Disclosure::new::<Support, SupportDesk>(TicketNote)?
                .with_source("helpdesk")
                .with_authority("ticket #7");
            let host = Disclosure::new::<Orders, Hosting>((Contact, Email))?;
            inventory.disclose(&db, &kim_id, &mail).await?;
            inventory.disclose(&db, &kim_id, &desk).await?;
            inventory.disclose(&db, &kim_id, &mail).await?;
            inventory.disclose(&db, &kim_id, &host).await?;

            let ro = db.read_only();
            let kim = inventory.recipients(&ro, &kim_id).await?;
            let lee = inventory.recipients(&ro, &lee_id).await?;
            let nobody_before = inventory.recipients(&ro, &nobody_id).await?;

            inventory.disclose(&db, &nobody_id, &host).await?;
            let nobody_after = inventory.recipients(&ro, &nobody_id).await?;

            let key = PseudonymKey::new(KEY)?;
            let erased = inventory.key(&key).erase(&db, &kim_id).await?;
            let kim_after_erasure = inventory.recipients(&ro, &kim_id).await?;

            let other = domain::inventory(FunctionSecurity::Definer);
            let drift = match other.recipients(&ro, &kim_id).await {
                Err(Error::Personal(e)) => Some(e),
                _ => None,
            };
            let unknown = match inventory
                .recipients(&ro, &SubjectValue::new("visitor", 1_i64))
                .await
            {
                Err(Error::Personal(e)) => Some(e),
                _ => None,
            };
            let volatilities: (String, String) = (
                db.query_one(
                    "SELECT provolatile::text FROM pg_proc WHERE oid = \
                     'pgorm_personal.disclose_customer(bigint,text,text,text[],text,text)'::regprocedure",
                    &[],
                )
                .await?
                .get(0),
                db.query_one(
                    "SELECT provolatile::text FROM pg_proc WHERE oid = \
                     'pgorm_personal.recipients_customer(bigint)'::regprocedure",
                    &[],
                )
                .await?
                .get(0),
            );
            Ok(Checked {
                kim,
                lee,
                nobody_before,
                nobody_after,
                erased_recipients: erased.recipients,
                erased_disclosures_count: erased.records.disclosures,
                kim_after_erasure,
                drift,
                unknown,
                volatilities,
            })
        }
        .await;
        produced.map_err(|error| error.to_string())
    }
    fn declared_summary(recipients: &Recipients) -> Vec<Value> {
        recipients
            .declared
            .iter()
            .map(|r| json!([r.name(), r.kind().as_str(), r.countries()]))
            .collect()
    }
    fn disclosed_summary(recipients: &Recipients) -> Vec<Value> {
        recipients
            .disclosed
            .iter()
            .map(|d| json!([d.recipient, d.times.len(), d.categories]))
            .collect()
    }
    fn verify(checked: Result<Checked, String>) -> Result<(), String> {
        let Checked {
            kim,
            lee,
            nobody_before,
            nobody_after,
            erased_recipients,
            erased_disclosures_count,
            kim_after_erasure,
            drift,
            unknown,
            volatilities,
        } = checked?;
        same(
            "Kim's declared recipients include kind and countries",
            declared_summary(&kim),
            vec![
                json!(["hosting", "processor", ["NO"]]),
                json!(["mailer", "processor", ["IE"]]),
                json!(["support_desk", "third_party", ["US", "GB"]]),
            ],
        )?;
        same(
            "Kim's disclosed recipients grouped in order first disclosed",
            disclosed_summary(&kim),
            vec![
                json!(["mailer", 2, ["email"]]),
                json!(["support_desk", 1, ["ticket_note"]]),
                json!(["hosting", 1, ["contact", "email"]]),
            ],
        )?;
        same(
            "Mailer timestamps are in order",
            kim.disclosed[0].times[1] >= kim.disclosed[0].times[0],
            true,
        )?;
        same(
            "Lee has no ticket row so SupportDesk is absent",
            declared_summary(&lee),
            vec![
                json!(["hosting", "processor", ["NO"]]),
                json!(["mailer", "processor", ["IE"]]),
            ],
        )?;
        same("Lee has no disclosures", lee.disclosed.len(), 0)?;
        same(
            "subject with no rows has no declared or disclosed recipients",
            (nobody_before.declared.len(), nobody_before.disclosed.len()),
            (0, 0),
        )?;
        same(
            "subject with no rows still reports recorded disclosures",
            (
                nobody_after.declared.len(),
                disclosed_summary(&nobody_after),
            ),
            (0, vec![json!(["hosting", 1, ["contact", "email"]])]),
        )?;
        same(
            "ErasureReport::recipients matches the categories erased",
            (
                declared_summary(&erased_recipients),
                disclosed_summary(&erased_recipients),
                erased_disclosures_count,
            ),
            (
                vec![
                    json!(["hosting", "processor", ["NO"]]),
                    json!(["mailer", "processor", ["IE"]]),
                    json!(["support_desk", "third_party", ["US", "GB"]]),
                ],
                vec![
                    json!(["mailer", 2, ["email"]]),
                    json!(["support_desk", 1, ["ticket_note"]]),
                    json!(["hosting", 1, ["contact", "email"]]),
                ],
                4,
            ),
        )?;
        same(
            "after erasure deletes ticket, SupportDesk leaves declared but remains in disclosed",
            (
                declared_summary(&kim_after_erasure),
                disclosed_summary(&kim_after_erasure),
            ),
            (
                vec![
                    json!(["hosting", "processor", ["NO"]]),
                    json!(["mailer", "processor", ["IE"]]),
                ],
                vec![
                    json!(["mailer", 2, ["email"]]),
                    json!(["support_desk", 1, ["ticket_note"]]),
                    json!(["hosting", 1, ["contact", "email"]]),
                ],
            ),
        )?;
        same(
            "drift refused",
            matches!(
                drift,
                Some(PersonalError::Drift {
                    from: LayerSource::Database,
                    frozen: Some(_),
                    ..
                })
            ),
            true,
        )?;
        same(
            "unknown subject refused",
            unknown,
            Some(PersonalError::UnknownSubject {
                subject: "visitor".to_owned(),
            }),
        )?;
        same(
            "function volatilities",
            volatilities,
            ("v".to_owned(), "s".to_owned()),
        )
    }
    let ctx = TestContext::new("personal_disclosures_recipients").await;
    let produced = run(&ctx).await;
    ctx.delete().await;
    verify(produced)
}

// [spec:pgorm:req:personal.disclose/test]    `disclose_for` records the call's scope values (`NULL` under `Every`) in `<layer>.disclosed_<subject>` and returns them on `DisclosureRecord::scopes`
// [spec:pgorm:req:personal.recipients/test]    `recipients_for` restricts declared recipients to tables within the context's reach and disclosed recipients to disclosures recorded under its scope values
// [spec:pgorm:req:personal.calls-for/test]    `disclose_for` and `recipients_for` pass the context's scope values and `every` to the layer; scoped layer functions raise `22004` for a `NULL` scope not in `every` and `22023` for an unknown scope in `every`
#[pgorm_macros::test]
async fn disclose_and_recipients_for_respect_the_context() -> Result<(), String> {
    struct Scoped {
        member_record: DisclosureRecord,
        admin_record: DisclosureRecord,
        controller_record: DisclosureRecord,
        member_recipients: Recipients,
        admin_recipients: Recipients,
        other_company_recipients: Recipients,
        controller_recipients: Recipients,
        sql_refusals: Vec<String>,
    }
    async fn run(ctx: &TestContext) -> Result<Scoped, String> {
        let produced: Result<Scoped, Error> = async {
            let inventory = scoped_inventory();
            let db = migrated(ctx, &scoped_shapes(), &inventory.migration_file("m1")).await?;
            db.batch_execute(
                "INSERT INTO person VALUES (1, 'Ada'); \
                 INSERT INTO note VALUES (1, 7, 1, 'n7'); \
                 INSERT INTO ticket VALUES (1, 7, 3, 1, 't7u3'), (2, 8, 3, 1, 't8u3');",
            )
            .await?;
            let ada = SubjectValue::new("educator", 1_i64);
            let member = Member {
                company: CompanyId(7),
                user: UserId(3),
            };
            let admin = CompanyAdmin {
                company: CompanyId(7),
                users: Every::new(),
            };
            let other_company = CompanyAdmin {
                company: CompanyId(8),
                users: Every::new(),
            };
            let controller = Controller {
                companies: Every::new(),
                users: Every::new(),
            };

            let d_ticket = Disclosure::of("tickets", "ticket_host", ["ticket_text"])?
                .with_source("member portal");
            let d_note = Disclosure::of("notes", "note_host", ["note_body"])?;
            let d_core = Disclosure::of("core", "core_host", ["core_contact"])?;

            let member_record = inventory.disclose_for(&db, &member, &ada, &d_ticket).await?;
            let admin_record = inventory.disclose_for(&db, &admin, &ada, &d_note).await?;
            let controller_record = inventory
                .disclose_for(&db, &controller, &ada, &d_core)
                .await?;

            let ro = db.read_only();
            let member_recipients = inventory.recipients_for(&ro, &member, &ada).await?;
            let admin_recipients = inventory.recipients_for(&ro, &admin, &ada).await?;
            let other_company_recipients =
                inventory.recipients_for(&ro, &other_company, &ada).await?;
            let controller_recipients = inventory.recipients_for(&ro, &controller, &ada).await?;

            let none_i64: Option<i64> = None;
            let none_text: Option<String> = None;
            let empty_every: Vec<String> = Vec::new();
            let bad_every = vec!["tenant".to_owned()];
            let cats = vec!["note_body".to_owned()];
            let sql_refusals = vec![
                sqlstate(
                    db.query_one(
                        "SELECT pgorm_personal.disclose_educator($1, $2, $3, $4, $5, $6, $7, $8, $9)",
                        &[
                            &1_i64,
                            &"note_host",
                            &"notes",
                            &cats,
                            &none_text,
                            &none_text,
                            &none_i64,
                            &Some(3_i64),
                            &empty_every,
                        ],
                    )
                    .await,
                ),
                sqlstate(
                    db.query_one(
                        "SELECT pgorm_personal.recipients_educator($1, $2, $3, $4)",
                        &[&1_i64, &Some(7_i64), &none_i64, &empty_every],
                    )
                    .await,
                ),
                sqlstate(
                    db.query_one(
                        "SELECT pgorm_personal.recipients_educator($1, $2, $3, $4)",
                        &[&1_i64, &Some(7_i64), &Some(3_i64), &bad_every],
                    )
                    .await,
                ),
            ];

            Ok(Scoped {
                member_record,
                admin_record,
                controller_record,
                member_recipients,
                admin_recipients,
                other_company_recipients,
                controller_recipients,
                sql_refusals,
            })
        }
        .await;
        produced.map_err(|error| error.to_string())
    }
    fn names(r: &Recipients) -> (Vec<&str>, Vec<&str>) {
        (
            r.declared.iter().map(RecipientDef::name).collect(),
            r.disclosed.iter().map(|d| d.recipient.as_str()).collect(),
        )
    }
    fn verify(scoped: Result<Scoped, String>) -> Result<(), String> {
        let Scoped {
            member_record,
            admin_record,
            controller_record,
            member_recipients,
            admin_recipients,
            other_company_recipients,
            controller_recipients,
            sql_refusals,
        } = scoped?;
        same(
            "recorded scope values",
            (
                Value::Object(member_record.scopes),
                Value::Object(admin_record.scopes),
                Value::Object(controller_record.scopes),
            ),
            (
                json!({"company_id": 7, "user_id": 3}),
                json!({"company_id": 7, "user_id": null}),
                json!({"company_id": null, "user_id": null}),
            ),
        )?;
        same(
            "member reaches note & ticket (not unscoped person) and only (7, 3) disclosure",
            names(&member_recipients),
            (vec!["note_host", "ticket_host"], vec!["ticket_host"]),
        )?;
        same(
            "company 7 admin reaches note & ticket and both company 7 disclosures",
            names(&admin_recipients),
            (
                vec!["note_host", "ticket_host"],
                vec!["ticket_host", "note_host"],
            ),
        )?;
        same(
            "company 8 admin reaches only its ticket row and no disclosures",
            names(&other_company_recipients),
            (vec!["ticket_host"], vec![]),
        )?;
        same(
            "controller reaches every table and every disclosure",
            names(&controller_recipients),
            (
                vec!["core_host", "note_host", "ticket_host"],
                vec!["ticket_host", "note_host", "core_host"],
            ),
        )?;
        same(
            "direct SQL scope checks",
            sql_refusals,
            ["22004", "22004", "22023"].map(str::to_owned).to_vec(),
        )
    }
    let ctx = TestContext::new("personal_disclosures_scoped").await;
    let produced = run(&ctx).await;
    ctx.delete().await;
    verify(produced)
}
