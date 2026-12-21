#![cfg(feature = "with-json")]
//! An inventory of a program's entities and tables described as data: what
//! it collects of the declarations its columns reach and the choices it is
//! given, what `build()` refuses before anything is generated or sent, and
//! the gaps `completeness()` lists.

use pgorm::{
    ColumnPairs, ColumnTypeExt, Error, RelationDef, TableColumn, TableShape,
    personal::{
        ActivityDef, CategoryDef, Classification, ClassificationDef, Declaration, Erase,
        FunctionSecurity, Gap, Gate, Hold, HoldDef, Inventory, InventoryBuilder, Link, Period,
        PersonalError, Regime, RegimeFacts, Regimes, Retain, SubjectDef,
    },
    pgorm_query::{ColumnType, ForeignKeyAction, Name, StringLen},
    tests_cfg::scoped::{self, CompanyId, Member},
};

use crate::personal_declare_tests::{same, table};

mod privacy {
    use pgorm::ValueType;
    use pgorm::personal::*;

    #[derive(Clone, Copy, Debug, PartialEq, Eq, ValueType, Subject)]
    #[pgorm(subject(name = "educator", label = "Educators"))]
    pub struct EducatorId(pub i64);

    #[derive(Clone, Copy, Debug, PartialEq, Eq, ValueType, Subject)]
    #[pgorm(subject(name = "student"))]
    pub struct StudentId(pub i64);

    #[derive(Recipient)]
    #[pgorm(kind = Processor, countries = ["AU"])]
    pub struct Hosting;

    #[derive(Activity)]
    #[pgorm(
        purposes = ["teaching"],
        recipients = (Hosting,),
        gate = none,
        automated_decisions = [],
    )]
    pub struct Teaching;

    #[derive(Hold)]
    #[pgorm(label = "Tax records")]
    pub struct TaxRecords;

    #[derive(Hold)]
    pub struct ConsentRecords;

    #[derive(Clone, Copy, Debug, Classification)]
    #[pgorm(name = "sensitivity")]
    pub enum Level {
        Internal,
        Restricted,
    }

    #[derive(PersonalData)]
    #[pgorm(
        activity = Teaching,
        retain = until_erasure,
        erase = delete_row,
        level = Level::Restricted,
    )]
    pub struct CvAnswer;

    #[derive(PersonalData)]
    #[pgorm(activity = Teaching, retain = until_erasure, erase = null, level = Level::Internal)]
    pub struct Contact;

    #[derive(PersonalData)]
    #[pgorm(
        activity = Teaching,
        retain(for = years(6), from = created_at),
        erase = null,
        hold = TaxRecords,
        level = Level::Restricted,
    )]
    pub struct Invoice;
}

mod educator {
    use pgorm::entity::prelude::*;

    #[derive(Clone, PartialEq, Entity)]
    #[pgorm(table_name = "educator")]
    pub struct Model {
        #[pgorm(primary_key, auto_increment = false)]
        pub id: super::privacy::EducatorId,
        #[pgorm(personal = super::privacy::Contact)]
        pub email: Option<String>,
    }

    #[derive(Copy, Clone, Debug, Relation)]
    pub enum Relation {}
}

mod cv_answer {
    use pgorm::entity::prelude::*;

    #[derive(Clone, PartialEq, Entity)]
    #[pgorm(table_name = "cv_answer")]
    pub struct Model {
        #[pgorm(primary_key)]
        pub id: i32,
        pub educator_id: super::privacy::EducatorId,
        #[pgorm(personal = super::privacy::CvAnswer)]
        pub qualifications: String,
    }

    #[derive(Copy, Clone, Debug, Relation)]
    pub enum Relation {
        #[pgorm(
            belongs_to = super::educator::Entity,
            from = Column::EducatorId,
            to = super::educator::Column::Id,
            on_delete = ForeignKeyAction::Cascade,
        )]
        Educator,
    }
}

mod enrolment {
    use pgorm::entity::prelude::*;

    #[derive(Clone, Debug, PartialEq, Entity)]
    #[pgorm(table_name = "enrolment", no_personal_data)]
    pub struct Model {
        #[pgorm(primary_key)]
        pub id: i32,
        pub educator_id: super::privacy::EducatorId,
        pub student_id: super::privacy::StudentId,
    }

    #[derive(Copy, Clone, Debug, Relation)]
    pub enum Relation {
        #[pgorm(
            belongs_to = super::educator::Entity,
            from = Column::EducatorId,
            to = super::educator::Column::Id,
            on_delete = ForeignKeyAction::Cascade,
        )]
        Educator,
    }
}

fn educator() -> SubjectDef {
    SubjectDef::new("educator", ColumnType::BigInteger)
}

fn student() -> SubjectDef {
    SubjectDef::new("student", ColumnType::BigInteger)
}

fn teaching() -> ActivityDef {
    ActivityDef::new("teaching", ["teaching"], Gate::None, Vec::<String>::new())
}

fn nulled(name: &str) -> CategoryDef {
    CategoryDef::personal(name, [teaching()], Retain::UntilErasure, Erase::Null)
}

fn deleted(name: &str) -> CategoryDef {
    CategoryDef::personal(name, [teaching()], Retain::UntilErasure, Erase::DeleteRow)
}

