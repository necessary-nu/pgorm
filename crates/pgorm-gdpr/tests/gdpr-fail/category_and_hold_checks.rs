use pgorm::personal::*;
use pgorm_gdpr as gdpr;

#[derive(Hold, gdpr::Hold)]
pub struct HoldWithoutGround;

#[derive(Hold, gdpr::Hold)]
#[gdpr(ground = Convenience)]
pub struct HoldInvalidGround;

#[derive(Activity, gdpr::Activity)]
#[pgorm(purposes = ["care"], gate = none, automated_decisions = [])]
#[gdpr(basis = Contract, direct_marketing = false)]
pub struct PlainActivity;

#[derive(Activity, gdpr::Activity)]
#[pgorm(purposes = ["triage"], gate = none, automated_decisions = ["priority"])]
#[gdpr(
    basis = Contract,
    special = HealthOrSocialCare,
    direct_marketing = false,
    automated = Contract,
)]
pub struct AutomatedHealthCare;

#[derive(Activity, gdpr::Activity)]
#[pgorm(purposes = ["care"], gate = none, automated_decisions = [])]
#[gdpr(basis = Contract, special = HealthOrSocialCare, direct_marketing = false)]
#[uk_gdpr(basis = Contract, direct_marketing = false)]
pub struct UkForgotSpecial;

#[derive(PersonalData, gdpr::Category)]
#[pgorm(activity = PlainActivity, retain = until_erasure, erase = null)]
#[gdpr(special = Health, criminal)]
pub struct BothSpecialAndCriminal;

#[derive(PersonalData, gdpr::Category)]
#[pgorm(activity = PlainActivity, retain = until_erasure, erase = null)]
#[gdpr(special = Health)]
pub struct SpecialWithoutCondition;

#[derive(PersonalData, gdpr::Category)]
#[pgorm(activity = PlainActivity, retain = until_erasure, erase = null)]
#[gdpr(criminal)]
pub struct CriminalWithoutAuthority;

#[derive(PersonalData, gdpr::Category)]
#[pgorm(activity = AutomatedHealthCare, retain = until_erasure, erase = null)]
#[gdpr(special = Health)]
pub struct AutomatedSpecialDisallowed;

#[derive(PersonalData, gdpr::Category)]
#[pgorm(activity = UkForgotSpecial, retain = until_erasure, erase = null)]
#[gdpr(special = Health)]
pub struct UkActivityMissingSpecial;

fn main() {}
