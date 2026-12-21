#![cfg(feature = "with-json")]
//! Regimes over an inventory: the ledger of `pgorm-test-regime`, a regime
//! written as a crate other than pgorm writes one, and the audit, written
//! here by hand, applied alone and together. Their facts as the JSON
//! `Under` gives, carried by an entity's declarations as it joins an
//! inventory and by a table's built as the program runs; what `build()`
//! refuses for them in the words the compile-time snapshots of
//! `tests/regime-fail/` hold; and the ledger's register, a report computed
//! from an inventory.

use pgorm::{
    ColumnTypeExt, Error, TableColumn, TableShape,
    personal::{
        ActivityDef, CategoryDef, Declaration, Erase, FunctionSecurity, Gate, HoldDef, Inventory,
        InventoryBuilder, Link, Period, PersonalError, RecipientDef, RecipientKind, Regime,
        RegimeFacts, Regimes, ReportOfInventory, Retain, SubjectDef, Under, UnderAll,
    },
    pgorm_query::ColumnType,
};
use pgorm_test_regime::{Ledger, Register};

use crate::personal_declare_tests::{same, table};

pub(crate) mod privacy {
    use pgorm::ValueType;
    use pgorm::personal::*;
    use pgorm_test_regime as ledger;

    #[derive(Clone, Copy, Debug, PartialEq, Eq, ValueType, Subject)]
    #[pgorm(subject(name = "educator"))]
    pub struct EducatorId(pub i64);

    #[derive(Recipient, ledger::Recipient)]
    #[pgorm(kind = Processor, countries = ["AU"])]
    #[ledger(vetted = true)]
    pub struct Hosting;

    #[derive(Recipient, ledger::Recipient)]
    #[pgorm(label = "Mail service", kind = Processor, countries = ["US"])]
    #[ledger(vetted = false)]
    pub struct Mail;

    #[derive(Activity, ledger::Activity)]
    #[pgorm(
        label = "Teaching",
        purposes = ["teaching"],
        recipients = (Hosting,),
        gate = none,
        automated_decisions = [],
    )]
    #[ledger(basis = Contract, entry = 1)]
    pub struct Teaching;

    #[derive(Activity, ledger::Activity)]
    #[pgorm(
        label = "Newsletter",
        purposes = ["sending the newsletter"],
        recipients = (Hosting, Mail),
        gate = opt_in,
        automated_decisions = ["how often to send"],
    )]
    #[ledger(basis = Consent, entry = 2, reviewed)]
    pub struct Newsletter;

    #[derive(Hold, ledger::Hold)]
    #[pgorm(label = "Tax records")]
    #[ledger(ground = Law)]
    pub struct TaxRecords;

    #[derive(Hold, ledger::Hold)]
    #[ledger(ground = Claims)]
    pub struct ConsentRecords;

    #[derive(PersonalData, ledger::Category)]
    #[pgorm(label = "CV answer", activity = Teaching, retain = until_erasure, erase = null)]
    pub struct CvAnswer;

    #[derive(PersonalData, ledger::Category)]
    #[pgorm(label = "Health note", activity = Newsletter, retain = until_erasure, erase = null)]
    #[ledger(sensitive)]
    pub struct HealthNote;

    #[derive(PersonalData, ledger::Category)]
    #[pgorm(
        label = "Invoice",
        activity = (Teaching, Newsletter),
        retain(for = years(6), from = created_at),
        erase = null,
        hold = TaxRecords,
    )]
    pub struct Invoice;
}

pub(crate) mod educator {
    use pgorm::entity::prelude::*;

    #[derive(Clone, Debug, PartialEq, Entity)]
    #[pgorm(table_name = "educator")]
    pub struct Model {
        #[pgorm(primary_key, auto_increment = false)]
        pub id: super::privacy::EducatorId,
        #[pgorm(personal = super::privacy::CvAnswer)]
        pub cv: Option<String>,
        #[pgorm(personal = super::privacy::HealthNote)]
        pub note: Option<String>,
    }

