//! The compile errors a personal-data declaration that cannot mean anything
//! is, and the run-time refusals of the same tables described as data.
//!
//! Each fixture in `tests/personal-fail/` is paired with the `.stderr`
//! trybuild holds it to. A refusal reading one declaration from another, a
//! field's category from its model or a category's scheme, is a `const` the
//! compiler evaluates, panicking with pgorm's message; a key missing or
//! written in a form no declaration takes is the derive's own error at the
//! key. The fixtures' tables, built as the program runs, are refused in the
//! words the snapshots hold.

use pgorm::{
    ColumnTypeExt, TableColumn, TableShape,
    personal::{
        ActivityDef, CategoryDef, ClassificationDef, Erase, Gate, HoldDef, Link, Period,
        RecipientDef, RecipientKind, Retain, SubjectDef,
    },
    pgorm_query::ColumnType,
};

use crate::personal_declare_tests::{refusals, same, table};

fn snapshot_messages() -> String {
    let mut text = String::new();
    for entry in std::fs::read_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/personal-fail"))
        .expect("the fixtures")
    {
        let path = entry.expect("a fixture").path();
        if path.extension().is_some_and(|ext| ext == "stderr") {
            text.push_str(&std::fs::read_to_string(&path).expect("a snapshot"));
        }
    }
    text
}

/// The categories `pgorm::tests_cfg::personal` declares, as
/// data.
fn fixture(name: &str) -> CategoryDef {
    let teaching = || ActivityDef::new("teaching", ["teaching"], Gate::None, Vec::<String>::new());
    let personal = |retain, erase| CategoryDef::personal(name, [teaching()], retain, erase);
    match name {
        "nulled" => personal(Retain::UntilErasure, Erase::Null),
        "deleted" => personal(Retain::UntilErasure, Erase::DeleteRow),
        "replaced" => personal(Retain::UntilErasure, Erase::Replace("[erased]".into())),
        "zeroed" => personal(Retain::UntilErasure, Erase::Replace(0i64.into())),
        "pseudonymised" => personal(Retain::UntilErasure, Erase::Pseudonymise),
        "timed" => personal(
            Retain::For {
                period: Period::Years(6),
                from: None,
            },
            Erase::Null,
        )
        .with_hold(HoldDef::new("tax_records")),
        "dated" => personal(
            Retain::For {
                period: Period::Years(6),
                from: Some("created_at".to_owned()),
            },
            Erase::Null,
        ),
        _ => CategoryDef::classified(name, Retain::UntilDeleted, Erase::DeleteRow),
    }
}

fn subject_column(name: &str, subject: &str, nullable: bool) -> TableColumn {
    let def = ColumnType::BigInteger
        .def()
        .subject(SubjectDef::new(subject, ColumnType::BigInteger));
    TableColumn::new(name, if nullable { def.nullable() } else { def })
}

fn personal_column(name: &str, def: pgorm::ColumnDef, category: &str, link: Link) -> TableColumn {
    TableColumn::new(name, def.personal(fixture(category), link))
}