/// A category kept six years from its row's `created_at`, erased by
/// `erase`.
fn timed(name: &str, erase: Erase) -> CategoryDef {
    let retain = Retain::For {
        period: Period::Years(6),
        from: Some("created_at".to_owned()),
    };
    CategoryDef::personal(name, [teaching()], retain, erase)
}

fn id() -> TableColumn {
    TableColumn::new("id", ColumnType::Integer.def())
}

fn reference(name: &str) -> TableColumn {
    TableColumn::new(name, ColumnType::Integer.def())
}

fn subject_column(name: &str, subject: SubjectDef) -> TableColumn {
    TableColumn::new(name, ColumnType::BigInteger.def().subject(subject))
}

fn created_at() -> TableColumn {
    TableColumn::new("created_at", ColumnType::Timestamp.def())
}

/// A nullable text column, personal in `category`, linked to its row's one
/// subject column.
fn personal(name: &str, category: CategoryDef) -> TableColumn {
    TableColumn::new(
        name,
        ColumnType::Text
            .def()
            .nullable()
            .personal(category, Link::Row),
    )
}

fn keyed(name: &str, columns: Vec<TableColumn>, key: &str) -> TableShape {
    TableShape::new(table(name), columns)
        .and_then(|shape| shape.with_primary_key(&[key]))
        .expect("a shape")
}

fn shape(name: &str, columns: Vec<TableColumn>) -> TableShape {
    keyed(name, columns, "id")
}

/// The table, given the belongs-to relation `label` from its `from` column
/// to `to`'s `id`, deleting as `on_delete` says.
fn related(
    shape: TableShape,
    label: &str,
    from: &str,
    to: &str,
    on_delete: Option<ForeignKeyAction>,
) -> TableShape {
    let mut relation = RelationDef::belongs_to(
        shape.table().clone(),
        table(to),
        ColumnPairs::new(Name::runtime(from), Name::runtime("id")),
    );
    relation.on_delete = on_delete;
    shape.with_relation(label, relation).expect("a relation")
}

/// `contact`: an educator's email, erased to `NULL`.
fn contact() -> TableShape {
    shape(
        "contact",
        vec![
            id(),
            subject_column("educator_id", educator()),
            personal("email", nulled("contact")),
        ],
    )
}

/// `educator`: an educator's home table, its key their identifier, holding
/// a field of `category`.
fn educator_home(category: CategoryDef) -> TableShape {
    keyed(
        "educator",
        vec![subject_column("id", educator()), personal("name", category)],
        "id",
    )
}

/// `builder` given its function security and evidence retention.
fn chosen<R: Regimes, Cx: pgorm::ScopeContext>(
    builder: InventoryBuilder<R, Cx>,
) -> InventoryBuilder<R, Cx> {
    builder
        .functions(FunctionSecurity::Invoker)
        .evidence(Period::Years(3), HoldDef::new("consent_records"))
}

/// What `build()` refuses of `builder`, nothing where it builds.
fn refused<R: Regimes, Cx: pgorm::ScopeContext>(builder: InventoryBuilder<R, Cx>) -> Vec<String> {
    match builder.build() {
        Ok(_) => Vec::new(),
        Err(Error::Personal(PersonalError::Declaration(refusals))) => refusals,
        Err(other) => vec![other.to_string()],
    }
}

fn names<T>(items: &[T], name: fn(&T) -> &str) -> Vec<String> {
    items.iter().map(|item| name(item).to_owned()).collect()
}

fn owned(texts: &[&str]) -> Vec<String> {
    texts.iter().map(|text| (*text).to_owned()).collect()
}

