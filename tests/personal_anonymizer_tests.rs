#![cfg(feature = "with-json")]
//! The optional PostgreSQL Anonymizer file an inventory generates: its
//! opening line and digest, its `SECURITY LABEL FOR anon` statements for
//! `null`, `replace(v)` and `anon = ".."` categories across personal and
//! classified columns, its closing comment for columns with no rule, its
//! separation from `migration_file`, its determinism and grammar, and its
//! drift test `check_frozen_anonymizer`.

use std::path::PathBuf;

use pgorm::{
    ColumnTypeExt, MigrationFile, TableColumn, TableShape,
    personal::{
        ActivityDef, CategoryDef, Erase, FunctionSecurity, Gate, HoldDef, Inventory, LayerSource,
        Link, PERSONAL_DATA_ANON_LINE, Period, PersonalError, Retain, SubjectDef,
    },
    pgorm_query::{ColumnType, Name, TableName},
};
use sha2::{Digest, Sha256};

use crate::personal_declare_tests::{same, table};

fn sha256(text: &str) -> String {
    Sha256::digest(text.as_bytes())
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

fn educator() -> SubjectDef {
    SubjectDef::new("educator", ColumnType::BigInteger)
}

fn teaching() -> ActivityDef {
    ActivityDef::new("teaching", ["teaching"], Gate::None, Vec::<String>::new())
}

fn personal_cat(name: &str, erase: Erase) -> CategoryDef {
    CategoryDef::personal(name, [teaching()], Retain::UntilErasure, erase)
}

fn classified_cat(name: &str, erase: Erase) -> CategoryDef {
    CategoryDef::classified(name, Retain::UntilDeleted, erase)
}

fn id() -> TableColumn {
    TableColumn::new("id", ColumnType::Integer.def())
}

fn subject_id(name: &str) -> TableColumn {
    TableColumn::new(name, ColumnType::BigInteger.def().subject(educator()))
}

fn keyed(name: TableName, columns: Vec<TableColumn>) -> TableShape {
    TableShape::new(name, columns)
        .and_then(|shape| shape.with_primary_key(&["id"]))
        .expect("a shape")
}

fn build(tables: Vec<TableShape>) -> Inventory {
    let mut builder = Inventory::new();
    for shape in tables {
        builder = builder.shape(shape);
    }
    builder
        .functions(FunctionSecurity::Invoker)
        .evidence(Period::Years(3), HoldDef::new("consent_records"))
        .build()
        .expect("the inventory builds")
}

/// Tables covering every masking case: `null`, `replace(v)` across strings
/// (plain, single-quoted, backslashed), integers and booleans, `anon = ".."`
/// overriding `null`/`replace` and giving `pseudonymise`/`delete_row` a
/// rule, classified columns, a custom schema, and unmasked columns.
fn masking_tables() -> Vec<TableShape> {
    let custom_table = TableName::SchemaTable(Name::runtime("hr"), Name::runtime("profile"));
    vec![
        keyed(
            table("person"),
            vec![
                subject_id("id"),
                TableColumn::new("plain", ColumnType::Text.def()),
                TableColumn::new(
                    "name",
                    ColumnType::Text
                        .def()
                        .nullable()
                        .personal(personal_cat("contact", Erase::Null), Link::Row),
                ),
                TableColumn::new(
                    "nickname",
                    ColumnType::Text.def().personal(
                        personal_cat("nickname", Erase::Replace("[erased]".into())),
                        Link::Row,
                    ),
                ),
                TableColumn::new(
                    "quote_note",
                    ColumnType::Text.def().personal(
                        personal_cat("quote_note", Erase::Replace("o'reilly's".into())),
                        Link::Row,
                    ),
                ),
                TableColumn::new(
                    "slash_note",
                    ColumnType::Text.def().personal(
                        personal_cat("slash_note", Erase::Replace(r"a\b".into())),
                        Link::Row,
                    ),
                ),
                TableColumn::new(
                    "age",
                    ColumnType::Integer
                        .def()
                        .personal(personal_cat("age", Erase::Replace(0i32.into())), Link::Row),
                ),
                TableColumn::new(
                    "active",
                    ColumnType::Boolean.def().personal(
                        personal_cat("active", Erase::Replace(false.into())),
                        Link::Row,
                    ),
                ),
                TableColumn::new(
                    "email",
                    ColumnType::Text
                        .def()
                        .nullable()
                        .personal(personal_cat("email", Erase::Pseudonymise), Link::Row),
                ),
                TableColumn::new(
                    "bio",
                    ColumnType::Text.def().nullable().personal(
                        personal_cat("bio", Erase::Null)
                            .with_anon("MASKED WITH FUNCTION anon.lorem_ipsum()"),
                        Link::Row,
                    ),
                ),
                TableColumn::new(
                    "tag",
                    ColumnType::Text.def().personal(
                        personal_cat("tag", Erase::Replace("x".into()))
                            .with_anon("MASKED WITH VALUE 'custom''s'"),
                        Link::Row,
                    ),
                ),
                TableColumn::new(
                    "work_email",
                    ColumnType::Text.def().nullable().personal(
                        personal_cat("work_email", Erase::Pseudonymise)
                            .with_anon("MASKED WITH FUNCTION anon.fake_email()"),
                        Link::Row,
                    ),
                ),
            ],
        ),
        keyed(
            table("cv_answer"),
            vec![
                id(),
                subject_id("educator_id"),
                TableColumn::new(
                    "qualifications",
                    ColumnType::Text
                        .def()
                        .personal(personal_cat("cv_answer", Erase::DeleteRow), Link::Row),
                ),
                TableColumn::new(
                    "summary",
                    ColumnType::Text.def().personal(
                        personal_cat("cv_summary", Erase::DeleteRow)
                            .with_anon("MASKED WITH VALUE 'redacted'"),
                        Link::Row,
                    ),
                ),
            ],
        ),
        keyed(
            custom_table,
            vec![
                id(),
                subject_id("educator_id"),
                TableColumn::new(
                    "secret_token",
                    ColumnType::Text
                        .def()
                        .nullable()
                        .classified(classified_cat("api_token", Erase::Null)),
                ),
                TableColumn::new(
                    "secret_code",
                    ColumnType::Text
                        .def()
                        .classified(classified_cat("secret_code", Erase::Replace("0000".into()))),
                ),
                TableColumn::new(
                    "secret_blob",
                    ColumnType::Text.def().classified(
                        classified_cat("secret_blob", Erase::DeleteRow)
                            .with_anon("MASKED WITH FUNCTION anon.md5(secret_blob)"),
                    ),
                ),
                TableColumn::new(
                    "raw_key",
                    ColumnType::Text
                        .def()
                        .classified(classified_cat("raw_key", Erase::DeleteRow)),
                ),
            ],
        )
        .no_personal_data(),
    ]
}

// [spec:pgorm:req:personal.anonymizer/test]    `anonymizer_file` writes `SECURITY LABEL FOR anon` statements for every `null`, `replace(v)` and `anon = ".."` personal or classified column in sorted `schema.table` and column order, with `anon` overriding `null`/`replace` and giving `pseudonymise`/`delete_row` rules, lists every column with no rule in the closing comment, leaves non-personal/non-classified columns out, stays separate from `migration_file`, and installs or configures nothing of `anon`
#[test]
fn anonymizer_file_writes_rules_and_lists_unmasked_columns() -> Result<(), String> {
    struct Output {
        name: String,
        text: String,
        digest: String,
        hashed: String,
        layer_has_anon: bool,
        parses: Result<(), String>,
    }
    fn generate() -> Output {
        let inventory = build(masking_tables());
        let file = inventory.anonymizer_file("m20260101_000002_personal_data_anon");
        let text = file.text().to_owned();
        let after_opening = text
            .split_once('\n')
            .map(|(_, body)| body)
            .unwrap_or_default();
        let layer = inventory.migration_file("m20260101_000001_personal_data");
        Output {
            name: file.name().to_owned(),
            digest: inventory.anonymizer_digest(),
            hashed: sha256(after_opening),
            layer_has_anon: layer.text().contains("SECURITY LABEL FOR anon"),
            parses: pgorm::sql_check::check_sql(&text).map_err(|error| error.to_string()),
            text,
        }
    }
    fn matches_spec(
        Output {
            name,
            text,
            digest,
            hashed,
            layer_has_anon,
            parses,
        }: Output,
    ) -> Result<(), String> {
        same(
            "the file name",
            name,
            "m20260101_000002_personal_data_anon".to_owned(),
        )?;
        same("the digest matches SHA-256 of body", digest.clone(), hashed)?;
        same("the grammar", parses, Ok(()))?;
        same(
            "the regular layer file carries no anon labels",
            layer_has_anon,
            false,
        )?;
        let expected = format!(
            "{PERSONAL_DATA_ANON_LINE}{digest}\n\
             SECURITY LABEL FOR anon ON COLUMN \"hr\".\"profile\".\"secret_token\" IS 'MASKED WITH VALUE NULL';\n\
             SECURITY LABEL FOR anon ON COLUMN \"hr\".\"profile\".\"secret_code\" IS 'MASKED WITH VALUE ''0000''';\n\
             SECURITY LABEL FOR anon ON COLUMN \"hr\".\"profile\".\"secret_blob\" IS 'MASKED WITH FUNCTION anon.md5(secret_blob)';\n\
             SECURITY LABEL FOR anon ON COLUMN \"public\".\"cv_answer\".\"summary\" IS 'MASKED WITH VALUE ''redacted''';\n\
             SECURITY LABEL FOR anon ON COLUMN \"public\".\"person\".\"name\" IS 'MASKED WITH VALUE NULL';\n\
             SECURITY LABEL FOR anon ON COLUMN \"public\".\"person\".\"nickname\" IS 'MASKED WITH VALUE ''[erased]''';\n\
             SECURITY LABEL FOR anon ON COLUMN \"public\".\"person\".\"quote_note\" IS E'MASKED WITH VALUE E''o\\\\''reilly\\\\''s''';\n\
             SECURITY LABEL FOR anon ON COLUMN \"public\".\"person\".\"slash_note\" IS E'MASKED WITH VALUE E''a\\\\\\\\b''';\n\
             SECURITY LABEL FOR anon ON COLUMN \"public\".\"person\".\"age\" IS 'MASKED WITH VALUE 0';\n\
             SECURITY LABEL FOR anon ON COLUMN \"public\".\"person\".\"active\" IS 'MASKED WITH VALUE FALSE';\n\
             SECURITY LABEL FOR anon ON COLUMN \"public\".\"person\".\"bio\" IS 'MASKED WITH FUNCTION anon.lorem_ipsum()';\n\
             SECURITY LABEL FOR anon ON COLUMN \"public\".\"person\".\"tag\" IS 'MASKED WITH VALUE ''custom''''s''';\n\
             SECURITY LABEL FOR anon ON COLUMN \"public\".\"person\".\"work_email\" IS 'MASKED WITH FUNCTION anon.fake_email()';\n\
             -- columns with no PostgreSQL Anonymizer rule unless `anon = \"..\"` is declared:\n\
             --   hr.profile.raw_key (raw_key, erased by delete_row)\n\
             --   public.cv_answer.qualifications (cv_answer, erased by delete_row)\n\
             --   public.person.email (email, erased by pseudonymise)\n"
        );
        same("the generated file", text, expected)
    }
    matches_spec(generate())
}

mod derived {
    use pgorm::entity::prelude::*;
    use pgorm::personal::{Activity, ClassifiedData, PersonalData, Subject};

    #[derive(Clone, Copy, Debug, PartialEq, Eq, ValueType, Subject)]
    #[pgorm(subject(name = "member"))]
    pub struct MemberId(pub i64);

    #[derive(Activity)]
    #[pgorm(purposes = ["accounts"], gate = none, automated_decisions = [])]
    pub struct Accounts;

    #[derive(PersonalData)]
    #[pgorm(
        activity = Accounts,
        retain = until_erasure,
        erase = pseudonymise,
        anon = "MASKED WITH FUNCTION anon.fake_email()",
    )]
    pub struct WorkEmail;

    #[derive(PersonalData)]
    #[pgorm(activity = Accounts, retain = until_erasure, erase = replace("[redacted]"))]
    pub struct DisplayName;

    #[derive(ClassifiedData)]
    #[pgorm(retain = until_deleted, erase = null)]
    pub struct ApiKey;

    #[derive(Clone, Debug, PartialEq, Eq, Entity)]
    #[pgorm(table_name = "member")]
    pub struct Model {
        #[pgorm(primary_key, auto_increment = false)]
        pub id: MemberId,
        #[pgorm(personal = WorkEmail)]
        pub email: Option<String>,
        #[pgorm(personal = DisplayName)]
        pub display_name: String,
        #[pgorm(classified = ApiKey)]
        pub api_key: Option<String>,
    }

    #[derive(Copy, Clone, Debug, Relation)]
    pub enum Relation {}
}