/// The tables of `tests/personal-fail/`, as a program running would describe
/// them, each refused for what its fixture is.
fn fixture_shapes() -> Vec<(TableShape, usize)> {
    let text = || ColumnType::Text.def();
    let shape = |name: &str, columns: Vec<TableColumn>| {
        TableShape::new(table(name), columns).expect("a fixture's shape")
    };
    let all = |links: &[&str]| Link::All(links.iter().map(|link| (*link).to_owned()).collect());
    vec![
        (
            shape(
                "unlinked",
                vec![personal_column(
                    "body",
                    text().nullable(),
                    "nulled",
                    Link::Row,
                )],
            ),
            1,
        ),
        (
            shape(
                "message",
                vec![
                    subject_column("sender_id", "student", false),
                    subject_column("teacher_id", "teacher", true),
                    TableColumn::new("sent_at", ColumnType::BigInteger.def()),
                    personal_column("body", text().nullable(), "nulled", Link::Row),
                    personal_column(
                        "subject",
                        text().nullable(),
                        "nulled",
                        Link::Column("sent_at".to_owned()),
                    ),
                    personal_column(
                        "one",
                        text().nullable(),
                        "nulled",
                        Link::Any(vec![Link::Column("sender_id".to_owned())]),
                    ),
                    personal_column(
                        "twice",
                        text().nullable(),
                        "nulled",
                        all(&["teacher_id", "teacher_id"]),
                    ),
                ],
            ),
            4,
        ),
        (
            shape(
                "joint",
                vec![
                    TableColumn::new(
                        "student_id",
                        ColumnType::BigInteger
                            .def()
                            .subject(SubjectDef::new("student", ColumnType::BigInteger))
                            .personal(fixture("deleted"), Link::Row),
                    ),
                    subject_column("teacher_id", "teacher", true),
                    TableColumn::new(
                        "other_teacher_id",
                        ColumnType::BigInteger
                            .def()
                            .nullable()
                            .subject(SubjectDef::new("teacher", ColumnType::BigInteger))
                            .personal(fixture("deleted"), Link::Row),
                    ),
                    personal_column(
                        "not_nullable",
                        text().nullable(),
                        "nulled",
                        all(&["student_id", "teacher_id"]),
                    ),
                    personal_column(
                        "not_personal",
                        text().nullable(),
                        "nulled",
                        all(&["teacher_id", "other_teacher_id"]),
                    ),
                    personal_column(
                        "not_nulled",
                        text().nullable(),
                        "nulled",
                        all(&["other_teacher_id", "teacher_id"]),
                    ),
                    TableColumn::new(
                        "teacher_two_id",
                        ColumnType::BigInteger
                            .def()
                            .nullable()
                            .subject(SubjectDef::new("teacher", ColumnType::BigInteger))
                            .personal(fixture("deleted"), Link::Column("student_id".to_owned())),
                    ),
                ],
            ),
            4,
        ),
        (
            shape(
                "profile",
                vec![
                    personal_column("id", ColumnType::Integer.def(), "replaced", Link::Row),
                    subject_column("student_id", "student", false),
                    personal_column("name", text(), "nulled", Link::Row),
                    personal_column("age", ColumnType::Integer.def(), "replaced", Link::Row),
                    personal_column("handle", text().unique(), "replaced", Link::Row),
                    personal_column(
                        "badge",
                        ColumnType::BigInteger.def(),
                        "pseudonymised",
                        Link::Row,
                    ),
                    personal_column(
                        "serial",
                        ColumnType::BigInteger.def().identity(),
                        "zeroed",
                        Link::Row,
                    ),
                    personal_column("signature", text().immutable(), "replaced", Link::Row),
                    personal_column(
                        "tenant",
                        ColumnType::BigInteger.def().immutable(),
                        "zeroed",
                        Link::Row,
                    ),
                ],
            )
            .with_primary_key(&["id"])
            .expect("a key"),
            8,
        ),
        (
            shape(
                "enrolment",
                vec![
                    TableColumn::new(
                        "student_id",
                        ColumnType::BigInteger
                            .def()
                            .subject(SubjectDef::new("student", ColumnType::BigInteger))
                            .personal(fixture("zeroed"), Link::Row),
                    ),
                    TableColumn::new(
                        "teacher_id",
                        ColumnType::BigInteger
                            .def()
                            .subject(SubjectDef::new("teacher", ColumnType::BigInteger))
                            .classified(fixture("token")),
                    ),
                ],
            ),
            2,
        ),
        (
            shape(
                "invoice",
                vec![
                    subject_column("student_id", "student", false),
                    personal_column("number", text().nullable(), "timed", Link::Row),
                    personal_column(
                        "total",
                        ColumnType::BigInteger.def().nullable(),
                        "dated",
                        Link::Row,
                    ),
                ],
            ),
            2,
        ),
        (
            shape(
                "receipt",
                vec![
                    subject_column("student_id", "student", false),
                    TableColumn::new("created_at", text()),
                    personal_column(
                        "total",
                        ColumnType::BigInteger.def().nullable(),
                        "dated",
                        Link::Row,
                    ),
                ],
            ),
            1,
        ),
        (
            shape(
                "contract",
                vec![
                    subject_column("student_id", "student", false),
                    TableColumn::new("ended_on", text().nullable().retain_from()),
                    TableColumn::new(
                        "closed_at",
                        ColumnType::TimestampWithTimeZone
                            .def()
                            .nullable()
                            .retain_from(),
                    ),
                    personal_column("terms", text().nullable(), "timed", Link::Row),
                ],
            ),
            2,
        ),
        (
            shape(
                "login",
                vec![
                    subject_column("student_id", "student", false),
                    TableColumn::new("token", text().classified(fixture("token"))),
                    personal_column("address", text().nullable(), "nulled", Link::Row),
                ],
            )
            .no_personal_data(),
            1,
        ),
        (
            shape(
                "declarations",
                vec![
                    TableColumn::new(
                        "long_id",
                        ColumnType::BigInteger.def().subject(SubjectDef::new(
                            "a_subject_whose_name_runs_past_the_fifty_two_bytes_pgorm_takes",
                            ColumnType::BigInteger,
                        )),
                    ),
                    TableColumn::new(
                        "student_id",
                        ColumnType::BigInteger.def().subject(
                            SubjectDef::new("Student", ColumnType::BigInteger).with_layer(""),
                        ),
                    ),
                    TableColumn::new(
                        "untimed",
                        text().nullable().personal(
                            CategoryDef::personal(
                                "untimed",
                                [ActivityDef::new(
                                    "profiling",
                                    Vec::<String>::new(),
                                    Gate::OptOut,
                                    Vec::<String>::new(),
                                )
                                .with_recipient(RecipientDef::new(
                                    "hosting",
                                    RecipientKind::Processor,
                                    ["AU", "ZZ"],
                                ))
                                .with_recipient(RecipientDef::new(
                                    "Mailer",
                                    RecipientKind::ThirdParty,
                                    Vec::<String>::new(),
                                ))],
                                Retain::UntilErasure,
                                Erase::Null,
                            )
                            .with_hold(HoldDef::new("tax-records")),
                            Link::Column("long_id".to_owned()),
                        ),
                    ),
                    TableColumn::new("created_at", ColumnType::TimestampWithTimeZone.def()),
                    TableColumn::new(
                        "instant",
                        text().nullable().personal(
                            CategoryDef::personal(
                                "instant",
                                [ActivityDef::new(
                                    "profiling",
                                    Vec::<String>::new(),
                                    Gate::OptOut,
                                    Vec::<String>::new(),
                                )],
                                Retain::For {
                                    period: Period::Years(0),
                                    from: Some("created_at".to_owned()),
                                },
                                Erase::Null,
                            ),
                            Link::Column("long_id".to_owned()),
                        ),
                    ),
                    TableColumn::new(
                        "unprocessed",
                        text().nullable().personal(
                            CategoryDef::personal(
                                "unprocessed",
                                [],
                                Retain::UntilErasure,
                                Erase::Null,
                            ),
                            Link::Column("long_id".to_owned()),
                        ),
                    ),
                    TableColumn::new(
                        "card",
                        text().nullable().classified(
                            CategoryDef::classified(
                                "card number",
                                Retain::UntilDeleted,
                                Erase::Null,
                            )
                            .with_level(
                                ClassificationDef::new("Sensitivity")
                                    .with_level("public data", "Public")
                                    .level_at(0)
                                    .expect("a level"),
                            ),
                        ),
                    ),
                ],
            ),
            14,
        ),
    ]
}

