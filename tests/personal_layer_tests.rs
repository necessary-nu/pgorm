#![cfg(feature = "with-json")]
//! The database layer an inventory generates, as text: the frozen file's
//! opening line, its digest and the order of its parts, the catalog and the
//! regimes' facts in it, the columns' comments, the functions' security,
//! signatures and revocations, the drop of undeclared functions, and the
//! drift test over a directory of migrations. What the functions do is
//! `personal_layer_live_tests`'s, which shares these tables.

use std::path::PathBuf;

use pgorm::{
    ColumnPairs, ColumnTypeExt, MigrationFile, RelationDef, Schema, TableColumn, TableShape,
    personal::{
        ActivityDef, CategoryDef, Classification as _, Declaration, Erase, FunctionSecurity, Gate,
        HoldDef, Inventory, LayerSource, Link, PERSONAL_DATA_LINE, Period, PersonalError,
        RecipientDef, RecipientKind, Regime, RegimeFacts, Regimes, Retain, SubjectDef,
    },
    pgorm_query::{ColumnType, ForeignKeyAction, Name},
    tests_cfg::scoped::{CompanyId, Member, UserId},
};
use sha2::{Digest, Sha256};

use crate::personal_declare_tests::{same, table};

pub(crate) fn educator() -> SubjectDef {
    SubjectDef::new("educator", ColumnType::BigInteger).with_label("Educators")
}

pub(crate) fn student() -> SubjectDef {
    SubjectDef::new("student", ColumnType::BigInteger)
}

fn teaching() -> ActivityDef {
    ActivityDef::new("teaching", ["teaching"], Gate::None, Vec::<String>::new()).with_recipient(
        RecipientDef::new("hosting", RecipientKind::Processor, ["AU"]),
    )
}

fn category(name: &str, erase: Erase) -> CategoryDef {
    CategoryDef::personal(name, [teaching()], Retain::UntilErasure, erase)
}

/// Invoices, kept six years from their row's `created_at` for tax and
/// erased to `NULL` after.
fn invoices() -> CategoryDef {
    let retain = Retain::For {
        period: Period::Years(6),
        from: Some("created_at".to_owned()),
    };
    CategoryDef::personal("invoice", [teaching()], retain, Erase::Null)
        .with_hold(HoldDef::new("tax_records").with_label("Tax records"))
}

fn id() -> TableColumn {
    TableColumn::new("id", ColumnType::Integer.def())
}

fn subject_column(name: &str, subject: SubjectDef) -> TableColumn {
    TableColumn::new(name, ColumnType::BigInteger.def().subject(subject))
}

/// A nullable subject column personal in its own right, a link of an
/// `all` erased to `NULL`.
fn link_column(name: &str, subject: SubjectDef) -> TableColumn {
    TableColumn::new(
        name,
        ColumnType::BigInteger
            .def()
            .nullable()
            .subject(subject)
            .personal(category("link", Erase::Null), Link::Row),
    )
}

fn field(name: &str, category: CategoryDef, link: Link) -> TableColumn {
    TableColumn::new(
        name,
        ColumnType::Text.def().nullable().personal(category, link),
    )
}

fn keyed(name: &str, columns: Vec<TableColumn>) -> TableShape {
    TableShape::new(table(name), columns)
        .and_then(|shape| shape.with_primary_key(&["id"]))
        .expect("a shape")
}

/// The table, given the belongs-to relation `label` from its `from` column
/// to `to`'s `id`, deleting as `on_delete` says.
fn related(
    shape: TableShape,
    label: &str,
    from: &str,
    to: &str,
    on_delete: ForeignKeyAction,
) -> TableShape {
    let mut relation = RelationDef::belongs_to(
        shape.table().clone(),
        table(to),
        ColumnPairs::new(Name::runtime(from), Name::runtime("id")),
    );
    relation.on_delete = Some(on_delete);
    shape.with_relation(label, relation).expect("a relation")
}