    #[derive(Copy, Clone, Debug, Relation)]
    pub enum Relation {}
}

pub(crate) mod invoice {
    use pgorm::entity::prelude::*;

    #[derive(Clone, Debug, PartialEq, Entity)]
    #[pgorm(table_name = "invoice")]
    pub struct Model {
        #[pgorm(primary_key)]
        pub id: i32,
        pub educator_id: super::privacy::EducatorId,
        #[pgorm(personal = super::privacy::Invoice)]
        pub amount: Option<i64>,
        #[pgorm(personal = super::privacy::Invoice)]
        pub reference: Option<String>,
        pub created_at: jiff::Timestamp,
    }

    #[derive(Copy, Clone, Debug, Relation)]
    pub enum Relation {}
}

/// A regime written by hand, as a crate with no derive of its own could
/// write one: each declaration says whether it is audited, and the audit
/// refuses one that is not.
struct Audit;

impl Regime for Audit {
    const NAME: &'static str = "audit";

    fn refusals(declaration: Declaration<'_>, facts: &str) -> Vec<String> {
        match facts {
            r#"{"audited":true}"# => Vec::new(),
            _ => vec![format!(
                "the {} `{}` is not audited",
                declaration.kind(),
                declaration.name()
            )],
        }
    }

    fn check<R: Regimes, Cx: pgorm::ScopeContext>(_: &Inventory<R, Cx>) -> Vec<String> {
        Vec::new()
    }
}

macro_rules! audited {
    ($($declaration:ty),+) => {
        $(
            impl Under<Audit> for $declaration {
                fn facts() -> String {
                    r#"{"audited":true}"#.to_owned()
                }
            }
        )+
    };
}

audited!(
    privacy::Hosting,
    privacy::Mail,
    privacy::Teaching,
    privacy::Newsletter,
    privacy::TaxRecords,
    privacy::ConsentRecords,
    privacy::CvAnswer,
    privacy::HealthNote,
    privacy::Invoice
);

/// A regime named as the ledger is, which an inventory applying both
/// refuses.
struct Imposter;

impl Regime for Imposter {
    const NAME: &'static str = "ledger";

    fn refusals(_: Declaration<'_>, _: &str) -> Vec<String> {
        Vec::new()
    }

    fn check<R: Regimes, Cx: pgorm::ScopeContext>(_: &Inventory<R, Cx>) -> Vec<String> {
        Vec::new()
    }
}

/// A regime named as no regime is.
struct Shouting;

impl Regime for Shouting {
    const NAME: &'static str = "Shouting";

    fn refusals(_: Declaration<'_>, _: &str) -> Vec<String> {
        Vec::new()
    }

    fn check<R: Regimes, Cx: pgorm::ScopeContext>(_: &Inventory<R, Cx>) -> Vec<String> {
        Vec::new()
    }
}

/// The messages of every snapshot in `tests/regime-fail/`.
fn snapshot_messages() -> String {
    let mut text = String::new();
    for entry in std::fs::read_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/regime-fail"))
        .expect("the fixtures")
    {
        let path = entry.expect("a fixture").path();
        if path.extension().is_some_and(|ext| ext == "stderr") {
            text.push_str(&std::fs::read_to_string(&path).expect("a snapshot"));
        }
    }
    text
}

/// `builder` given its function security and an evidence hold declaring
/// each regime's facts.
fn chosen<R: Regimes>(builder: InventoryBuilder<R>) -> InventoryBuilder<R>
where
    privacy::ConsentRecords: UnderAll<R>,
{
    builder
        .functions(FunctionSecurity::Invoker)
        .evidence(Period::Years(3), privacy::ConsentRecords)
}

/// What `build()` refuses of `builder`, nothing where it builds.
fn refused<R: Regimes>(builder: InventoryBuilder<R>) -> Vec<String> {
    match builder.build() {
        Ok(_) => Vec::new(),
        Err(Error::Personal(PersonalError::Declaration(refusals))) => refusals,
        Err(other) => vec![other.to_string()],
    }
}

