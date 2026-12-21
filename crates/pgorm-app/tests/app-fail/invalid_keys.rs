use pgorm::personal::*;
use pgorm_app as app;

#[derive(Recipient, app::Recipient)]
#[pgorm(kind = Processor, countries = ["US"])]
#[app(overseas = [("US", Adequacy)])]
pub struct BadGround;

#[derive(Activity, app::Activity)]
#[pgorm(purposes = ["work"], gate = none, automated_decisions = [])]
#[app(purpose = Expected(Indirect), direct_marketing = false)]
pub struct BadRelation;

#[derive(Activity, app::Activity)]
#[pgorm(purposes = ["work"], gate = none, automated_decisions = [])]
#[app(basis = Contract)]
pub struct BadActivityKey;

#[derive(PersonalData, app::Category)]
#[pgorm(activity = BadActivityKey, retain = until_erasure, erase = null)]
#[app(sensitive = ShoeSize, sensitive_collection = Consent)]
pub struct BadSensitiveKind;

#[derive(Hold, app::Hold)]
#[app(reason = Convenience)]
pub struct BadHoldReason;

fn main() {}