// [spec:pgorm:def:personal.inventory/test]    `Inventory::new()` lists entities and shapes, collects each subject, category, activity, recipient, hold and scheme their columns reach once, by name, finds a subject's home table and the layer, and keeps the function security, the evidence's retention and hold, the pgcrypto schema, `public` by default, restriction and the access record's role
// [spec:pgorm:req:personal.completeness/test]    an inventory whose every table linking a subject holds a personal field or says `no_personal_data`, whose relations into a home table are of the subject's type and whose categories are all levelled has no gap
#[test]
fn an_inventory_collects_what_its_tables_declare() -> Result<(), String> {
    struct Built {
        tables: Vec<String>,
        declared: Vec<Vec<String>>,
        scheme: Option<(String, Vec<String>)>,
        levels: Vec<Option<String>>,
        homes: Vec<Option<String>>,
        layer: String,
        choices: Vec<String>,
        default_pgcrypto: String,
        gaps: Vec<Gap>,
    }
    fn built() -> Built {
        let invoice = keyed(
            "invoice",
            vec![
                id(),
                subject_column(
                    "educator_id",
                    <privacy::EducatorId as pgorm::personal::Subject>::def(),
                ),
                created_at(),
                personal(
                    "amount",
                    <privacy::Invoice as pgorm::personal::DataCategory>::def(),
                ),
            ],
            "id",
        );
        let inventory: Inventory = Inventory::new()
            .entity::<educator::Entity>()
            .entity::<cv_answer::Entity>()
            .entity::<enrolment::Entity>()
            .shape(related(
                invoice,
                "Educator",
                "educator_id",
                "educator",
                Some(ForeignKeyAction::Cascade),
            ))
            .functions(FunctionSecurity::Definer)
            .evidence(Period::Years(6), <privacy::ConsentRecords as Hold>::def())
            .pgcrypto_schema("extensions")
            .access_record("pgorm_audit")
            .build()
            .expect("the inventory builds");
        let unchosen: Inventory = chosen(Inventory::new())
            .build()
            .expect("an empty inventory builds");
        Built {
            tables: inventory
                .tables()
                .iter()
                .map(|shape| shape.table().table().to_string())
                .collect(),
            declared: vec![
                names(inventory.subjects(), SubjectDef::name),
                names(inventory.categories(), CategoryDef::name),
                names(inventory.activities(), ActivityDef::name),
                names(
                    inventory.declared_recipients(),
                    pgorm::personal::RecipientDef::name,
                ),
                names(inventory.holds(), HoldDef::name),
            ],
            scheme: inventory.scheme().map(|scheme| {
                let levels = scheme.levels().iter().map(|level| level.name().to_owned());
                (scheme.name().to_owned(), levels.collect())
            }),
            levels: [privacy::Level::Internal, privacy::Level::Restricted]
                .iter()
                .map(|level| level.level().map(|level| level.name().to_owned()))
                .collect(),
            homes: ["educator", "student"]
                .iter()
                .map(|subject| {
                    inventory
                        .home_table(subject)
                        .map(|home| home.table().table().to_string())
                })
                .collect(),
            layer: inventory.layer().to_owned(),
            choices: vec![
                format!("{:?}", inventory.function_security()),
                format!("{:?}", inventory.evidence().retain()),
                inventory.evidence().hold().name().to_owned(),
                inventory.pgcrypto_schema().to_owned(),
                format!("{}", inventory.is_restrictable()),
                format!("{:?}", inventory.access_record()),
                format!("{:?}", inventory.context_scopes()),
            ],
            default_pgcrypto: unchosen.pgcrypto_schema().to_owned(),
            gaps: inventory.completeness(),
        }
    }
    fn as_declared(
        Built {
            tables,
            declared,
            scheme,
            levels,
            homes,
            layer,
            choices,
            default_pgcrypto,
            gaps,
        }: Built,
    ) -> Result<(), String> {
        same(
            "the tables",
            tables,
            owned(&["educator", "cv_answer", "enrolment", "invoice"]),
        )?;
        same(
            "the declarations",
            declared,
            vec![
                owned(&["educator", "student"]),
                owned(&["contact", "cv_answer", "invoice"]),
                owned(&["teaching"]),
                owned(&["hosting"]),
                owned(&["consent_records", "tax_records"]),
            ],
        )?;
        same(
            "the scheme",
            scheme,
            Some(("sensitivity".to_owned(), owned(&["internal", "restricted"]))),
        )?;
        same(
            "the derive's levels",
            levels,
            vec![Some("internal".to_owned()), Some("restricted".to_owned())],
        )?;
        same(
            "the home tables",
            homes,
            vec![Some("educator".to_owned()), None],
        )?;
        same("the layer", layer, "pgorm_personal".to_owned())?;
        same(
            "the choices",
            choices,
            owned(&[
                "Definer",
                "Years(6)",
                "consent_records",
                "extensions",
                "false",
                "Some(\"pgorm_audit\")",
                "[]",
            ]),
        )?;
        same(
            "pgcrypto's default schema",
            default_pgcrypto,
            "public".to_owned(),
        )?;
        same("the gaps", gaps, Vec::new())
    }
    as_declared(built())
}

/// A regime refusing every inventory, for `build()` to give its refusal.
struct Refusing;

impl Regime for Refusing {
    const NAME: &'static str = "refusing";

    fn refusals(_: Declaration<'_>, _: &str) -> Vec<String> {
        Vec::new()
    }

    fn check<R: Regimes, Cx: pgorm::ScopeContext>(inventory: &Inventory<R, Cx>) -> Vec<String> {
        vec![format!(
            "refusing: an inventory of {} tables",
            inventory.tables().len()
        )]
    }
}