// [spec:pgorm:req:personal.checks/test]    each refusal of the list, worded by pgorm and naming the model, the column and the category, does not compile, every snapshot of `tests/personal-fail/` holding it: a key naming no category or the wrong kind of one, an `of` naming no subject column or an unrelated `via`, a row of no or several subject columns, `any` and `all` of too few links or one twice, a `via` in an `all`, an `all` link not nullable, not personal or not erasing to `NULL`, a `null` column not nullable, a `replace` unique or not converting, a `pseudonymise` column not text, a key on an ignored, generated, immutable, scope or key column, a subject column replacing or classified, a category twice on a field, a missing activity's, recipient's or category's key, a country no country holds, a hold with no period, a level that is no variant of a scheme, and names pgorm would not take; and the fixtures' tables built as data are refused in the snapshots' words
// [spec:pgorm:req:personal.retention-clock/test]    a timed category's field with no clock, a category naming no `from` included, a `retain_from` that is no date or timestamp, and two `retain_from` fields do not compile, nor pass as data
// [spec:pgorm:req:personal.no-personal-data/test]    `no_personal_data` beside a personal field does not compile, nor passes as data
// [spec:pgorm:def:personal.as-data/test]    a shape is refused at run time in the words a compile-time snapshot holds for the same declaration
// [spec:pgorm:def:personal.inventory/test]    a scoped entity added to an inventory whose context does not hold its scopes does not compile, refused in the entity's own words
// [spec:pgorm:req:personal.calls-for/test]    a call taking no context on an inventory under a context of scopes does not compile, refused in pgorm's words naming the scopes, a derived context's each, and pointing to the `_for` forms; and a `_for` call given a context not holding each of the inventory's scopes does not compile, naming both contexts
// [spec:pgorm:req:personal.choices/test]    `opt_out`, `opt_in` and `choice(..)`'s forms taking no context on a scoped inventory, `_for` forms under an incomplete context, and choice calls on a read-only connection do not compile
// [spec:pgorm:req:personal.gated/test]    plain statement forms and `_for` forms under a context holding no activity do not compile on a gated entity (gated by `opt_in`, `opt_out`, `derived` + `opt_in`, or `#[pgorm(gated)]`), refused in the entity's exact spec words, and `#[derive(ScopeContext)]` refuses two `#[pgorm(activity)]` fields or a non-`Activity` field
// [spec:pgorm:req:personal.purpose/test]    whole-model reads (`find_for`, `graph_for`, `paginate`, `cursor_by`), `PartialModel`s selecting a disallowed personal field, and `ActiveModel` `insert_for`/`update_for` and `exec_returning_model(s)` do not compile when a field's category does not serve the activity, naming the field, its category, and the activity
// [spec:pgorm:req:personal.restriction/test]    `restrict`, `unrestrict` and `choice(..).restrict` taking no context on a scoped inventory, `_for` forms under an incomplete context, and restriction calls on a read-only connection do not compile
// [spec:pgorm:req:personal.key/test]    a `PseudonymKey` has no `Display`, `Deref` or `Serialize`
#[test]
fn personal_compile_fail_tests() -> Result<(), String> {
    struct Compiled {
        snapshots: String,
        tables: Vec<(String, Vec<String>, usize)>,
    }
    fn compiled() -> Compiled {
        trybuild::TestCases::new().compile_fail("tests/personal-fail/*.rs");
        Compiled {
            snapshots: snapshot_messages(),
            tables: fixture_shapes()
                .iter()
                .map(|(shape, count)| (format!("{shape:?}"), refusals(shape), *count))
                .collect(),
        }
    }
    fn in_the_snapshots_words(Compiled { snapshots, tables }: Compiled) -> Result<(), String> {
        for (shape, refused, count) in tables {
            same(&format!("how many refusals {shape}"), refused.len(), count)?;
            if let Some(refusal) = refused
                .iter()
                .find(|refusal| !snapshots.contains(&format!("evaluation panicked: {refusal}\n")))
            {
                return Err(format!("no compile-time snapshot holds {refusal:?}"));
            }
        }
        Ok(())
    }
    in_the_snapshots_words(compiled())
}
