use pgorm::personal::{Declaration, Inventory, Period, Regime, Regimes, Under};
use pgorm_test_regime::Ledger;

pub struct Audit;

impl Regime for Audit {
    const NAME: &'static str = "audit";

    fn refusals(_: Declaration<'_>, _: &str) -> Vec<String> {
        Vec::new()
    }

    fn check<R: Regimes, Cx: pgorm::ScopeContext>(_: &Inventory<R, Cx>) -> Vec<String> {
        Vec::new()
    }
}

mod privacy {
    use pgorm::ValueType;
    use pgorm::personal::*;
    use pgorm_test_regime as ledger;

    #[derive(Clone, Copy, Debug, PartialEq, Eq, ValueType, Subject)]
    pub struct EducatorId(pub i64);

    #[derive(Recipient, ledger::Recipient)]
    #[pgorm(kind = Processor, countries = ["AU"])]
    #[ledger(vetted = true)]
    pub struct Hosting;

    #[derive(Activity, ledger::Activity)]
    #[pgorm(purposes = ["teaching"], recipients = (Hosting,), gate = none, automated_decisions = [])]
    #[ledger(basis = Contract, entry = 1)]
    pub struct Teaching;

    #[derive(Hold)]
    pub struct TaxRecords;

    #[derive(PersonalData, ledger::Category)]
    #[pgorm(
        activity = Teaching,
        retain(for = years(6), from = created_at),
        erase = null,
        hold = TaxRecords,
    )]
    pub struct Invoice;
}

impl Under<Audit> for privacy::Hosting {
    fn facts() -> String {
        "{}".to_owned()
    }
}

impl Under<Audit> for privacy::Invoice {
    fn facts() -> String {
        "{}".to_owned()
    }
}

mod invoice {
    use pgorm::entity::prelude::*;

    #[derive(Clone, Debug, PartialEq, Entity)]
    #[pgorm(table_name = "invoice")]
    pub struct Model {
        #[pgorm(primary_key)]
        pub id: i32,
        pub educator_id: super::privacy::EducatorId,
        #[pgorm(personal = super::privacy::Invoice)]
        pub amount: Option<i64>,
        pub created_at: jiff::Timestamp,
    }

    #[derive(Copy, Clone, Debug, Relation)]
    pub enum Relation {}
}

fn main() {
    let _ = Inventory::<(Ledger, Audit)>::new().entity::<invoice::Entity>();
    let _ = Inventory::<(Ledger,)>::new().evidence(Period::Years(3), privacy::TaxRecords);
}