// [spec:pgorm:req:personal.anonymizer/test]    derived categories with `anon = ".."` and `replace(..)` generate matching security labels, tables added in reverse order produce the same file and digest, and edge-case inventories (all masked, all unmasked, and empty) parse cleanly under PostgreSQL 19's grammar
#[test]
fn anonymizer_file_is_deterministic_and_handles_edge_cases() -> Result<(), String> {
    struct Checked {
        again: bool,
        reordered: bool,
        reordered_digest: bool,
        derived_text: String,
        derived_digest: String,
        all_unmasked_has_label: bool,
        all_unmasked_lists_col: bool,
        parses: Vec<Result<(), String>>,
    }
    fn run() -> Checked {
        let forward = build(masking_tables());
        let mut reversed_tables = masking_tables();
        reversed_tables.reverse();
        let reversed = build(reversed_tables);

        let f1 = forward.anonymizer_file("m1");
        let f2 = forward.anonymizer_file("m1");
        let rev = reversed.anonymizer_file("m1");

        let derived_inv: Inventory = Inventory::new()
            .entity::<derived::Entity>()
            .functions(FunctionSecurity::Invoker)
            .evidence(Period::Years(3), HoldDef::new("consent_records"))
            .build()
            .expect("the derived inventory builds");
        let derived_file = derived_inv.anonymizer_file("m_derived");

        let only_unmasked = build(vec![keyed(
            table("notes"),
            vec![
                id(),
                subject_id("educator_id"),
                TableColumn::new(
                    "body",
                    ColumnType::Text
                        .def()
                        .personal(personal_cat("note", Erase::DeleteRow), Link::Row),
                ),
            ],
        )]);
        let only_unmasked_file = only_unmasked.anonymizer_file("m_unmasked");

        let empty = build(Vec::new());
        let empty_file = empty.anonymizer_file("m_empty");

        Checked {
            again: f1 == f2,
            reordered: f1 == rev,
            reordered_digest: forward.anonymizer_digest() == reversed.anonymizer_digest(),
            derived_text: derived_file.text().to_owned(),
            derived_digest: derived_inv.anonymizer_digest(),
            all_unmasked_has_label: only_unmasked_file.text().contains("SECURITY LABEL"),
            all_unmasked_lists_col: only_unmasked_file
                .text()
                .contains("--   public.notes.body (note, erased by delete_row)\n"),
            parses: [
                derived_file.text(),
                only_unmasked_file.text(),
                empty_file.text(),
            ]
            .iter()
            .map(|text| pgorm::sql_check::check_sql(text).map_err(|error| error.to_string()))
            .collect(),
        }
    }
    fn verify(
        Checked {
            again,
            reordered,
            reordered_digest,
            derived_text,
            derived_digest,
            all_unmasked_has_label,
            all_unmasked_lists_col,
            parses,
        }: Checked,
    ) -> Result<(), String> {
        same("the text written twice", again, true)?;
        same("the tables in reverse order", reordered, true)?;
        same("the digest in reverse order", reordered_digest, true)?;
        same(
            "the derived file",
            derived_text,
            format!(
                "{PERSONAL_DATA_ANON_LINE}{derived_digest}\n\
             SECURITY LABEL FOR anon ON COLUMN \"public\".\"member\".\"email\" IS 'MASKED WITH FUNCTION anon.fake_email()';\n\
             SECURITY LABEL FOR anon ON COLUMN \"public\".\"member\".\"display_name\" IS 'MASKED WITH VALUE ''[redacted]''';\n\
             SECURITY LABEL FOR anon ON COLUMN \"public\".\"member\".\"api_key\" IS 'MASKED WITH VALUE NULL';\n\
             -- every personal and classified column has a PostgreSQL Anonymizer rule\n"
            ),
        )?;
        same(
            "an all-unmasked inventory writes no SECURITY LABEL",
            all_unmasked_has_label,
            false,
        )?;
        same(
            "an all-unmasked inventory lists its column in the comment",
            all_unmasked_lists_col,
            true,
        )?;
        same(
            "every edge case parses cleanly",
            parses,
            vec![Ok(()), Ok(()), Ok(())],
        )
    }
    verify(run())
}