// [spec:pgorm:def:personal.inventory/test]    `build()` refuses with `Error::Personal(PersonalError::Declaration)` naming each refusal: no function security or evidence retention, evidence kept for no time, a table added twice, two subjects or categories of one name, subjects of two layers, categories levelled by two schemes, a subject with two home tables, a scope the context lacks, a `via` to a table the inventory lacks, linking two subjects or reached by two relations, a pseudonymised column shorter than a pseudonym, a held category beside one deleting the row, a cycle among deleting tables, `Restrict`, `NoAction` or unset `on_delete` into one, a held link losing the exemption, an ungated table under `restrictable()`, a shape's own refusal and a regime's
#[test]
fn build_refuses_what_could_not_run_safely() -> Result<(), String> {
    struct Case {
        what: &'static str,
        refused: Vec<String>,
        expected: Vec<&'static str>,
    }
    fn cases() -> Vec<Case> {
        let sensitivity = ClassificationDef::new("sensitivity").with_level("internal", "Internal");
        let tier = ClassificationDef::new("tier").with_level("gold", "Gold");
        let level = |scheme: &ClassificationDef, name: &str| scheme.level(name).expect("a level");
        let summary = |link: Link, relations: &[&str]| {
            let mut summary = shape(
                "summary",
                vec![
                    id(),
                    reference("educator_ref"),
                    reference("mentor_ref"),
                    TableColumn::new(
                        "note",
                        ColumnType::Text
                            .def()
                            .nullable()
                            .personal(nulled("note"), link),
                    ),
                ],
            );
            for (label, from) in relations.iter().zip(["educator_ref", "mentor_ref"]) {
                let to = match *label {
                    "Pairing" => "pairing",
                    _ => "educator",
                };
                summary = related(summary, label, from, to, Some(ForeignKeyAction::Cascade));
            }
            summary
        };
        let pairing = shape(
            "pairing",
            vec![
                id(),
                subject_column("educator_id", educator()),
                subject_column("student_id", student()),
            ],
        )
        .no_personal_data();
        let cv_answer = |category: CategoryDef, on_delete| {
            related(
                shape(
                    "cv_answer",
                    vec![
                        id(),
                        subject_column("educator_id", educator()),
                        created_at(),
                        personal("qualifications", category),
                    ],
                ),
                "Educator",
                "educator_id",
                "educator",
                on_delete,
            )
        };
        let looped = |name: &str, other: &str| {
            related(
                shape(
                    name,
                    vec![
                        id(),
                        subject_column("educator_id", educator()),
                        reference("other_id"),
                        personal("body", deleted("post")),
                    ],
                ),
                "Other",
                "other_id",
                other,
                Some(ForeignKeyAction::Cascade),
            )
        };
        let review = |to: &str, on_delete| {
            related(
                shape("review", vec![id(), reference("answer_ref")]),
                "Answer",
                "answer_ref",
                to,
                on_delete,
            )
        };
        vec![
            Case {
                what: "no choices",
                refused: refused(Inventory::<()>::new()),
                expected: vec![
                    "the inventory names no function security: `functions(FunctionSecurity::Definer)` or `functions(FunctionSecurity::Invoker)` decides who the database lets its functions reach",
                    "the inventory names no evidence retention: `evidence(period, hold)` names how long its choices and disclosure records are kept and the hold they are kept past an erasure for",
                ],
            },
            Case {
                what: "evidence kept for no time",
                refused: refused(
                    Inventory::<()>::new()
                        .functions(FunctionSecurity::Definer)
                        .evidence(Period::Days(0), HoldDef::new("consent_records")),
                ),
                expected: vec![
                    "the inventory keeps its evidence for a period of 0: a period is `days(n)`, `months(n)` or `years(n)` with `n` positive",
                ],
            },
            Case {
                what: "a table twice",
                refused: refused(chosen(
                    Inventory::<()>::new().shape(contact()).shape(contact()),
                )),
                expected: vec!["the table `contact` is added to the inventory twice"],
            },
            Case {
                what: "two subjects of one name",
                refused: refused(chosen(Inventory::<()>::new().shape(contact()).shape(
                    shape(
                        "review",
                        vec![
                            id(),
                            subject_column(
                                "educator_id",
                                SubjectDef::new("educator", ColumnType::Integer),
                            ),
                            personal("body", nulled("contact")),
                        ],
                    ),
                ))),
                expected: vec![
                    "the inventory holds two subjects named `educator`, declared differently: a name names one declaration",
                ],
            },
            Case {
                what: "two categories of one name",
                refused: refused(chosen(Inventory::<()>::new().shape(contact()).shape(
                    shape(
                        "review",
                        vec![
                            id(),
                            subject_column("educator_id", educator()),
                            personal("body", deleted("contact")),
                        ],
                    ),
                ))),
                expected: vec![
                    "the inventory holds two categories named `contact`, declared differently: a name names one declaration",
                ],
            },
            Case {
                what: "two layers",
                refused: refused(chosen(Inventory::<()>::new().shape(contact()).shape(
                    shape(
                        "note",
                        vec![
                            id(),
                            subject_column("student_id", student().with_layer("privacy")),
                            personal("body", nulled("note")),
                        ],
                    ),
                ))),
                expected: vec![
                    "the inventory's subjects live in more than one layer, `educator` in `pgorm_personal`, `student` in `privacy`: its layer is one schema",
                ],
            },
            Case {
                what: "two schemes",
                refused: refused(chosen(Inventory::<()>::new().shape(shape(
                    "contact",
                    vec![
                        id(),
                        subject_column("educator_id", educator()),
                        personal(
                            "email",
                            nulled("contact").with_level(level(&sensitivity, "internal")),
                        ),
                        personal("phone", nulled("phone").with_level(level(&tier, "gold"))),
                    ],
                )))),
                expected: vec![
                    "the inventory's categories are levelled by more than one classification scheme, `sensitivity` and `tier`: one scheme levels an inventory's data",
                ],
            },
            Case {
                what: "two home tables",
                refused: refused(chosen(
                    Inventory::<()>::new()
                        .shape(educator_home(nulled("contact")))
                        .shape(keyed(
                            "teacher",
                            vec![
                                subject_column("id", educator()),
                                personal("name", nulled("contact")),
                            ],
                            "id",
                        )),
                )),
                expected: vec![
                    "the subject `educator` has more than one home table, `educator` and `teacher`, each keyed by its identifier: a subject's home table holds the one row its erasure locks",
                ],
            },
            Case {
                what: "a scope the context lacks",
                refused: refused(chosen(
                    Inventory::<()>::new().shape(
                        shape("ledger", vec![id(), reference("company_id")])
                            .with_scope::<CompanyId>("company_id")
                            .expect("a scoped shape"),
                    ),
                )),
                expected: vec![
                    "`ledger` is scoped by `CompanyId`, which the inventory's context `NoContext` does not hold: the layer's functions are held to its context's scopes",
                ],
            },
            Case {
                what: "a scope written by hand",
                refused: refused(chosen(
                    Inventory::<(), Member>::new().entity::<scoped::message::Entity>(),
                )),
                expected: vec![
                    "`message` is scoped by `UserId`, a scope written by hand, whose condition is pgorm-query's and which no generated function can hold",
                ],
            },
            Case {
                what: "a `via` the inventory lacks",
                refused: refused(chosen(
                    Inventory::<()>::new()
                        .shape(summary(Link::Via(table("educator")), &["Educator"])),
                )),
                expected: vec![
                    "`summary.note` is linked `via` `educator`, which the inventory does not hold: the row a `via` reads is a row of the inventory's",
                ],
            },
            Case {
                what: "a `via` linking two subjects",
                refused: refused(chosen(
                    Inventory::<()>::new()
                        .shape(pairing)
                        .shape(summary(Link::Via(table("pairing")), &["Pairing"])),
                )),
                expected: vec![
                    "`summary.note` is linked `via` `pairing`, whose row links more than one subject: the row a `via` reads links exactly one subject, by its one subject column",
                ],
            },
            Case {
                what: "a `via` of two relations",
                refused: refused(chosen(
                    Inventory::<()>::new()
                        .shape(educator_home(nulled("contact")))
                        .shape(summary(
                            Link::Via(table("educator")),
                            &["Educator", "Mentor"],
                        )),
                )),
                expected: vec![
                    "`summary.note` is linked `via` `educator`, which `summary` references through more than one belongs-to relation: a `via` reads the one row its table's foreign key references",
                ],
            },
            Case {
                what: "a short pseudonym",
                refused: refused(chosen(Inventory::<()>::new().shape(shape(
                    "contact",
                    vec![
                        id(),
                        subject_column("educator_id", educator()),
                        TableColumn::new(
                            "email",
                            ColumnType::String(StringLen::N(40)).def().nullable().personal(
                                CategoryDef::personal(
                                    "handle",
                                    [teaching()],
                                    Retain::UntilErasure,
                                    Erase::Pseudonymise,
                                ),
                                Link::Row,
                            ),
                        ),
                    ],
                )))),
                expected: vec![
                    "`contact.email` is pseudonymised by `handle`, and its column is declared `varchar(40)`, shorter than a pseudonym's 74 characters",
                ],
            },
            Case {
                what: "a hold beside a deleting category",
                refused: refused(chosen(Inventory::<()>::new().shape(shape(
                    "invoice",
                    vec![
                        id(),
                        subject_column("educator_id", educator()),
                        created_at(),
                        personal(
                            "amount",
                            timed("invoice", Erase::Null).with_hold(HoldDef::new("tax_records")),
                        ),
                        personal("cv", deleted("cv_answer")),
                    ],
                )))),
                expected: vec![
                    "`invoice` holds `amount`, of the subject `educator`'s held category `invoice`, beside `cv`, whose category `cv_answer` deletes the row: erasing `educator` would delete the row `invoice`'s hold keeps",
                ],
            },
            Case {
                what: "a cycle",
                refused: refused(chosen(
                    Inventory::<()>::new()
                        .shape(looped("post", "draft"))
                        .shape(looped("draft", "post")),
                )),
                expected: vec![
                    "the tables `post` and `draft` reference each other in a cycle of belongs-to relations, and erasure, the sweep or a disposal deletes from each: no order deletes each table before every table it references",
                ],
            },
            Case {
                what: "a restricting relation",
                refused: refused(chosen(
                    Inventory::<()>::new()
                        .shape(shape(
                            "answer",
                            vec![
                                id(),
                                subject_column("educator_id", educator()),
                                personal("body", deleted("cv_answer")),
                            ],
                        ))
                        .shape(review("answer", Some(ForeignKeyAction::Restrict))),
                )),
                expected: vec![
                    "relation `Answer` of `review` references `answer`, which erasure deletes from, and its `on_delete` is `Restrict`: a row the deletion leaves would reference a row it deletes, so it is `Cascade`, `SetNull` or `SetDefault`",
                ],
            },
            Case {
                what: "an unset relation into a swept table",
                refused: refused(chosen(
                    Inventory::<()>::new()
                        .shape(shape(
                            "answer",
                            vec![
                                id(),
                                subject_column("educator_id", educator()),
                                created_at(),
                                personal("body", timed("session", Erase::DeleteRow)),
                            ],
                        ))
                        .shape(review("answer", None)),
                )),
                expected: vec![
                    "relation `Answer` of `review` references `answer`, which erasure or the sweep deletes from, and its `on_delete` is unset: a row the deletion leaves would reference a row it deletes, so it is `Cascade`, `SetNull` or `SetDefault`",
                ],
            },
            Case {
                what: "a relation erasure deletes first",
                refused: refused(chosen(
                    Inventory::<()>::new()
                        .shape(educator_home(deleted("profile")))
                        .shape(cv_answer(
                            deleted("cv_answer"),
                            Some(ForeignKeyAction::NoAction),
                        )),
                )),
                expected: vec![],
            },
            Case {
                what: "a held relation erasure does not delete first",
                refused: refused(chosen(
                    Inventory::<()>::new()
                        .shape(educator_home(deleted("profile")))
                        .shape(cv_answer(
                            timed("cv_answer", Erase::DeleteRow)
                                .with_hold(HoldDef::new("tax_records")),
                            Some(ForeignKeyAction::NoAction),
                        )),
                )),
                expected: vec![
                    "relation `Educator` of `cv_answer` references `educator`, which erasure deletes from, and its `on_delete` is `NoAction`: a row the deletion leaves would reference a row it deletes, so it is `Cascade`, `SetNull` or `SetDefault`",
                ],
            },
            Case {
                what: "an ungated table under restriction",
                refused: refused(chosen(
                    Inventory::<()>::new()
                        .restrictable()
                        .shape(contact())
                        .shape(
                            shape(
                                "review",
                                vec![
                                    id(),
                                    subject_column("educator_id", educator()),
                                    personal("body", nulled("review")),
                                ],
                            )
                            .gated(),
                        ),
                )),
                expected: vec![
                    "the inventory is `restrictable()`, and `contact` holds `email`, personal in `contact`, and is not gated: a restriction reaches every statement on a gated table, gated by its categories' activities or `#[pgorm(gated)]`",
                ],
            },
            Case {
                what: "a shape's own refusal",
                refused: refused(chosen(Inventory::<()>::new().shape(shape(
                    "contact",
                    vec![
                        id(),
                        subject_column("educator_id", educator()),
                        TableColumn::new(
                            "email",
                            ColumnType::Text.def().personal(nulled("contact"), Link::Row),
                        ),
                    ],
                )))),
                expected: vec![
                    "`contact.email` is personal in `contact`, which erases to `NULL`, and the column is not nullable: declare it `Option<..>` or `nullable`",
                ],
            },
            Case {
                what: "a regime's refusal",
                refused: refused(
                    Inventory::<(Refusing,)>::new()
                        .functions(FunctionSecurity::Invoker)
                        .evidence(
                            Period::Years(3),
                            HoldDef::new("consent_records")
                                .with_facts(RegimeFacts::new().with("refusing", "{}")),
                        ),
                ),
                expected: vec!["under the regime `refusing`: refusing: an inventory of 0 tables"],
            },
        ]
    }
    fn each_refused(cases: Vec<Case>) -> Result<(), String> {
        for Case {
            what,
            refused,
            expected,
        } in cases
        {
            same(what, refused, owned(&expected))?;
        }
        Ok(())
    }
    each_refused(cases())
}