/// A school's tables: each educator's home row, their CV answers deleted
/// with the row a reviewer's note on them is erased with, their invoices held for tax and the invoices' lines
/// linked `via` them, the messages they sent, each student's home row and
/// enrolments deleted with theirs, notes shared by a student and a teacher
/// until both are erased, remarks about either, and an educator's API
/// token, classified.
pub(crate) fn school() -> Vec<TableShape> {
    let cascade = ForeignKeyAction::Cascade;
    let both = vec!["student_id".to_owned(), "teacher_id".to_owned()];
    vec![
        keyed(
            "educator",
            vec![
                subject_column("id", educator()),
                field("name", category("contact", Erase::Null), Link::Row),
                field(
                    "email",
                    category("contact_email", Erase::Pseudonymise),
                    Link::Row,
                ),
            ],
        ),
        related(
            keyed(
                "cv_answer",
                vec![
                    id(),
                    subject_column("educator_id", educator()),
                    field(
                        "qualifications",
                        category("cv_answer", Erase::DeleteRow),
                        Link::Row,
                    ),
                    field("reviewer_note", category("contact", Erase::Null), Link::Row),
                ],
            ),
            "Educator",
            "educator_id",
            "educator",
            cascade,
        ),
        related(
            keyed(
                "invoice",
                vec![
                    id(),
                    subject_column("educator_id", educator()),
                    TableColumn::new(
                        "created_at",
                        ColumnType::TimestampWithTimeZone.def().nullable(),
                    ),
                    field("amount", invoices(), Link::Row),
                ],
            ),
            "Educator",
            "educator_id",
            "educator",
            cascade,
        ),
        related(
            keyed(
                "invoice_line",
                vec![
                    id(),
                    TableColumn::new("invoice_id", ColumnType::Integer.def()),
                    field(
                        "detail",
                        category("contact", Erase::Null),
                        Link::Via(table("invoice")),
                    ),
                ],
            ),
            "Invoice",
            "invoice_id",
            "invoice",
            cascade,
        ),
        keyed(
            "message",
            vec![
                id(),
                subject_column("sender_id", educator()),
                subject_column("recipient_id", educator()),
                field(
                    "body",
                    category("message_body", Erase::Null),
                    Link::Column("sender_id".to_owned()),
                ),
            ],
        ),
        keyed(
            "student",
            vec![
                subject_column("id", student()),
                field(
                    "name",
                    category("student_profile", Erase::DeleteRow),
                    Link::Row,
                ),
            ],
        ),
        related(
            keyed(
                "enrolment",
                vec![
                    id(),
                    subject_column("student_id", student()),
                    field("grade", category("enrolment", Erase::DeleteRow), Link::Row),
                ],
            ),
            "Student",
            "student_id",
            "student",
            ForeignKeyAction::Restrict,
        ),
        keyed(
            "joint_note",
            vec![
                id(),
                link_column("student_id", student()),
                link_column("teacher_id", educator()),
                field("note", category("joint_note", Erase::Null), Link::All(both)),
            ],
        ),
        keyed(
            "remark",
            vec![
                id(),
                subject_column("student_id", student()),
                subject_column("teacher_id", educator()),
                field(
                    "body",
                    category("remark", Erase::Replace("[erased]".into())),
                    Link::Any(vec![
                        Link::Column("student_id".to_owned()),
                        Link::Column("teacher_id".to_owned()),
                    ]),
                ),
            ],
        ),
        keyed(
            "api_token",
            vec![
                id(),
                subject_column("educator_id", educator()),
                TableColumn::new(
                    "token",
                    ColumnType::Text
                        .def()
                        .nullable()
                        .classified(CategoryDef::classified(
                            "api_token",
                            Retain::UntilDeleted,
                            Erase::Null,
                        )),
                ),
            ],
        )
        .no_personal_data(),
    ]
}

pub(crate) fn school_inventory(tables: Vec<TableShape>, security: FunctionSecurity) -> Inventory {
    let mut builder = Inventory::new();
    for shape in tables {
        builder = builder.shape(shape);
    }
    builder
        .functions(security)
        .evidence(Period::Years(3), HoldDef::new("consent_records"))
        .build()
        .expect("the school's inventory builds")
}

/// A platform's tables under a member's context, its companies and users:
/// a person's home row, shared by every company; a company's notes about
/// them; a company's tickets, each of one of its users; and a user's audit
/// entries, scoped by the user alone.
pub(crate) fn platform() -> Vec<TableShape> {
    let scope = |name: &str| TableColumn::new(name, ColumnType::BigInteger.def());
    let scoped = |shape: TableShape, company: bool, user: bool| {
        let shape = match company {
            true => shape
                .with_scope::<CompanyId>("company_id")
                .expect("a scope"),
            false => shape,
        };
        match user {
            true => shape.with_scope::<UserId>("user_id").expect("a scope"),
            false => shape,
        }
    };
    vec![
        keyed(
            "person",
            vec![
                subject_column("id", educator()),
                field("name", category("contact", Erase::Null), Link::Row),
            ],
        ),
        scoped(
            related(
                keyed(
                    "note",
                    vec![
                        id(),
                        scope("company_id"),
                        subject_column("educator_id", educator()),
                        field("body", category("note_body", Erase::Null), Link::Row),
                    ],
                ),
                "Person",
                "educator_id",
                "person",
                ForeignKeyAction::Cascade,
            ),
            true,
            false,
        ),
        scoped(
            keyed(
                "ticket",
                vec![
                    id(),
                    scope("company_id"),
                    scope("user_id"),
                    subject_column("educator_id", educator()),
                    field("text", category("ticket_text", Erase::Null), Link::Row),
                ],
            ),
            true,
            true,
        ),
        scoped(
            keyed(
                "audit",
                vec![
                    id(),
                    scope("user_id"),
                    subject_column("educator_id", educator()),
                    field("entry", category("audit_entry", Erase::Null), Link::Row),
                ],
            ),
            false,
            true,
        ),
    ]
}