fn migrations(label: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(crate::common::setup::scoped_db_name(label));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("the migrations directory is created");
    dir
}

fn checked<R, Cx>(inventory: &Inventory<R, Cx>, dir: &std::path::Path) -> String {
    match inventory.check_frozen_anonymizer(dir) {
        Ok(()) => "frozen".to_owned(),
        Err(PersonalError::Drift {
            from: LayerSource::File(file),
            frozen,
            current,
        }) => format!(
            "drift {file:?} {} {}",
            frozen.map_or("none", |d| if d == current { "same" } else { "other" }),
            if current == inventory.anonymizer_digest() {
                "current"
            } else {
                "stale"
            }
        ),
        Err(PersonalError::Unreadable { .. }) => "unreadable".to_owned(),
        Err(other) => format!("{other}"),
    }
}

// [spec:pgorm:req:personal.anonymizer/test]    `check_frozen_anonymizer` holds the last `.sql` file opening with `PERSONAL_DATA_ANON_LINE` to the declarations as `check_frozen` holds the layer: missing or other-only files (including `-- pgorm: personal-data` layer files) drift naming no file, a matching file passes while `check_frozen` ignores it, a changed declaration or in-place edit drifts naming the file and both digests, a newer frozen file answers it, and an unreadable directory is `Unreadable`
#[test]
fn check_frozen_anonymizer_holds_the_last_frozen_file() -> Result<(), String> {
    fn answers() -> Result<(Vec<String>, bool), String> {
        let dir = migrations("personal_anonymizer_drift");
        let io = |error: std::io::Error| error.to_string();

        let original = build(vec![keyed(
            table("person"),
            vec![
                subject_id("id"),
                TableColumn::new(
                    "name",
                    ColumnType::Text
                        .def()
                        .nullable()
                        .personal(personal_cat("contact", Erase::Null), Link::Row),
                ),
            ],
        )]);
        let changed = build(vec![keyed(
            table("person"),
            vec![
                subject_id("id"),
                TableColumn::new(
                    "name",
                    ColumnType::Text.def().nullable().personal(
                        personal_cat("contact", Erase::Null)
                            .with_anon("MASKED WITH FUNCTION anon.fake_first_name()"),
                        Link::Row,
                    ),
                ),
            ],
        )]);

        let mut results = vec![checked(&original, &dir)];
        MigrationFile::new("m20260101_000000_schema", ["SELECT 1"])
            .freeze(&dir)
            .map_err(io)?;
        original
            .migration_file("m20260101_000001_personal_data")
            .freeze(&dir)
            .map_err(io)?;
        results.push(checked(&original, &dir));
        original
            .anonymizer_file("m20260101_000002_personal_data_anon")
            .freeze(&dir)
            .map_err(io)?;
        results.push(checked(&original, &dir));
        let layer_still_frozen = original.check_frozen(&dir).is_ok();
        results.push(checked(&changed, &dir));
        changed
            .anonymizer_file("m20260101_000003_personal_data_anon")
            .freeze(&dir)
            .map_err(io)?;
        results.push(checked(&changed, &dir));
        results.push(checked(&original, &dir));
        let last = dir.join("m20260101_000003_personal_data_anon.sql");
        let edited = std::fs::read_to_string(&last)
            .map_err(io)?
            .replace("fake_first_name", "fake_last_name");
        std::fs::write(&last, edited).map_err(io)?;
        results.push(checked(&changed, &dir));
        std::fs::remove_dir_all(&dir).map_err(io)?;
        results.push(checked(&original, &dir));

        Ok((results, layer_still_frozen))
    }
    fn holds_the_last(outcome: Result<(Vec<String>, bool), String>) -> Result<(), String> {
        let (results, layer_still_frozen) = outcome?;
        same(
            "check_frozen ignores the anonymizer file beside the layer file",
            layer_still_frozen,
            true,
        )?;
        same(
            "the anonymizer drift test's answers",
            results,
            vec![
                "drift None none current".to_owned(),
                "drift None none current".to_owned(),
                "frozen".to_owned(),
                "drift Some(\"m20260101_000002_personal_data_anon.sql\") other current".to_owned(),
                "frozen".to_owned(),
                "drift Some(\"m20260101_000003_personal_data_anon.sql\") other current".to_owned(),
                "drift Some(\"m20260101_000003_personal_data_anon.sql\") same current".to_owned(),
                "unreadable".to_owned(),
            ],
        )
    }
    holds_the_last(answers())
}