// [spec:pgorm:def:personal.inventory/test]    the refusal is `Error::Personal`, displayed with every refusal it names
#[test]
fn a_refused_inventory_is_a_personal_error() -> Result<(), String> {
    struct Refused {
        error: Option<Error>,
    }
    fn built() -> Refused {
        Refused {
            error: Inventory::<()>::new()
                .shape(contact())
                .shape(contact())
                .build()
                .err(),
        }
    }
    fn refused_as_personal(Refused { error }: Refused) -> Result<(), String> {
        match error {
            Some(error @ Error::Personal(PersonalError::Declaration(_))) => same(
                "the message",
                error.to_string(),
                "Personal Data Error: the inventory names no function security: \
                 `functions(FunctionSecurity::Definer)` or `functions(FunctionSecurity::Invoker)` \
                 decides who the database lets its functions reach; the inventory names no \
                 evidence retention: `evidence(period, hold)` names how long its choices and \
                 disclosure records are kept and the hold they are kept past an erasure for; \
                 the table `contact` is added to the inventory twice"
                    .to_owned(),
            ),
            other => Err(format!("refused {other:?}")),
        }
    }
    refused_as_personal(built())
}

// [spec:pgorm:def:personal.inventory/test]    a scoped entity joins an inventory whose context holds its scopes, the context's scopes the inventory's, and a shape scoped by them is held to them as an entity is; and a restrictable inventory of gated tables builds
#[test]
fn a_context_holds_its_tables_scopes() -> Result<(), String> {
    struct Built {
        scopes: Vec<&'static str>,
        tables: Vec<Vec<String>>,
        restrictable: Vec<String>,
    }
    fn built() -> Built {
        let inventory: Inventory<(), Member> = chosen(Inventory::new())
            .entity::<scoped::note::Entity>()
            .shape(
                shape("ledger", vec![id(), reference("company_id")])
                    .with_scope::<CompanyId>("company_id")
                    .expect("a scoped shape"),
            )
            .build()
            .expect("the inventory builds");
        let gated = ActivityDef::new(
            "marketing",
            ["newsletters"],
            Gate::OptIn,
            Vec::<String>::new(),
        );
        let restrictable = refused(chosen(
            Inventory::<()>::new()
                .restrictable()
                .shape(contact().gated())
                .shape(shape(
                    "newsletter",
                    vec![
                        id(),
                        subject_column("educator_id", educator()),
                        personal(
                            "topic",
                            CategoryDef::personal(
                                "newsletter",
                                [gated],
                                Retain::UntilErasure,
                                Erase::Null,
                            ),
                        ),
                    ],
                )),
        ));
        Built {
            scopes: inventory
                .context_scopes()
                .iter()
                .map(|scope| scope.name())
                .collect(),
            tables: inventory
                .tables()
                .iter()
                .map(|shape| {
                    shape
                        .scopes()
                        .iter()
                        .map(|scope| format!("{} {:?}", scope.scope().name(), scope.column_name()))
                        .collect()
                })
                .collect(),
            restrictable,
        }
    }
    fn held(
        Built {
            scopes,
            tables,
            restrictable,
        }: Built,
    ) -> Result<(), String> {
        same("the context's scopes", scopes, vec!["CompanyId", "UserId"])?;
        same(
            "the tables' scopes",
            tables,
            vec![
                owned(&[
                    "CompanyId Some(\"company_id\")",
                    "UserId Some(\"author_id\")",
                ]),
                owned(&["CompanyId Some(\"company_id\")"]),
            ],
        )?;
        same(
            "a restrictable inventory's refusals",
            restrictable,
            Vec::new(),
        )
    }
    held(built())
}

