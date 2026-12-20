use pgorm::personal::*;
use pgorm_test_regime as ledger;

#[derive(Recipient, ledger::Recipient)]
#[pgorm(kind = Processor, countries = ["AU"])]
pub struct Unvetted;

#[derive(Activity, ledger::Activity)]
#[pgorm(purposes = ["newsletter"], gate = none, automated_decisions = [])]
#[ledger(basis = Consent, entry = 1)]
pub struct Consented;

#[derive(Activity, ledger::Activity)]
#[pgorm(purposes = ["matching"], gate = none, automated_decisions = ["placement"])]
#[ledger(basis = Contract, entry = 2)]
pub struct Unreviewed;

#[derive(Activity, ledger::Activity)]
#[pgorm(purposes = ["teaching"], gate = none, automated_decisions = [])]
#[ledger(entry = 3)]
pub struct Unbased;

#[derive(Activity, ledger::Activity)]
#[pgorm(purposes = ["teaching"], gate = none, automated_decisions = [])]
#[ledger(basis = Whim, entry = 4)]
pub struct Whimsical;

#[derive(Activity, ledger::Activity)]
#[pgorm(purposes = ["teaching"], gate = none, automated_decisions = [])]
#[ledger(basis = Duty)]
pub struct Unentered;

#[derive(Activity, ledger::Activity)]
#[pgorm(purposes = ["teaching"], gate = none, automated_decisions = [])]
#[ledger(basis = Contract, entry = 5)]
pub struct Contracted;

#[derive(PersonalData, ledger::Category)]
#[pgorm(activity = Contracted, retain = until_erasure, erase = null)]
#[ledger(sensitive)]
pub struct HealthNote;

#[derive(Hold, ledger::Hold)]
pub struct Groundless;

fn main() {}
