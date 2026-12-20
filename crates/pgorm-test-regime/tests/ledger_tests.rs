//! The ledger reading declarations' facts back from their JSON, its
//! checks evaluated as constants, and its register over an inventory of
//! tables described as data.

use std::fmt::Debug;

use pgorm::personal::check::Refusal;
use pgorm::personal::{
    ActivityDef, CategoryDef, Declaration, Erase, FunctionSecurity, Gate, HoldDef, Inventory, Link,
    Period, RecipientDef, RecipientKind, Regime, RegimeFacts, ReportOfInventory, Retain,
    SubjectDef,
};
use pgorm::pgorm_query::{ColumnType, Name, TableName};
use pgorm::{ColumnTypeExt, TableColumn, TableShape};
use pgorm_test_regime::{ActivityFacts, Ledger, Register, check};

fn same<T: PartialEq + Debug>(what: &str, seen: T, expected: T) -> Result<(), String> {
    match seen == expected {
        true => Ok(()),
        false => Err(format!("{what}: {seen:?}, expected {expected:?}")),
    }
}

fn ledger(facts: &str) -> RegimeFacts {
    RegimeFacts::new().with("ledger", facts)
}

fn hosting() -> RecipientDef {
    RecipientDef::new("hosting", RecipientKind::Processor, ["AU"])
        .with_facts(ledger(r#"{"vetted":true}"#))
}

fn activity(name: &str, gate: Gate, automated: &[&str], facts: &str) -> ActivityDef {
    ActivityDef::new(name, ["teaching"], gate, automated.iter().copied())
        .with_recipient(hosting())
        .with_facts(ledger(facts))
}

fn category(name: &str, activity: ActivityDef, facts: &str) -> CategoryDef {
    CategoryDef::personal(name, [activity], Retain::UntilErasure, Erase::Null)
        .with_facts(ledger(facts))
}

#[test]
fn the_ledger_reads_its_facts_back_from_json() -> Result<(), String> {
    struct Read {
        recipients: Vec<Vec<String>>,
        activities: Vec<Vec<String>>,
        categories: Vec<Vec<String>>,
        holds: Vec<Vec<String>>,
    }
    fn read() -> Read {
        let recipient = hosting();
        let refused = |definition: &ActivityDef, facts: &str| {
            Ledger::refusals(Declaration::Activity(definition), facts)
        };
        let consented = activity("newsletter", Gate::OptIn, &[], "{}");
        let ungated = activity("newsletter", Gate::None, &[], "{}");
        let deciding = activity("placement", Gate::None, &["placement"], "{}");
        let contracted = category(
            "health_note",
            activity(
                "teaching",
                Gate::None,
                &[],
                r#"{"basis":"Contract","entry":1}"#,
            ),
            "{}",
        );
        let consenting = category(
            "health_note",
            activity(
                "newsletter",
                Gate::OptIn,
                &[],
                r#"{"basis":"Consent","entry":2}"#,
            ),
            "{}",
        );
        let hold = HoldDef::new("tax_records");
        Read {
            recipients: vec![
                Ledger::refusals(Declaration::Recipient(&recipient), r#"{"vetted":false}"#),
                Ledger::refusals(Declaration::Recipient(&recipient), "{}"),
            ],
            activities: vec![
                refused(
                    &consented,
                    r#"{"basis":"Consent","entry":1,"reviewed":false}"#,
                ),
                refused(&ungated, r#"{"basis":"Consent","entry":1}"#),
                refused(&deciding, r#"{"basis":"Contract","entry":2}"#),
                refused(
                    &deciding,
                    r#"{"basis":"Contract","entry":2,"reviewed":true}"#,
                ),
                refused(&ungated, r#"{"basis":"Duty","entry":3,"purpose":"news"}"#),
            ],
            categories: vec![
                Ledger::refusals(Declaration::Category(&contracted), r#"{"sensitive":true}"#),
                Ledger::refusals(Declaration::Category(&consenting), r#"{"sensitive":true}"#),
                Ledger::refusals(Declaration::Category(&contracted), r#"{"sensitive":false}"#),
            ],
            holds: vec![
                Ledger::refusals(Declaration::Hold(&hold), r#"{"ground":"Law"}"#),
                Ledger::refusals(Declaration::Hold(&hold), r#"{"ground":"Whim"}"#),
            ],
        }
    }
    fn as_read(
        Read {
            recipients,
            activities,
            categories,
            holds,
        }: Read,
    ) -> Result<(), String> {
        let owned = |texts: &[&str]| -> Vec<String> {
            texts.iter().map(|text| (*text).to_owned()).collect()
        };
        same(
            "the recipients' refusals",
            recipients,
            vec![
                vec![],
                owned(&[
                    "the recipient `hosting` does not say whether it is vetted: the ledger asks \
                     `vetted = true` or `false`",
                ]),
            ],
        )?;
        same(
            "the activities' refusals",
            activities,
            vec![
                vec![],
                owned(&[
                    "the activity `newsletter` rests on consent under the ledger and its gate \
                     is not `opt_in`: the consent is what the gate records",
                ]),
                owned(&[
                    "the activity `placement` makes automated decisions the ledger has not \
                     reviewed: it says `reviewed`",
                ]),
                vec![],
                owned(&[
                    "the activity `newsletter`'s facts cannot be read: unknown field \
                     `purpose`, expected one of `basis`, `entry`, `reviewed` at line 1 column \
                     35",
                ]),
            ],
        )?;
        same(
            "the categories' refusals",
            categories,
            vec![
                owned(&[
                    "the sensitive category `health_note` is processed by the activity \
                     `teaching`, which does not rest on consent under the ledger: sensitive \
                     data is processed on consent alone",
                ]),
                vec![],
                vec![],
            ],
        )?;
        same(
            "the holds' refusals",
            holds,
            vec![
                vec![],
                owned(&[
                    "the hold `tax_records` rests on `Whim`, which is no ground of the ledger: a \
                     ground is `Law` or `Claims`",
                ]),
            ],
        )
    }
    as_read(read())
}

#[test]
fn the_checks_refuse_as_constants() -> Result<(), String> {
    struct Refused {
        unbased: bool,
        based: bool,
        unconsented: bool,
    }
    fn refused() -> Refused {
        const UNBASED: Refusal<'static> = check::basis(
            "teaching",
            &ActivityFacts {
                basis: None,
                entry: Some(1),
                reviewed: false,
            },
        );
        const BASED: Refusal<'static> = check::basis(
            "teaching",
            &ActivityFacts {
                basis: Some("Duty"),
                entry: Some(1),
                reviewed: false,
            },
        );
        const UNCONSENTED: Refusal<'static> = check::consent_gate(
            "newsletter",
            Gate::OptOut,
            &ActivityFacts {
                basis: Some("Consent"),
                entry: Some(2),
                reviewed: false,
            },
        );
        Refused {
            unbased: UNBASED.is_refused(),
            based: BASED.is_refused(),
            unconsented: UNCONSENTED.is_refused(),
        }
    }
    fn as_constants(
        Refused {
            unbased,
            based,
            unconsented,
        }: Refused,
    ) -> Result<(), String> {
        same("an activity naming no basis", unbased, true)?;
        same("an activity naming one", based, false)?;
        same("consent behind an opt-out", unconsented, true)
    }
    as_constants(refused())
}

#[test]
fn the_register_reads_an_inventory_of_shapes() -> Result<(), String> {
    struct Registered {
        entries: Vec<(u32, String, String, Vec<String>)>,
        markdown: String,
    }
    fn registered() -> Registered {
        let column = |name: &str, category: CategoryDef| {
            TableColumn::new(
                name,
                ColumnType::Text
                    .def()
                    .nullable()
                    .personal(category, Link::Row),
            )
        };
        let shape = TableShape::new(
            TableName::Table(Name::runtime("educator")),
            vec![
                TableColumn::new(
                    "id",
                    ColumnType::BigInteger
                        .def()
                        .subject(SubjectDef::new("educator", ColumnType::BigInteger)),
                ),
                column(
                    "cv",
                    category(
                        "cv_answer",
                        activity("teaching", Gate::None, &[], r#"{"basis":"Duty","entry":4}"#),
                        r#"{"sensitive":false}"#,
                    ),
                ),
            ],
        )
        .and_then(|shape| shape.with_primary_key(&["id"]))
        .expect("a shape");
        let inventory = Inventory::<(Ledger,)>::new()
            .functions(FunctionSecurity::Definer)
            .evidence(
                Period::Years(1),
                HoldDef::new("consent_records").with_facts(ledger(r#"{"ground":"Claims"}"#)),
            )
            .shape(shape)
            .build()
            .expect("an inventory under the ledger");
        let register = <Register as ReportOfInventory>::of_inventory(&inventory, "the office");
        Registered {
            entries: register
                .entries
                .iter()
                .map(|entry| {
                    (
                        entry.entry,
                        entry.activity.clone(),
                        entry.basis.clone(),
                        entry.categories.clone(),
                    )
                })
                .collect(),
            markdown: register.to_string(),
        }
    }
    fn as_registered(Registered { entries, markdown }: Registered) -> Result<(), String> {
        same(
            "the entries",
            entries,
            vec![(
                4,
                "teaching".to_owned(),
                "Duty".to_owned(),
                vec!["cv_answer".to_owned()],
            )],
        )?;
        same(
            "the register as Markdown",
            markdown.as_str(),
            "# Register kept by the office\n\
             \n\
             ## Entry 4: teaching\n\
             \n\
             - Activity: `teaching`\n\
             - Basis: Duty\n\
             - Categories: cv_answer\n\
             - Recipients: hosting (vetted)\n",
        )
    }
    as_registered(registered())
}