pub(crate) fn platform_inventory() -> Inventory<(), Member> {
    let mut builder = Inventory::<(), Member>::new();
    for shape in platform() {
        builder = builder.shape(shape);
    }
    builder
        .functions(FunctionSecurity::Definer)
        .evidence(Period::Years(3), HoldDef::new("consent_records"))
        .build()
        .expect("the platform's inventory builds")
}

/// The lines of `text` naming each part of the layer, in the order the
/// text gives them.
fn parts(text: &str) -> Vec<String> {
    text.lines()
        .filter(|line| line.starts_with("-- ") && !line.starts_with(PERSONAL_DATA_LINE))
        .map(str::to_owned)
        .collect()
}

fn sha256(text: &str) -> String {
    Sha256::digest(text.as_bytes())
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

// [spec:pgorm:req:personal.frozen+1/test]    the file opens with the personal-data line, its digest the SHA-256 of the text between that line and the closing one, which writes the digest into the `layer` row; its parts come in the fixed order; the same inventory writes the same text twice and whatever order its tables were added in; and the text parses as PostgreSQL 19's grammar
#[test]
fn the_frozen_file_opens_with_its_digest() -> Result<(), String> {
    struct Frozen {
        name: String,
        first: Option<String>,
        last: Option<String>,
        digest: String,
        hashed: String,
        parts: Vec<String>,
        again: bool,
        reordered: bool,
        parses: Vec<Result<(), String>>,
    }
    fn frozen() -> Frozen {
        let inventory = school_inventory(school(), FunctionSecurity::Invoker);
        let file = inventory.migration_file("m20260101_000001_personal_data");
        let text = file.text().to_owned();
        let lines: Vec<&str> = text.lines().collect();
        let between = match lines.as_slice() {
            [_, middle @ .., _] => middle.iter().map(|line| format!("{line}\n")).collect(),
            _ => String::new(),
        };
        let mut reversed = school();
        reversed.reverse();
        let reordered = school_inventory(reversed, FunctionSecurity::Invoker);
        let platform = platform_inventory().migration_file("m2");
        let definer = school_inventory(school(), FunctionSecurity::Definer).migration_file("m3");
        Frozen {
            name: file.name().to_owned(),
            first: lines.first().map(|line| (*line).to_owned()),
            last: lines.last().map(|line| (*line).to_owned()),
            digest: inventory.digest(),
            hashed: sha256(&between),
            parts: parts(&text),
            again: inventory.migration_file("m20260101_000001_personal_data") == file,
            reordered: reordered.migration_file("m20260101_000001_personal_data") == file,
            parses: [file.text(), platform.text(), definer.text()]
                .iter()
                .map(|text| pgorm::sql_check::check_sql(text).map_err(|error| error.to_string()))
                .collect(),
        }
    }
    fn opens_with_its_digest(
        Frozen {
            name,
            first,
            last,
            digest,
            hashed,
            parts,
            again,
            reordered,
            parses,
        }: Frozen,
    ) -> Result<(), String> {
        same(
            "the name",
            name,
            "m20260101_000001_personal_data".to_owned(),
        )?;
        same("the digest", digest.clone(), hashed)?;
        same(
            "the first line",
            first,
            Some(format!("{PERSONAL_DATA_LINE}{digest}")),
        )?;
        same(
            "the last line",
            last,
            Some(format!(
                "UPDATE \"pgorm_personal\".\"layer\" SET \"digest\" = '{digest}';"
            )),
        )?;
        same(
            "the parts",
            parts,
            [
                "-- the layer's schema",
                "-- the catalog",
                "-- the records' tables",
                "-- the columns' comments",
                "-- pgcrypto, which pseudonymises",
                "-- the functions",
                "-- the layer's functions it does not declare",
            ]
            .map(str::to_owned)
            .to_vec(),
        )?;
        same("the text written twice", again, true)?;
        same("the tables in another order", reordered, true)?;
        same("the grammar", parses, vec![Ok(()), Ok(()), Ok(())])
    }
    opens_with_its_digest(frozen())
}

/// A regime whose facts are text a statement would end at, which reaches
/// the layer as JSON in the catalog's literals alone.
struct Quoting;

impl Regime for Quoting {
    const NAME: &'static str = "quoting";

    fn refusals(_: Declaration<'_>, _: &str) -> Vec<String> {
        Vec::new()
    }

    fn check<R: Regimes, Cx: pgorm::ScopeContext>(_: &Inventory<R, Cx>) -> Vec<String> {
        Vec::new()
    }
}

const QUOTING: &str = r#"{"basis":"x'); DROP TABLE educator; --"}"#;

/// The layer of the school's contact table and its evidence, under the
/// regime `quoting` where `facts` says, every declaration carrying
/// [`QUOTING`] as its facts, and under none otherwise.
fn quoted(facts: bool) -> MigrationFile {
    let regime = |declared: RegimeFacts| match facts {
        true => declared.with("quoting", QUOTING),
        false => declared,
    };
    let hosting = RecipientDef::new("hosting", RecipientKind::Processor, ["AU"])
        .with_facts(regime(RegimeFacts::new()));
    let teaching = ActivityDef::new("teaching", ["teaching"], Gate::None, Vec::<String>::new())
        .with_recipient(hosting)
        .with_facts(regime(RegimeFacts::new()));
    let contact = CategoryDef::personal("contact", [teaching], Retain::UntilErasure, Erase::Null)
        .with_facts(regime(RegimeFacts::new()));
    let shape = keyed(
        "educator",
        vec![
            subject_column("id", educator()),
            field("name", contact, Link::Row),
        ],
    );
    let hold = HoldDef::new("consent_records").with_facts(regime(RegimeFacts::new()));
    let built = match facts {
        true => Inventory::<(Quoting,)>::new()
            .shape(shape)
            .functions(FunctionSecurity::Invoker)
            .evidence(Period::Years(3), hold)
            .build()
            .map(|inventory| inventory.migration_file("m1")),
        false => Inventory::<()>::new()
            .shape(shape)
            .functions(FunctionSecurity::Invoker)
            .evidence(Period::Years(3), hold)
            .build()
            .map(|inventory| inventory.migration_file("m1")),
    };
    built.unwrap_or_else(|error| panic!("the quoting inventory builds: {error}"))
}

/// The text of `file` from its functions on, which no regime's facts reach.
fn functions_of(file: &MigrationFile) -> String {
    let text = file.text();
    let start = text.find("-- the functions").unwrap_or(text.len());
    let end = text.rfind("UPDATE ").unwrap_or(text.len());
    text[start..end.max(start)].to_owned()
}

// [spec:pgorm:def:personal.catalog/test]    the layer creates the ten catalog tables where they are not, empties each and writes the declarations' rows, each `facts` a `jsonb` object from the regime's name to its facts, and the `layer` row its function security
// [spec:pgorm:req:personal.regime-sql/test]    a regime's facts reach the file only as JSON inside the catalog's literals, text that would end a statement escaped within them, and the functions are the same text with the regime's facts as without
#[test]
fn the_catalog_holds_each_declaration_and_its_facts() -> Result<(), String> {
    struct Catalog {
        created: Vec<bool>,
        emptied: Vec<bool>,
        facts: Vec<bool>,
        layer_row: bool,
        outside_literals: usize,
        functions_alike: bool,
        parses: Result<(), String>,
    }
    fn catalog() -> Catalog {
        let with = quoted(true);
        let without = quoted(false);
        let tables = [
            "regimes",
            "classification",
            "subjects",
            "recipients",
            "activities",
            "holds",
            "categories",
            "scopes",
            "columns",
            "layer",
        ];
        let text = with.text();
        let facts = format!("{{\"quoting\":{QUOTING}}}");
        let literal = format!("'{}'::jsonb", facts.replace('\'', "''"));
        Catalog {
            created: tables
                .iter()
                .map(|t| {
                    text.contains(&format!(
                        "CREATE TABLE IF NOT EXISTS \"pgorm_personal\".\"{t}\" ("
                    ))
                })
                .collect(),
            emptied: tables
                .iter()
                .map(|t| text.contains(&format!("DELETE FROM \"pgorm_personal\".\"{t}\";\n")))
                .collect(),
            facts: ["recipients", "activities", "holds", "categories"]
                .iter()
                .map(|t| {
                    let start = text
                        .find(&format!("INSERT INTO \"pgorm_personal\".\"{t}\""))
                        .unwrap_or(0);
                    let row = &text[start..];
                    row[..row.find(";\n").unwrap_or(row.len())].contains(&literal)
                })
                .collect(),
            layer_row: text.contains(
                "INSERT INTO \"pgorm_personal\".\"layer\" (\"security\") VALUES\n  ('invoker');",
            ),
            outside_literals: text.matches("DROP TABLE educator").count()
                - text.matches(&literal).count(),
            functions_alike: functions_of(&with) == functions_of(&without),
            parses: pgorm::sql_check::check_sql(text).map_err(|error| error.to_string()),
        }
    }
    fn declares_each(
        Catalog {
            created,
            emptied,
            facts,
            layer_row,
            outside_literals,
            functions_alike,
            parses,
        }: Catalog,
    ) -> Result<(), String> {
        same("the catalog tables created", created, vec![true; 10])?;
        same("the catalog tables emptied", emptied, vec![true; 10])?;
        same("each declaration's facts", facts, vec![true; 4])?;
        same("the layer row", layer_row, true)?;
        same("the facts outside a literal", outside_literals, 0)?;
        same(
            "the functions with and without facts",
            functions_alike,
            true,
        )?;
        same("the grammar", parses, Ok(()))
    }
    declares_each(catalog())
}

mod commented {
    use pgorm::entity::prelude::*;
    use pgorm::personal::{Activity, Classification, ClassifiedData, PersonalData, Subject};

    #[derive(Clone, Copy, Debug, PartialEq, Eq, ValueType, Subject)]
    #[pgorm(subject(name = "educator"))]
    pub struct EducatorId(pub i64);

    #[derive(Activity)]
    #[pgorm(purposes = ["placement"], gate = none, automated_decisions = [])]
    pub struct Placement;

    #[derive(Clone, Copy, Debug, Classification)]
    pub enum Level {
        Restricted,
    }

    #[derive(PersonalData)]
    #[pgorm(
        activity = Placement,
        retain = until_erasure,
        erase = delete_row,
        level = Level::Restricted,
    )]
    pub struct CvAnswer;

    #[derive(ClassifiedData)]
    #[pgorm(retain(for = days(90), from = created_at), erase = null, level = Level::Restricted)]
    pub struct ApiToken;

    #[derive(Clone, Debug, PartialEq, Entity)]
    #[pgorm(table_name = "cv_answer")]
    pub struct Model {
        #[pgorm(primary_key)]
        pub id: i32,
        pub educator_id: EducatorId,
        #[pgorm(personal = CvAnswer, comment = "as the educator wrote it")]
        pub qualifications: String,
        #[pgorm(classified = ApiToken)]
        pub token: Option<String>,
        pub created_at: DateTimeWithTimeZone,
    }

    #[derive(Copy, Clone, Debug, Relation)]
    pub enum Relation {}
}

