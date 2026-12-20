use pgorm::personal::*;
use pgorm_test_regime as ledger;

#[derive(Activity, ledger::Activity)]
#[pgorm(purposes = ["teaching"], gate = none, automated_decisions = [])]
#[ledger(basis = Contract, entry = 1, purpose = "teaching")]
pub struct Misspelt;

#[derive(PersonalData, ledger::Category)]
#[pgorm(activity = Misspelt, retain = until_erasure, erase = null)]
#[ledger(sensitive = true)]
pub struct Flagged;

fn main() {}