fn ledger(facts: &str) -> RegimeFacts {
    RegimeFacts::new().with("ledger", facts)
}

fn hosting(facts: RegimeFacts) -> RecipientDef {
    RecipientDef::new("hosting", RecipientKind::Processor, ["AU"]).with_facts(facts)
}

/// The activity `name` behind `gate`, making the `automated` decisions and
/// disclosing to a vetted `hosting`, carrying `facts`.
fn activity(name: &str, gate: Gate, automated: &[&str], facts: RegimeFacts) -> ActivityDef {
    ActivityDef::new(name, ["teaching"], gate, automated.iter().copied())
        .with_recipient(hosting(ledger(r#"{"vetted":true}"#)))
        .with_facts(facts)
}

fn teaching(gate: Gate, facts: RegimeFacts) -> ActivityDef {
    activity("teaching", gate, &[], facts)
}

fn health_note(activity: ActivityDef, facts: RegimeFacts) -> CategoryDef {
    CategoryDef::personal("health_note", [activity], Retain::UntilErasure, Erase::Null)
        .with_facts(facts)
}

/// The table `educator`, keyed by the subject, each of `personal` a
/// nullable text column personal in its category.
fn educator_shape(personal: Vec<(&str, CategoryDef)>) -> TableShape {
    let mut columns = vec![TableColumn::new(
        "id",
        ColumnType::BigInteger
            .def()
            .subject(SubjectDef::new("educator", ColumnType::BigInteger)),
    )];
    for (name, category) in personal {
        columns.push(TableColumn::new(
            name,
            ColumnType::Text
                .def()
                .nullable()
                .personal(category, Link::Row),
        ));
    }
    TableShape::new(table("educator"), columns)
        .and_then(|shape| shape.with_primary_key(&["id"]))
        .expect("a shape")
}

fn noted(category: CategoryDef) -> TableShape {
    educator_shape(vec![("note", category)])
}

/// `refusal` as the ledger's, its words the snapshots' once the regime's
/// name is taken off.
fn ledger_words(refusal: &str) -> Option<&str> {
    refusal.strip_prefix("under the regime `ledger`: ")
}

// [spec:pgorm:def:personal.regime-facts/test]    `Under<R>` gives a declaration's facts as one JSON object, its keys in the regime's order, the ledger's derives writing them from `#[ledger(..)]` and a regime with no derive writing them by hand
// [spec:pgorm:def:personal.regime/test]    a regime written in a crate of its own, the ledger, adds facts to recipients, activities, personal categories and holds through derives and an attribute namespace of its own, each implementing `Under<Ledger>`, beside a regime written by hand in another crate
#[test]
fn under_gives_each_declarations_facts_as_json() -> Result<(), String> {
    struct Facts {
        ledger: Vec<String>,
        audit: Vec<String>,
        both: RegimeFacts,
        derived_def: RegimeFacts,
    }
    fn facts() -> Facts {
        Facts {
            ledger: vec![
                <privacy::Hosting as Under<Ledger>>::facts(),
                <privacy::Mail as Under<Ledger>>::facts(),
                <privacy::Teaching as Under<Ledger>>::facts(),
                <privacy::Newsletter as Under<Ledger>>::facts(),
                <privacy::HealthNote as Under<Ledger>>::facts(),
                <privacy::CvAnswer as Under<Ledger>>::facts(),
                <privacy::TaxRecords as Under<Ledger>>::facts(),
            ],
            audit: vec![<privacy::Teaching as Under<Audit>>::facts()],
            both: <privacy::Teaching as UnderAll<(Ledger, Audit)>>::facts(),
            derived_def: <privacy::Teaching as pgorm::personal::Activity>::def()
                .facts()
                .clone(),
        }
    }
    fn as_json(
        Facts {
            ledger,
            audit,
            both,
            derived_def,
        }: Facts,
    ) -> Result<(), String> {
        same(
            "the ledger's facts",
            ledger,
            vec![
                r#"{"vetted":true}"#.to_owned(),
                r#"{"vetted":false}"#.to_owned(),
                r#"{"basis":"Contract","entry":1,"reviewed":false}"#.to_owned(),
                r#"{"basis":"Consent","entry":2,"reviewed":true}"#.to_owned(),
                r#"{"sensitive":true}"#.to_owned(),
                r#"{"sensitive":false}"#.to_owned(),
                r#"{"ground":"Law"}"#.to_owned(),
            ],
        )?;
        same(
            "the audit's facts",
            audit,
            vec![r#"{"audited":true}"#.to_owned()],
        )?;
        same(
            "both regimes' facts",
            both.iter().collect::<Vec<_>>(),
            vec![
                ("audit", r#"{"audited":true}"#),
                (
                    "ledger",
                    r#"{"basis":"Contract","entry":1,"reviewed":false}"#,
                ),
            ],
        )?;
        same(
            "a derived declaration's own data, before an inventory names its regimes",
            derived_def,
            RegimeFacts::new(),
        )
    }
    as_json(facts())
}

// [spec:pgorm:req:personal.regime-checks/test]    `Inventory::<(Ledger, Audit)>::new()` names its regimes as a type, `Inventory::new()` none, and an entity joining it carries each recipient, activity, personal category and hold its fields reach with each regime's facts, the evidence's hold too
// [spec:pgorm:sem:personal.regimes-several/test]    a declaration carries any number of regimes' facts, and an inventory carries those of the regimes it names and no others: the same declarations under the ledger alone carry the ledger's, under no regime none
// [spec:pgorm:def:personal.regime-facts/test]    a derived declaration's facts reach the inventory's data as its `Under` gives them
#[test]
fn an_entity_carries_its_regimes_facts() -> Result<(), String> {
    struct Carried {
        regimes: Vec<Vec<&'static str>>,
        facts: Vec<Vec<(String, Vec<String>)>>,
    }
    fn carried_by<R: Regimes>(inventory: &Inventory<R>) -> Vec<(String, Vec<String>)> {
        let regimes = |facts: &RegimeFacts| -> Vec<String> {
            facts
                .iter()
                .map(|(regime, facts)| format!("{regime} {facts}"))
                .collect()
        };
        let mut carried = Vec::new();
        for recipient in inventory.declared_recipients() {
            carried.push((recipient.name().to_owned(), regimes(recipient.facts())));
        }
        for activity in inventory.activities() {
            carried.push((activity.name().to_owned(), regimes(activity.facts())));
        }
        for category in inventory.categories() {
            carried.push((category.name().to_owned(), regimes(category.facts())));
        }
        for hold in inventory.holds() {
            carried.push((hold.name().to_owned(), regimes(hold.facts())));
        }
        carried
    }
    fn carried() -> Carried {
        let both = chosen(Inventory::<(Ledger, Audit)>::new())
            .entity::<educator::Entity>()
            .entity::<invoice::Entity>()
            .build()
            .expect("an inventory under both regimes");
        let ledger = chosen(Inventory::<(Ledger,)>::new())
            .entity::<educator::Entity>()
            .entity::<invoice::Entity>()
            .build()
            .expect("an inventory under the ledger");
        let none = chosen(Inventory::<()>::new())
            .entity::<educator::Entity>()
            .entity::<invoice::Entity>()
            .build()
            .expect("an inventory under no regime");
        Carried {
            regimes: vec![
                both.regimes().to_vec(),
                ledger.regimes().to_vec(),
                none.regimes().to_vec(),
            ],
            facts: vec![carried_by(&both), carried_by(&ledger), carried_by(&none)],
        }
    }
    fn each_regimes(Carried { regimes, facts }: Carried) -> Result<(), String> {
        same(
            "the regimes applied",
            regimes,
            vec![vec!["ledger", "audit"], vec!["ledger"], vec![]],
        )?;
        let ledger_facts = [
            ("hosting", r#"{"vetted":true}"#),
            ("mail", r#"{"vetted":false}"#),
            (
                "newsletter",
                r#"{"basis":"Consent","entry":2,"reviewed":true}"#,
            ),
            (
                "teaching",
                r#"{"basis":"Contract","entry":1,"reviewed":false}"#,
            ),
            ("cv_answer", r#"{"sensitive":false}"#),
            ("health_note", r#"{"sensitive":true}"#),
            ("invoice", r#"{"sensitive":false}"#),
            ("consent_records", r#"{"ground":"Claims"}"#),
            ("tax_records", r#"{"ground":"Law"}"#),
        ];
        let expected = |audit: bool, ledger: bool| -> Vec<(String, Vec<String>)> {
            ledger_facts
                .iter()
                .map(|(name, facts)| {
                    let mut carried = Vec::new();
                    if audit {
                        carried.push(r#"audit {"audited":true}"#.to_owned());
                    }
                    if ledger {
                        carried.push(format!("ledger {facts}"));
                    }
                    ((*name).to_owned(), carried)
                })
                .collect()
        };
        same(
            "the declarations' facts",
            facts,
            vec![
                expected(true, true),
                expected(false, true),
                expected(false, false),
            ],
        )
    }
    each_regimes(carried())
}

// [spec:pgorm:req:personal.regime-checks/test]    `build()` refuses a shape whose declaration lacks a regime's facts, or carries facts no JSON object holds, and what the ledger's derive refuses, in the snapshots' words, named by the regime; and gives `Regime::check` the whole inventory, refusing two activities recorded under one entry
// [spec:pgorm:def:personal.regime-facts/test]    the ledger reads a shape's facts back from their JSON, refusing what it cannot read and what its derive refuses, in its words
// [spec:pgorm:sem:personal.regimes-several/test]    each regime reads its own facts and no other's: the audit's refusal names the audit alone, and an inventory not applying the audit builds over the same declarations; two regimes of one name, and a regime named as none is, are refused
#[test]
fn build_refuses_what_the_regimes_refuse() -> Result<(), String> {
    struct Case {
        what: &'static str,
        refused: Vec<String>,
        expected: Vec<&'static str>,
    }
    struct Refused {
        cases: Vec<Case>,
        snapshots: String,
    }
    fn evidence() -> HoldDef {
        HoldDef::new("consent_records")
            .with_facts(ledger(r#"{"ground":"Claims"}"#).with("audit", r#"{"audited":true}"#))
    }
    fn under<R: Regimes>(shape: TableShape) -> Vec<String> {
        refused(
            Inventory::<R>::new()
                .functions(FunctionSecurity::Invoker)
                .evidence(Period::Years(3), evidence())
                .shape(shape),
        )
    }
    fn consent() -> RegimeFacts {
        ledger(r#"{"basis":"Consent","entry":1}"#)
    }
    fn contract() -> RegimeFacts {
        ledger(r#"{"basis":"Contract","entry":1}"#)
    }
    fn plain() -> RegimeFacts {
        ledger(r#"{"sensitive":false}"#)
    }
    /// What the ledger refuses of a table whose one category, not
    /// sensitive, `activity` processes.
    fn one(activity: ActivityDef) -> Vec<String> {
        under::<(Ledger,)>(noted(health_note(activity, plain())))
    }
    fn refused_cases() -> Refused {
        let second = CategoryDef::personal(
            "contact",
            [
                ActivityDef::new("newsletter", ["news"], Gate::OptIn, Vec::<String>::new())
                    .with_facts(consent()),
            ],
            Retain::UntilErasure,
            Erase::Null,
        )
        .with_facts(plain());
        let two_entries = educator_shape(vec![
            (
                "note",
                health_note(teaching(Gate::None, contract()), plain()),
            ),
            ("contact", second),
        ]);
        let audited = |facts: RegimeFacts, audited: bool| {
            facts.with("audit", format!(r#"{{"audited":{audited}}}"#))
        };
        let unaudited = || {
            noted(health_note(
                ActivityDef::new("teaching", ["teaching"], Gate::None, Vec::<String>::new())
                    .with_recipient(hosting(audited(ledger(r#"{"vetted":true}"#), true)))
                    .with_facts(audited(contract(), false)),
                audited(plain(), true),
            ))
        };
        let cases = vec![
            Case {
                what: "an activity without the ledger's facts",
                refused: under::<(Ledger,)>(noted(health_note(
                    teaching(Gate::None, RegimeFacts::new()),
                    plain(),
                ))),
                expected: vec!["the activity `teaching` declares no facts of the regime `ledger`"],
            },
            Case {
                what: "facts no JSON object holds",
                refused: under::<(Ledger,)>(noted(health_note(
                    teaching(Gate::None, ledger("[]")),
                    plain(),
                ))),
                expected: vec![
                    "the activity `teaching`'s facts of the regime `ledger` are no JSON object: \
                     invalid type: sequence, expected a map at line 1 column 0",
                ],
            },
            Case {
                what: "an activity naming no basis",
                refused: one(activity(
                    "unbased",
                    Gate::None,
                    &[],
                    ledger(r#"{"entry":3}"#),
                )),
                expected: vec![
                    "under the regime `ledger`: the activity `unbased` names no basis: the \
                     ledger asks `basis = Consent`, `Contract` or `Duty`",
                ],
            },
            Case {
                what: "an activity resting on a basis the ledger has not",
                refused: one(activity(
                    "whimsical",
                    Gate::None,
                    &[],
                    ledger(r#"{"basis":"Whim","entry":4}"#),
                )),
                expected: vec![
                    "under the regime `ledger`: the activity `whimsical` rests on `Whim`, which \
                     is no basis of the ledger: a basis is `Consent`, `Contract` or `Duty`",
                ],
            },
            Case {
                what: "an activity recorded under no entry",
                refused: one(activity(
                    "unentered",
                    Gate::None,
                    &[],
                    ledger(r#"{"basis":"Duty"}"#),
                )),
                expected: vec![
                    "under the regime `ledger`: the activity `unentered` names no register \
                     entry: the ledger records each activity under `entry = n`",
                ],
            },
            Case {
                what: "consent behind no gate, read from the core's key",
                refused: one(activity("consented", Gate::None, &[], consent())),
                expected: vec![
                    "under the regime `ledger`: the activity `consented` rests on consent under \
                     the ledger and its gate is not `opt_in`: the consent is what the gate \
                     records",
                ],
            },
            Case {
                what: "automated decisions not reviewed, read from the core's key",
                refused: one(activity(
                    "unreviewed",
                    Gate::None,
                    &["placement"],
                    ledger(r#"{"basis":"Contract","entry":2}"#),
                )),
                expected: vec![
                    "under the regime `ledger`: the activity `unreviewed` makes automated \
                     decisions the ledger has not reviewed: it says `reviewed`",
                ],
            },
            Case {
                what: "a sensitive category's activity not on consent, read from its facts",
                refused: under::<(Ledger,)>(noted(health_note(
                    activity(
                        "contracted",
                        Gate::None,
                        &[],
                        ledger(r#"{"basis":"Contract","entry":5}"#),
                    ),
                    ledger(r#"{"sensitive":true}"#),
                ))),
                expected: vec![
                    "under the regime `ledger`: the sensitive category `health_note` is \
                     processed by the activity `contracted`, which does not rest on consent \
                     under the ledger: sensitive data is processed on consent alone",
                ],
            },
            Case {
                what: "a recipient not saying whether it is vetted",
                refused: one(ActivityDef::new(
                    "teaching",
                    ["teaching"],
                    Gate::None,
                    Vec::<String>::new(),
                )
                .with_recipient(
                    RecipientDef::new("unvetted", RecipientKind::Processor, ["AU"])
                        .with_facts(ledger("{}")),
                )
                .with_facts(contract())),
                expected: vec![
                    "under the regime `ledger`: the recipient `unvetted` does not say whether \
                     it is vetted: the ledger asks `vetted = true` or `false`",
                ],
            },
            Case {
                what: "a hold naming no ground, the evidence's",
                refused: refused(
                    Inventory::<(Ledger,)>::new()
                        .functions(FunctionSecurity::Invoker)
                        .evidence(
                            Period::Years(3),
                            HoldDef::new("groundless").with_facts(ledger("{}")),
                        ),
                ),
                expected: vec![
                    "under the regime `ledger`: the hold `groundless` names no ground: the \
                     ledger asks `ground = Law` or `Claims`",
                ],
            },
            Case {
                what: "two activities under one entry, which only the inventory shows",
                refused: under::<(Ledger,)>(two_entries),
                expected: vec![
                    "under the regime `ledger`: the activities `newsletter` and `teaching` are \
                     recorded under one register entry, 1: an entry records one activity",
                ],
            },
            Case {
                what: "the audit refusing, the ledger not",
                refused: under::<(Ledger, Audit)>(unaudited()),
                expected: vec!["under the regime `audit`: the activity `teaching` is not audited"],
            },
            Case {
                what: "the same declarations under the ledger alone",
                refused: under::<(Ledger,)>(unaudited()),
                expected: vec![],
            },
            Case {
                what: "two regimes of one name",
                refused: refused(
                    Inventory::<(Ledger, Imposter)>::new()
                        .functions(FunctionSecurity::Invoker)
                        .evidence(Period::Years(3), evidence()),
                ),
                expected: vec![
                    "the inventory applies two regimes named `ledger`: a name names one regime",
                ],
            },
            Case {
                what: "a regime named as none is",
                refused: refused(
                    Inventory::<(Shouting,)>::new()
                        .functions(FunctionSecurity::Invoker)
                        .evidence(
                            Period::Years(3),
                            HoldDef::new("consent_records")
                                .with_facts(RegimeFacts::new().with("Shouting", "{}")),
                        ),
                ),
                expected: vec![
                    "the regime name `Shouting` is not one pgorm takes: a regime's name is \
                     lowercase letters, digits and `_`, 1 to 63 bytes",
                ],
            },
        ];
        Refused {
            cases,
            snapshots: snapshot_messages(),
        }
    }
    fn each_refused(Refused { cases, snapshots }: Refused) -> Result<(), String> {
        for Case {
            what,
            refused,
            expected,
        } in cases
        {
            for refusal in &refused {
                let words = match ledger_words(refusal) {
                    Some(words) if !words.contains("register entry") => words,
                    _ if refusal.contains(" declares no facts of the regime ") => {
                        " declares no facts of the regime "
                    }
                    _ => continue,
                };
                if !snapshots.contains(words) {
                    return Err(format!(
                        "{what}: `{words}` is in no snapshot of tests/regime-fail/"
                    ));
                }
            }
            same(
                what,
                refused,
                expected.iter().map(|text| (*text).to_owned()).collect(),
            )?;
        }
        Ok(())
    }
    each_refused(refused_cases())
}

// [spec:pgorm:def:personal.regime-reports/test]    the ledger's register is a value computed from an inventory, the facts it carries and the keeper the program supplies, serialized as data and displayed as Markdown, one section per entry; an inventory not applying the ledger carries none of its facts, so its register holds no entry
#[test]
fn the_register_is_computed_from_the_inventory() -> Result<(), String> {
    struct Reported {
        json: serde_json::Value,
        markdown: String,
        unregistered: usize,
    }
    fn reported() -> Reported {
        let inventory = chosen(Inventory::<(Ledger,)>::new())
            .entity::<educator::Entity>()
            .entity::<invoice::Entity>()
            .build()
            .expect("an inventory under the ledger");
        let register = <Register as ReportOfInventory>::of_inventory(&inventory, "the registrar");
        let unapplied = chosen(Inventory::<()>::new())
            .entity::<educator::Entity>()
            .build()
            .expect("an inventory under no regime");
        Reported {
            json: serde_json::to_value(&register).expect("a register serializes"),
            markdown: register.to_string(),
            unregistered: <Register as ReportOfInventory>::of_inventory(
                &unapplied,
                "the registrar",
            )
            .entries
            .len(),
        }
    }
    fn as_registered(
        Reported {
            json,
            markdown,
            unregistered,
        }: Reported,
    ) -> Result<(), String> {
        same(
            "the register as data",
            json,
            serde_json::json!({
                "keeper": "the registrar",
                "entries": [
                    {
                        "entry": 1,
                        "activity": "teaching",
                        "label": "Teaching",
                        "basis": "Contract",
                        "categories": ["CV answer", "Invoice"],
                        "recipients": [["hosting", true]],
                    },
                    {
                        "entry": 2,
                        "activity": "newsletter",
                        "label": "Newsletter",
                        "basis": "Consent",
                        "categories": ["Health note (sensitive)", "Invoice"],
                        "recipients": [["hosting", true], ["Mail service", false]],
                    },
                ],
            }),
        )?;
        same(
            "the register as Markdown",
            markdown.as_str(),
            "# Register kept by the registrar\n\
             \n\
             ## Entry 1: Teaching\n\
             \n\
             - Activity: `teaching`\n\
             - Basis: Contract\n\
             - Categories: CV answer, Invoice\n\
             - Recipients: hosting (vetted)\n\
             \n\
             ## Entry 2: Newsletter\n\
             \n\
             - Activity: `newsletter`\n\
             - Basis: Consent\n\
             - Categories: Health note (sensitive), Invoice\n\
             - Recipients: hosting (vetted), Mail service\n",
        )?;
        same("an unapplied regime's entries", unregistered, 0)
    }
    as_registered(reported())
}

// [spec:pgorm:req:personal.regime-checks/test]    an entity reaching a declaration without a named regime's facts does not compile, refused by `Under`'s `on_unimplemented` naming the declaration and the regime, an evidence hold without them too; and what the ledger's derive refuses does not compile in its words, a refusal reading the core's keys on the same declaration or another declaration's facts a constant; the same hold built as the program runs is refused at `build()` in the same words
// [spec:pgorm:def:personal.regime/test]    a regime's derive refuses at compile time what its own facts cannot mean, in its own words
#[test]
fn regime_compile_fail_tests() -> Result<(), String> {
    struct Compiled {
        snapshots: String,
        refused: Vec<String>,
    }
    fn compiled() -> Compiled {
        trybuild::TestCases::new().compile_fail("tests/regime-fail/*.rs");
        Compiled {
            snapshots: snapshot_messages(),
            refused: refused(
                Inventory::<(Ledger,)>::new()
                    .functions(FunctionSecurity::Invoker)
                    .evidence(Period::Years(3), HoldDef::new("tax_records")),
            ),
        }
    }
    fn in_pgorms_words(Compiled { snapshots, refused }: Compiled) -> Result<(), String> {
        for words in [
            "`TaxRecords` declares no facts of the regime `Ledger`",
            "`TaxRecords` declares no facts of the regime `Audit`",
            "`Teaching` declares no facts of the regime `Audit`",
            "the activity `consented` rests on consent under the ledger and its gate is not \
             `opt_in`: the consent is what the gate records",
        ] {
            if !snapshots.contains(words) {
                return Err(format!("no snapshot holds `{words}`"));
            }
        }
        same(
            "the same hold built as the program runs",
            refused,
            vec!["the hold `tax_records` declares no facts of the regime `ledger`".to_owned()],
        )
    }
    in_pgorms_words(compiled())
}