// [spec:pgorm:def:personal.catalog/test]    a personal or classified column's comment is the comment it declares followed by a line of its classification, its level's clause absent where its category names none, `create_comments_from_entity` and the layer writing the same text
#[test]
fn a_column_comment_ends_in_its_classification() -> Result<(), String> {
    struct Comments {
        level: Option<String>,
        entity: Vec<String>,
        unlevelled: Option<String>,
        via: Option<String>,
        layer: bool,
    }
    fn comments() -> Comments {
        let entity: Vec<String> = Schema::new()
            .create_comments_from_entity(commented::Entity)
            .iter()
            .map(ToString::to_string)
            .collect();
        let inventory: Inventory = Inventory::new()
            .entity::<commented::Entity>()
            .functions(FunctionSecurity::Invoker)
            .evidence(Period::Years(3), HoldDef::new("consent_records"))
            .build()
            .expect("the inventory builds");
        let shape = TableShape::of::<commented::Entity>();
        let line = shape.column_comment("qualifications").unwrap_or_default();
        let schools = school();
        Comments {
            level: commented::Level::Restricted
                .level()
                .map(|level| level.name().to_owned()),
            entity,
            unlevelled: schools[0].column_comment("email"),
            via: schools[3].column_comment("detail"),
            layer: inventory.migration_file("m1").text().contains(&format!(
                "COMMENT ON COLUMN \"public\".\"cv_answer\".\"qualifications\" IS '{}'",
                line.replace('\'', "''")
            )),
        }
    }
    fn classified_by_a_line(
        Comments {
            level,
            entity,
            unlevelled,
            via,
            layer,
        }: Comments,
    ) -> Result<(), String> {
        same("the level", level, Some("restricted".to_owned()))?;
        same(
            "the entity's comments",
            entity,
            vec![
                "COMMENT ON COLUMN \"cv_answer\".\"qualifications\" IS 'as the educator wrote \
                 it\npersonal data: cv_answer of educator; classified restricted; erased by \
                 delete_row; kept until erasure'"
                    .to_owned(),
                "COMMENT ON COLUMN \"cv_answer\".\"token\" IS 'classified data: api_token; \
                 classified restricted; erased by null; kept 90 days from created_at'"
                    .to_owned(),
            ],
        )?;
        same(
            "a column of no level",
            unlevelled,
            Some(
                "personal data: contact_email of educator; erased by pseudonymise; kept until \
                 erasure"
                    .to_owned(),
            ),
        )?;
        same(
            "a column linked via a table",
            via,
            Some(
                "personal data: contact of invoice's subject; erased by null; kept until erasure"
                    .to_owned(),
            ),
        )?;
        same("the layer's comment", layer, true)
    }
    classified_by_a_line(comments())
}

