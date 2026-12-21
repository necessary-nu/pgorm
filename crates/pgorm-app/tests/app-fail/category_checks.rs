use pgorm::personal::*;
use pgorm_app as app;

#[derive(Activity, app::Activity)]
#[pgorm(purposes = ["work"], gate = none, automated_decisions = [])]
#[app(purpose = Primary, direct_marketing = false)]
pub struct PrimaryAct;

#[derive(Activity, app::Activity)]
#[pgorm(purposes = ["aux"], gate = none, automated_decisions = [])]
#[app(purpose = Expected(Related), direct_marketing = false)]
pub struct RelatedAct;

#[derive(Activity, app::Activity)]
#[pgorm(purposes = ["promo"], gate = opt_out, automated_decisions = [])]
#[app(purpose = Primary, direct_marketing = true)]
pub struct PromoOptOut;

#[derive(PersonalData, app::Category)]
#[pgorm(activity = PrimaryAct, retain = until_erasure, erase = null)]
#[app(sensitive = Health)]
pub struct NoCollection;

#[derive(PersonalData, app::Category)]
#[pgorm(activity = PrimaryAct, retain = until_erasure, erase = null)]
#[app(sensitive_collection = Consent)]
pub struct NotSensitive;

#[derive(PersonalData, app::Category)]
#[pgorm(activity = PrimaryAct, retain = until_erasure, erase = null)]
#[app(sensitive = Health, sensitive_collection = Exception("  "))]
pub struct EmptyException;

#[derive(PersonalData, app::Category)]
#[pgorm(
    activity = PrimaryAct,
    retain = until_erasure,
    erase = null,
    source = third_party("broker"),
)]
pub struct ThirdPartyCat;

#[derive(PersonalData, app::Category)]
#[pgorm(activity = RelatedAct, retain = until_erasure, erase = null)]
#[app(sensitive = Health, sensitive_collection = Consent)]
pub struct SensitiveRelated;

#[derive(PersonalData, app::Category)]
#[pgorm(activity = (PrimaryAct, PromoOptOut), retain = until_erasure, erase = null)]
#[app(sensitive = Health, sensitive_collection = Consent)]
pub struct SensitiveMarketing;

fn main() {}