// [spec:pgorm:req:personal.completeness/test]    `completeness()` lists a table linking a subject, by a subject column or a relation into its home table, holding neither a personal field nor `no_personal_data`, classified fields alone included; a relation into a home table through a column not of the subject's type; and, where a category names a level, each naming none
#[test]
fn completeness_lists_what_nothing_accounts_for() -> Result<(), String> {
    struct Listed {
        gaps: Vec<Gap>,
        words: Vec<String>,
    }
    fn listed() -> Listed {
        let scheme = ClassificationDef::new("sensitivity").with_level("internal", "Internal");
        let internal = scheme.level("internal").expect("a level");
        let token = CategoryDef::classified("api_token", Retain::UntilDeleted, Erase::Null);
        let inventory: Inventory = chosen(Inventory::new())
            .shape(educator_home(nulled("contact").with_level(internal)))
            .shape(shape(
                "enrolment",
                vec![id(), subject_column("educator_id", educator())],
            ))
            .shape(related(
                shape("review", vec![id(), reference("educator_ref")]),
                "Educator",
                "educator_ref",
                "educator",
                Some(ForeignKeyAction::Cascade),
            ))
            .shape(shape(
                "token",
                vec![
                    id(),
                    subject_column("educator_id", educator()),
                    TableColumn::new(
                        "secret",
                        ColumnType::Text.def().nullable().classified(token),
                    ),
                ],
            ))
            .shape(
                shape(
                    "attendance",
                    vec![id(), subject_column("educator_id", educator())],
                )
                .no_personal_data(),
            )
            .build()
            .expect("the inventory builds");
        let gaps = inventory.completeness();
        Listed {
            words: gaps.iter().map(ToString::to_string).collect(),
            gaps,
        }
    }
    fn each_gap(Listed { gaps, words }: Listed) -> Result<(), String> {
        let unreviewed = |table: &str| Gap::Unreviewed {
            table: table.to_owned(),
            subjects: owned(&["educator"]),
        };
        same(
            "the gaps",
            gaps,
            vec![
                unreviewed("enrolment"),
                Gap::UntypedLink {
                    table: "review".to_owned(),
                    relation: "Educator".to_owned(),
                    column: "educator_ref".to_owned(),
                    home: "educator".to_owned(),
                    subject: "educator".to_owned(),
                },
                unreviewed("review"),
                unreviewed("token"),
                Gap::Unlevelled {
                    category: "api_token".to_owned(),
                    scheme: "sensitivity".to_owned(),
                },
            ],
        )?;
        same(
            "their words",
            words,
            owned(&[
                "`enrolment` links the subject `educator` and holds neither a personal field nor `no_personal_data`: mark what in it is personal, or say `no_personal_data` once it is reviewed",
                "relation `Educator` of `review` references `educator`, the subject `educator`'s home table, through `educator_ref`, which is not of the subject's type: the row is linked to a person while its type says nothing of it",
                "`review` links the subject `educator` and holds neither a personal field nor `no_personal_data`: mark what in it is personal, or say `no_personal_data` once it is reviewed",
                "`token` links the subject `educator` and holds neither a personal field nor `no_personal_data`: mark what in it is personal, or say `no_personal_data` once it is reviewed",
                "the category `api_token` names no level of `sensitivity`, which levels the inventory's other categories: a scheme levels all of the data",
            ]),
        )
    }
    each_gap(listed())
}