// [spec:pgorm:req:personal.function-security/test]    each function is `CREATE OR REPLACE`, `SECURITY DEFINER` or `SECURITY INVOKER` as the inventory says, its `search_path` `pg_catalog, pg_temp`, every table it names schema-qualified, revoked from `PUBLIC` after it is created, and the file drops the layer's functions it does not declare, naming those it does
#[test]
fn each_function_runs_under_the_chosen_security() -> Result<(), String> {
    struct Security {
        headers: Vec<(String, usize)>,
        revoked: Vec<bool>,
        unqualified: Vec<String>,
        declared: Vec<bool>,
    }
    fn security() -> Security {
        let mut headers = Vec::new();
        let mut revoked = Vec::new();
        let mut declared = Vec::new();
        let mut unqualified = Vec::new();
        for security in [FunctionSecurity::Definer, FunctionSecurity::Invoker] {
            let text = school_inventory(school(), security)
                .migration_file("m1")
                .text()
                .to_owned();
            for clause in [
                "SECURITY DEFINER\nSET search_path = pg_catalog, pg_temp\n",
                "SECURITY INVOKER\nSET search_path = pg_catalog, pg_temp\n",
            ] {
                headers.push((clause.to_owned(), text.matches(clause).count()));
            }
            for signature in [
                "\"pgorm_personal\".\"export_educator\"(bigint)",
                "\"pgorm_personal\".\"erase_educator\"(bigint, bytea)",
                "\"pgorm_personal\".\"opt_out_educator\"(bigint, text, text, text)",
                "\"pgorm_personal\".\"opt_in_educator\"(bigint, text, text, text)",
                "\"pgorm_personal\".\"disclose_educator\"(bigint, text, text, text[], text, text)",
                "\"pgorm_personal\".\"recipients_educator\"(bigint)",
                "\"pgorm_personal\".\"export_student\"(bigint)",
                "\"pgorm_personal\".\"erase_student\"(bigint, bytea)",
                "\"pgorm_personal\".\"opt_out_student\"(bigint, text, text, text)",
                "\"pgorm_personal\".\"opt_in_student\"(bigint, text, text, text)",
                "\"pgorm_personal\".\"disclose_student\"(bigint, text, text, text[], text, text)",
                "\"pgorm_personal\".\"recipients_student\"(bigint)",
                "\"pgorm_personal\".\"sweep\"(integer, bytea)",
            ] {
                let created = text.find(&format!(
                    "CREATE OR REPLACE FUNCTION {}",
                    signature.split('(').next().unwrap_or_default()
                ));
                let revoke = text.find(&format!("REVOKE ALL ON FUNCTION {signature} FROM PUBLIC;"));
                revoked.push(matches!((created, revoke), (Some(c), Some(r)) if c < r));
                declared.push(
                    text.rfind("DO $pgorm$")
                        .is_some_and(|drop| text[drop..].contains(&format!("'{signature}'"))),
                );
            }
            for word in [" FROM \"", " INTO \"", " UPDATE \"", "DELETE FROM \""] {
                for found in text.match_indices(word) {
                    let rest = &text[found.0 + word.len()..];
                    let name = rest.split(['"']).next().unwrap_or_default();
                    let qualified = rest[name.len()..].starts_with("\".\"");
                    if !qualified {
                        unqualified.push(format!("{word}{name}"));
                    }
                }
            }
        }
        Security {
            headers,
            revoked,
            unqualified,
            declared,
        }
    }
    fn under_the_chosen_security(
        Security {
            headers,
            revoked,
            unqualified,
            declared,
        }: Security,
    ) -> Result<(), String> {
        let definer = "SECURITY DEFINER\nSET search_path = pg_catalog, pg_temp\n".to_owned();
        let invoker = "SECURITY INVOKER\nSET search_path = pg_catalog, pg_temp\n".to_owned();
        same(
            "the functions' security",
            headers,
            vec![
                (definer.clone(), 13),
                (invoker.clone(), 0),
                (definer, 0),
                (invoker, 13),
            ],
        )?;
        same(
            "each function revoked after it is created",
            revoked,
            vec![true; 26],
        )?;
        same("each function the drop keeps", declared, vec![true; 26])?;
        same("the tables named unqualified", unqualified, Vec::new())
    }
    under_the_chosen_security(security())
}

