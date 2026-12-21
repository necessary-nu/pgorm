use pgorm::personal::*;
use pgorm_app as app;

#[derive(Activity, app::Activity)]
#[pgorm(purposes = ["work"], gate = none, automated_decisions = [])]
pub struct Bare;

#[derive(Activity, app::Activity)]
#[pgorm(purposes = ["work"], gate = none, automated_decisions = [])]
#[app(purpose = Consent, direct_marketing = false)]
pub struct ConsentNone;

#[derive(Activity, app::Activity)]
#[pgorm(purposes = ["work"], gate = opt_out, automated_decisions = [])]
#[app(purpose = Consent, direct_marketing = false)]
pub struct ConsentOptOut;

#[derive(Activity, app::Activity)]
#[pgorm(purposes = ["promo"], gate = none, automated_decisions = [])]
#[app(purpose = Primary, direct_marketing = true)]
pub struct DmNone;

fn main() {}
