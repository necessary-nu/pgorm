//! The ledger's derives applied beside the core's: the typed facts each
//! writes from `#[ledger(..)]`, the JSON `Under<Ledger>` gives of them, and
//! the core's list of a category's activities read in a constant.

use std::fmt::Debug;

use pgorm::personal::{PersonalData, Under};
use pgorm_test_regime::{
    ActivityFacts, CategoryFacts, HoldFacts, Ledger, LedgerActivities, LedgerActivity,
    LedgerCategory, LedgerHold, LedgerRecipient, RecipientFacts,
};

mod privacy {
    use pgorm::personal::*;
    use pgorm_test_regime as ledger;

    #[derive(Recipient, ledger::Recipient)]
    #[pgorm(kind = Processor, countries = ["AU"])]
    #[ledger(vetted = false)]
    pub struct Hosting;

    #[derive(Activity, ledger::Activity)]
    #[pgorm(
        purposes = ["placement"],
        recipients = (Hosting,),
        gate = opt_in,
        automated_decisions = ["placement"],
    )]
    #[ledger(basis = Consent, entry = 7, reviewed)]
    pub struct Placement;

    #[derive(Activity, ledger::Activity)]
    #[pgorm(purposes = ["teaching"], gate = none, automated_decisions = [])]
    #[ledger(basis = Contract, entry = 8)]
    pub struct Teaching;

    #[derive(Hold, ledger::Hold)]
    #[ledger(ground = Claims)]
    pub struct Disputes;

    #[derive(PersonalData, ledger::Category)]
    #[pgorm(
        activity = Placement,
        retain(for = years(2), from = created_at),
        erase = null,
        hold = Disputes,
    )]
    #[ledger(sensitive)]
    pub struct Health;

    #[derive(PersonalData, ledger::Category)]
    #[pgorm(activity = (Placement, Teaching), retain = until_erasure, erase = null)]
    pub struct Contact;
}

fn same<T: PartialEq + Debug>(what: &str, seen: T, expected: T) -> Result<(), String> {
    match seen == expected {
        true => Ok(()),
        false => Err(format!("{what}: {seen:?}, expected {expected:?}")),
    }
}

#[test]
fn the_derives_write_each_declarations_facts() -> Result<(), String> {
    struct Written {
        recipient: RecipientFacts,
        activities: Vec<ActivityFacts<'static>>,
        categories: Vec<CategoryFacts>,
        hold: HoldFacts<'static>,
        json: Vec<String>,
        unconsented: Vec<Option<&'static str>>,
    }
    fn written() -> Written {
        Written {
            recipient: <privacy::Hosting as LedgerRecipient>::FACTS,
            activities: vec![
                <privacy::Placement as LedgerActivity>::FACTS,
                <privacy::Teaching as LedgerActivity>::FACTS,
            ],
            categories: vec![
                <privacy::Health as LedgerCategory>::FACTS,
                <privacy::Contact as LedgerCategory>::FACTS,
            ],
            hold: <privacy::Disputes as LedgerHold>::FACTS,
            json: vec![
                <privacy::Hosting as Under<Ledger>>::facts(),
                <privacy::Placement as Under<Ledger>>::facts(),
                <privacy::Teaching as Under<Ledger>>::facts(),
                <privacy::Health as Under<Ledger>>::facts(),
                <privacy::Contact as Under<Ledger>>::facts(),
                <privacy::Disputes as Under<Ledger>>::facts(),
            ],
            unconsented: vec![
                <<privacy::Health as PersonalData>::Activities as LedgerActivities>::UNCONSENTED,
                <<privacy::Contact as PersonalData>::Activities as LedgerActivities>::UNCONSENTED,
            ],
        }
    }
    fn as_written(
        Written {
            recipient,
            activities,
            categories,
            hold,
            json,
            unconsented,
        }: Written,
    ) -> Result<(), String> {
        same(
            "the recipient's facts",
            recipient,
            RecipientFacts {
                vetted: Some(false),
            },
        )?;
        same(
            "the activities' facts",
            activities,
            vec![
                ActivityFacts {
                    basis: Some("Consent"),
                    entry: Some(7),
                    reviewed: true,
                },
                ActivityFacts {
                    basis: Some("Contract"),
                    entry: Some(8),
                    reviewed: false,
                },
            ],
        )?;
        same(
            "the categories' facts",
            categories,
            vec![
                CategoryFacts { sensitive: true },
                CategoryFacts { sensitive: false },
            ],
        )?;
        same(
            "the hold's facts",
            hold,
            HoldFacts {
                ground: Some("Claims"),
            },
        )?;
        same(
            "the facts as JSON",
            json,
            [
                r#"{"vetted":false}"#,
                r#"{"basis":"Consent","entry":7,"reviewed":true}"#,
                r#"{"basis":"Contract","entry":8,"reviewed":false}"#,
                r#"{"sensitive":true}"#,
                r#"{"sensitive":false}"#,
                r#"{"ground":"Claims"}"#,
            ]
            .map(str::to_owned)
            .to_vec(),
        )?;
        same(
            "each category's first activity not resting on consent",
            unconsented,
            vec![None, Some("teaching")],
        )
    }
    as_written(written())
}
