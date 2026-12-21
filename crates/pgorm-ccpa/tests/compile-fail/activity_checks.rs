use pgorm::personal::*;
use pgorm_ccpa as ccpa;

#[derive(Activity, ccpa::Activity)]
#[pgorm(purposes = ["ops"], gate = none, automated_decisions = [])]
#[ccpa(sold = false, shared = false)]
pub struct NoPurposes;

#[derive(Activity, ccpa::Activity)]
#[pgorm(purposes = ["ops"], gate = none, automated_decisions = [])]
#[ccpa(business_purposes = [BogusPurpose], sold = false, shared = false)]
pub struct BadBusinessPurpose;

#[derive(Activity, ccpa::Activity)]
#[pgorm(purposes = ["ops"], gate = none, automated_decisions = [])]
#[ccpa(business_purposes = [Security], shared = false)]
pub struct MissingSold;

#[derive(Activity, ccpa::Activity)]
#[pgorm(purposes = ["ops"], gate = none, automated_decisions = [])]
#[ccpa(business_purposes = [Security], sold = false)]
pub struct MissingShared;

#[derive(Activity, ccpa::Activity)]
#[pgorm(purposes = ["ads"], gate = none, automated_decisions = [])]
#[ccpa(commercial_purposes = ["selling leads"], sold = true, shared = false)]
pub struct UngatedSale;

#[derive(Activity, ccpa::Activity)]
#[pgorm(purposes = ["ads"], gate = none, automated_decisions = [])]
#[ccpa(commercial_purposes = ["retargeting"], sold = false, shared = true)]
pub struct UngatedSharing;

#[derive(Activity, ccpa::Activity)]
#[pgorm(purposes = ["ads"], gate = none, automated_decisions = [])]
#[ccpa(commercial_purposes = ["ad brokerage"], sold = true, shared = true)]
pub struct UngatedSaleAndSharing;

#[derive(Activity, ccpa::Activity)]
#[pgorm(purposes = ["health"], gate = opt_out, automated_decisions = [])]
#[ccpa(business_purposes = [PerformingServices], sold = false, shared = false, sensitive_use = Unlimited)]
pub struct BadSensitiveUse;

#[derive(Activity, ccpa::Activity)]
#[pgorm(purposes = ["hiring"], gate = opt_out, automated_decisions = ["resume scoring", "interview ranking"])]
#[ccpa(
    business_purposes = [PerformingServices],
    sold = false,
    shared = false,
    significant_decisions = [("resume scoring", Employment)],
)]
pub struct MissingDecision;

#[derive(Activity, ccpa::Activity)]
#[pgorm(purposes = ["ops"], gate = opt_out, automated_decisions = [])]
#[ccpa(
    business_purposes = [PerformingServices],
    sold = false,
    shared = false,
    significant_decisions = [("ghost", Employment)],
)]
pub struct ExtraDecision;

#[derive(Activity, ccpa::Activity)]
#[pgorm(purposes = ["hiring"], gate = opt_out, automated_decisions = ["resume scoring"])]
#[ccpa(
    business_purposes = [PerformingServices],
    sold = false,
    shared = false,
    significant_decisions = [("resume scoring", Employment), ("resume scoring", Housing)],
)]
pub struct DuplicateDecision;

#[derive(Activity, ccpa::Activity)]
#[pgorm(purposes = ["hiring"], gate = opt_out, automated_decisions = ["resume scoring"])]
#[ccpa(
    business_purposes = [PerformingServices],
    sold = false,
    shared = false,
    significant_decisions = [("resume scoring", Major)],
)]
pub struct BadDecisionKind;

#[derive(Activity, ccpa::Activity)]
#[pgorm(purposes = ["lending"], gate = none, automated_decisions = ["loan approval"])]
#[ccpa(
    business_purposes = [PerformingServices],
    sold = false,
    shared = false,
    significant_decisions = [("loan approval", FinancialOrLending)],
)]
pub struct UngatedSignificantDecision;

fn main() {}