// [spec:pgorm:sem:personal.scoped-functions/test]    each function takes its subject's key, one parameter per scope of the context in the order of their names typed as the scope's column, and `every text[] DEFAULT '{}'`, and the records' tables gain a column for each; a scope whose name is a parameter the functions take is renamed past it
#[test]
fn scoped_functions_take_each_scope_by_name() -> Result<(), String> {
    struct Scoped {
        export: bool,
        erase: bool,
        opt_out: bool,
        opt_in: bool,
        records: Vec<bool>,
        catalog: bool,
        renamed: bool,
    }
    fn scoped() -> Scoped {
        let text = platform_inventory().migration_file("m1").text().to_owned();
        let renamed = keyed(
            "keyed",
            vec![
                id(),
                TableColumn::new("key", ColumnType::BigInteger.def()),
                subject_column("educator_id", educator()),
                field("body", category("contact", Erase::Null), Link::Row),
            ],
        )
        .with_scope::<Key>("key")
        .expect("a scope");
        let renamed = Inventory::<(), Key>::new()
            .shape(renamed)
            .functions(FunctionSecurity::Invoker)
            .evidence(Period::Years(3), HoldDef::new("consent_records"))
            .build()
            .expect("the keyed inventory builds")
            .migration_file("m1");
        Scoped {
            export: text.contains(
                "FUNCTION \"pgorm_personal\".\"export_educator\"(\"id\" bigint, \"company_id\" \
                 bigint, \"user_id\" bigint, \"every\" text[] DEFAULT '{}')\nRETURNS jsonb",
            ),
            erase: text.contains(
                "FUNCTION \"pgorm_personal\".\"erase_educator\"(\"id\" bigint, \"company_id\" \
                 bigint, \"user_id\" bigint, \"every\" text[] DEFAULT '{}', \"key\" bytea DEFAULT \
                 NULL)\nRETURNS jsonb",
            ),
            opt_out: text.contains(
                "FUNCTION \"pgorm_personal\".\"opt_out_educator\"(\"id\" bigint, \"activity\" \
                 text, \"company_id\" bigint, \"user_id\" bigint, \"every\" text[] DEFAULT '{}', \
                 \"statement\" text DEFAULT NULL, \"by\" text DEFAULT NULL)\nRETURNS jsonb",
            ),
            opt_in: text.contains(
                "FUNCTION \"pgorm_personal\".\"opt_in_educator\"(\"id\" bigint, \"activity\" \
                 text, \"company_id\" bigint, \"user_id\" bigint, \"every\" text[] DEFAULT '{}', \
                 \"statement\" text DEFAULT NULL, \"by\" text DEFAULT NULL)\nRETURNS jsonb",
            ),
            records: ["choices_educator", "disclosed_educator"]
                .iter()
                .flat_map(|table| {
                    ["company_id", "user_id"].map(|column| {
                        text.contains(&format!(
                            "ALTER TABLE \"pgorm_personal\".\"{table}\" ADD COLUMN IF NOT EXISTS \
                             \"{column}\" bigint;"
                        ))
                    })
                })
                .collect(),
            catalog: text.contains(
                "('CompanyId', 'company_id', 'public', 'note', 'company_id'),\n  ('CompanyId', \
                 'company_id', 'public', 'ticket', 'company_id'),\n  ('UserId', 'user_id', \
                 'public', 'audit', 'user_id'),\n  ('UserId', 'user_id', 'public', 'ticket', \
                 'user_id');",
            ),
            renamed: renamed.text().contains(
                "\"erase_educator\"(\"id\" bigint, \"scope_key\" bigint, \"every\" text[] DEFAULT \
                 '{}', \"key\" bytea DEFAULT NULL)",
            ),
        }
    }
    fn by_name(
        Scoped {
            export,
            erase,
            opt_out,
            opt_in,
            records,
            catalog,
            renamed,
        }: Scoped,
    ) -> Result<(), String> {
        same("the export's parameters", export, true)?;
        same("the erasure's parameters", erase, true)?;
        same("the opt_out's parameters", opt_out, true)?;
        same("the opt_in's parameters", opt_in, true)?;
        same("the records' scope columns", records, vec![true; 4])?;
        same("the catalog's scopes", catalog, true)?;
        same("a scope renamed past `key`", renamed, true)
    }
    by_name(scoped())
}

