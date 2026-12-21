use pgorm::personal::*;
use pgorm_gdpr as gdpr;

#[derive(Recipient, gdpr::Recipient)]
#[pgorm(kind = Processor, countries = ["DE"])]
#[gdpr(vetted = true)]
pub struct UnknownRecipientKey;

#[derive(Activity, gdpr::Activity)]
#[pgorm(purposes = ["billing"], gate = none, automated_decisions = [])]
#[gdpr(basis = Contract, direct_marketing = false, extra = 1)]
pub struct UnknownActivityKey;

#[derive(Activity, gdpr::Activity)]
#[pgorm(purposes = ["billing"], gate = none, automated_decisions = [])]
#[gdpr(basis = Contract, direct_marketing = false)]
pub struct ValidAct;

#[derive(PersonalData, gdpr::Category)]
#[pgorm(activity = ValidAct, retain = until_erasure, erase = null)]
#[gdpr(criminal = true)]
pub struct CriminalFlagWithValue;

#[derive(Hold, gdpr::Hold)]
#[gdpr(reason = LegalObligation)]
pub struct UnknownHoldKey;

fn main() {}