mod colliding_scopes {
    use std::any::{Any, TypeId};

    use pgorm::{Held, ScopeContext, ScopeId};

    pub mod first {
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, pgorm::ValueType, pgorm::Scope)]
        pub struct TenantId(pub i64);
    }

    pub mod second {
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, pgorm::ValueType, pgorm::Scope)]
        pub struct TenantId(pub i64);
    }

    #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, pgorm::ValueType, pgorm::Scope)]
    pub struct Id(pub i64);

    #[allow(non_camel_case_types)]
    #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, pgorm::ValueType, pgorm::Scope)]
    pub struct tenant_id(pub i64);

    pub mod taken {
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, pgorm::ValueType, pgorm::Scope)]
        pub struct ScopeId(pub i64);
    }

    #[derive(pgorm::ScopeContext)]
    pub struct TwoTenants {
        pub first: first::TenantId,
        pub second: second::TenantId,
    }

    #[derive(pgorm::ScopeContext)]
    pub struct TakenCollision {
        pub id: Id,
        pub scope_id: taken::ScopeId,
    }

    #[derive(pgorm::ScopeContext)]
    pub struct CaseCollision {
        pub pascal: first::TenantId,
        pub snake: tenant_id,
    }

    pub struct DuplicateScope;

    impl ScopeContext for DuplicateScope {
        type Activity = pgorm::personal::NoActivity;

        fn held(&self, _: TypeId) -> Option<Held<'_, dyn Any>> {
            None
        }

        fn held_scopes() -> Vec<ScopeId> {
            vec![
                ScopeId::of::<first::TenantId>(),
                ScopeId::of::<first::TenantId>(),
            ]
        }
    }
}