/// A scope whose name is the parameter the erasure takes its key as.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, pgorm::ValueType, pgorm::Scope)]
pub struct Key(pub i64);

/// A directory of migrations a drift test reads, under the system's
/// temporary directory, named for this run.
fn migrations(label: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(crate::common::setup::scoped_db_name(label));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("the migrations directory is created");
    dir
}

/// What `check_frozen` answers for `inventory` over `dir`, as text.
fn checked<R, Cx>(inventory: &Inventory<R, Cx>, dir: &std::path::Path) -> String {
    match inventory.check_frozen(dir) {
        Ok(()) => "frozen".to_owned(),
        Err(PersonalError::Drift {
            from: LayerSource::File(file),
            frozen,
            current,
        }) => format!(
            "drift {file:?} {} {}",
            frozen.map_or("none", |d| if d == current { "same" } else { "other" }),
            if current == inventory.digest() {
                "current"
            } else {
                "stale"
            }
        ),
        Err(PersonalError::Unreadable { .. }) => "unreadable".to_owned(),
        Err(other) => format!("{other}"),
    }
}

// [spec:pgorm:req:personal.drift/test]    `check_frozen` reads the directory's `.sql` files in name order and holds the last opening with the personal-data line to the text `migration_file` writes: none is drift naming no file, a changed declaration or an edited file is drift naming the file and both digests, a later frozen file answers it, other migrations are passed over, and a directory that cannot be read is `Unreadable`
#[test]
fn the_drift_test_holds_the_last_frozen_file() -> Result<(), String> {
    fn answers() -> Result<Vec<String>, String> {
        let dir = migrations("personal_layer_drift");
        let io = |error: std::io::Error| error.to_string();
        let school = school_inventory(school(), FunctionSecurity::Invoker);
        let definer = school_inventory(self::school(), FunctionSecurity::Definer);
        let mut answers = vec![checked(&school, &dir)];
        MigrationFile::new("m20260101_000000_schema", ["SELECT 1"])
            .freeze(&dir)
            .map_err(io)?;
        answers.push(checked(&school, &dir));
        school
            .migration_file("m20260101_000001_personal_data")
            .freeze(&dir)
            .map_err(io)?;
        answers.push(checked(&school, &dir));
        answers.push(checked(&definer, &dir));
        definer
            .migration_file("m20260101_000002_personal_data")
            .freeze(&dir)
            .map_err(io)?;
        answers.push(checked(&definer, &dir));
        answers.push(checked(&school, &dir));
        let last = dir.join("m20260101_000002_personal_data.sql");
        let edited = std::fs::read_to_string(&last)
            .map_err(io)?
            .replace("SECURITY DEFINER", "SECURITY INVOKER");
        std::fs::write(&last, edited).map_err(io)?;
        answers.push(checked(&definer, &dir));
        std::fs::remove_dir_all(&dir).map_err(io)?;
        answers.push(checked(&school, &dir));
        Ok(answers)
    }
    fn holds_the_last(answers: Result<Vec<String>, String>) -> Result<(), String> {
        same(
            "the drift test's answers",
            answers?,
            vec![
                "drift None none current".to_owned(),
                "drift None none current".to_owned(),
                "frozen".to_owned(),
                "drift Some(\"m20260101_000001_personal_data.sql\") other current".to_owned(),
                "frozen".to_owned(),
                "drift Some(\"m20260101_000002_personal_data.sql\") other current".to_owned(),
                "drift Some(\"m20260101_000002_personal_data.sql\") same current".to_owned(),
                "unreadable".to_owned(),
            ],
        )
    }
    holds_the_last(answers())
}