#[test]
fn context_scope_collisions_are_refused() -> Result<(), String> {
    struct Checked {
        same_name: Vec<String>,
        taken_param: Vec<String>,
        case_param: Vec<String>,
        duplicate: Vec<String>,
        other_module_table: Vec<String>,
        valid_signature: bool,
        valid_catalog: bool,
    }
    fn checked() -> Checked {
        let scoped_contact = || {
            shape(
                "contact",
                vec![
                    id(),
                    TableColumn::new("tenant_id", ColumnType::BigInteger.def()),
                    subject_column("educator_id", educator()),
                    personal("email", nulled("contact")),
                ],
            )
            .with_scope::<colliding_scopes::first::TenantId>("tenant_id")
            .expect("a scoped shape")
        };
        let valid = chosen(Inventory::<(), colliding_scopes::first::TenantId>::new())
            .shape(scoped_contact())
            .build()
            .expect("one tenant scope builds")
            .migration_file("m1");
        let text = valid.text();
        Checked {
            same_name: refused(chosen(Inventory::<(), colliding_scopes::TwoTenants>::new())),
            taken_param: refused(chosen(
                Inventory::<(), colliding_scopes::TakenCollision>::new(),
            )),
            case_param: refused(chosen(
                Inventory::<(), colliding_scopes::CaseCollision>::new(),
            )),
            duplicate: refused(chosen(
                Inventory::<(), colliding_scopes::DuplicateScope>::new(),
            )),
            other_module_table: refused(
                chosen(Inventory::<(), colliding_scopes::second::TenantId>::new())
                    .shape(scoped_contact()),
            ),
            valid_signature: text.contains(
                "FUNCTION \"pgorm_personal\".\"export_educator\"(\"id\" bigint, \"tenant_id\" \
                 bigint, \"every\" text[] DEFAULT '{}')",
            ),
            valid_catalog: text
                .contains("('TenantId', 'tenant_id', 'public', 'contact', 'tenant_id');"),
        }
    }
    fn collisions_refused(
        Checked {
            same_name,
            taken_param,
            case_param,
            duplicate,
            other_module_table,
            valid_signature,
            valid_catalog,
        }: Checked,
    ) -> Result<(), String> {
        same(
            "two scopes of one name from different modules",
            same_name,
            owned(&[
                "the inventory's context `TwoTenants` holds two scopes named `TenantId`: the \
                 layer's functions and catalog name each scope by its type's name",
            ]),
        )?;
        same(
            "two scopes colliding after `scope_` prefixing",
            taken_param,
            owned(&[
                "the inventory's context `TakenCollision` holds `Id` and `ScopeId`, which both \
                 become the layer parameter `scope_id`: each scope of a context takes a parameter \
                 of its own",
            ]),
        )?;
        same(
            "two scopes colliding in snake_case",
            case_param,
            owned(&[
                "the inventory's context `CaseCollision` holds `TenantId` and `tenant_id`, which \
                 both become the layer parameter `tenant_id`: each scope of a context takes a \
                 parameter of its own",
            ]),
        )?;
        same(
            "one scope listed twice by a hand-written context",
            duplicate,
            owned(&[
                "the inventory's context `DuplicateScope` lists `TenantId` more than once: a \
                 context holds each scope once",
            ]),
        )?;
        same(
            "a table scoped by a same-named scope from another module",
            other_module_table,
            owned(&[
                "`contact` is scoped by `TenantId`, which the inventory's context `TenantId` does \
                 not hold: the layer's functions are held to its context's scopes",
            ]),
        )?;
        same("the valid scoped export signature", valid_signature, true)?;
        same("the valid scoped catalog row", valid_catalog, true)
    }
    collisions_refused(checked())
}
