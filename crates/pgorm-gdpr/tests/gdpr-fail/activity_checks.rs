use pgorm::personal::*;
use pgorm_gdpr as gdpr;

#[derive(Activity, gdpr::Activity)]
#[pgorm(purposes = ["billing"], gate = none, automated_decisions = [])]
#[gdpr(direct_marketing = false)]
pub struct MissingBasis;

#[derive(Activity, gdpr::Activity)]
#[pgorm(purposes = ["billing"], gate = none, automated_decisions = [])]
#[gdpr(basis = Contract)]
pub struct MissingDirectMarketing;

#[derive(Activity, gdpr::Activity)]
#[pgorm(purposes = ["fraud"], gate = none, automated_decisions = [])]
#[gdpr(basis = RecognisedLegitimateInterest, direct_marketing = false)]
pub struct UkBasisInEu;

#[derive(Activity, gdpr::Activity)]
#[pgorm(purposes = ["newsletter"], gate = none, automated_decisions = [])]
#[gdpr(basis = Consent, direct_marketing = false)]
pub struct ConsentUngated;

#[derive(Activity, gdpr::Activity)]
#[pgorm(purposes = ["newsletter"], gate = opt_out, automated_decisions = [])]
#[gdpr(basis = Consent, direct_marketing = false)]
pub struct ConsentOptOut;

#[derive(Activity, gdpr::Activity)]
#[pgorm(purposes = ["promos"], gate = none, automated_decisions = [])]
#[gdpr(basis = LegitimateInterests, direct_marketing = true)]
pub struct DirectMarketingUngated;

#[derive(Activity, gdpr::Activity)]
#[pgorm(purposes = ["scoring"], gate = none, automated_decisions = ["credit limit"])]
#[gdpr(basis = Contract, direct_marketing = false)]
pub struct AutomatedMissingGround;

#[derive(Activity, gdpr::Activity)]
#[pgorm(purposes = ["scoring"], gate = none, automated_decisions = ["credit limit"])]
#[gdpr(basis = Contract, direct_marketing = false, automated = ExplicitConsent)]
pub struct AutomatedConsentUngated;

#[derive(Activity, gdpr::Activity)]
#[pgorm(purposes = ["billing"], gate = none, automated_decisions = [])]
#[gdpr(basis = Contract, direct_marketing = false, automated = Contract)]
pub struct AutomatedWithoutDecisions;

#[derive(Activity, gdpr::Activity)]
#[pgorm(purposes = ["scoring"], gate = none, automated_decisions = ["credit limit"])]
#[gdpr(basis = Contract, direct_marketing = false, automated = AuthorisedByLaw(""))]
pub struct AutomatedEmptyLaw;

#[derive(Activity, gdpr::Activity)]
#[pgorm(purposes = ["health"], gate = none, automated_decisions = [])]
#[gdpr(basis = Contract, special = ExplicitConsent, direct_marketing = false)]
pub struct SpecialExplicitConsentUngated;

#[derive(Activity, gdpr::Activity)]
#[pgorm(purposes = ["vetting"], gate = none, automated_decisions = [])]
#[gdpr(basis = LegalObligation, criminal = AuthorisedByLaw(""), direct_marketing = false)]
pub struct CriminalEmptyLaw;

#[derive(Activity, gdpr::Activity)]
#[pgorm(
    purposes = ["billing"],
    gate = none,
    automated_decisions = [],
    when_restricted = continue,
)]
#[gdpr(basis = LegalObligation, direct_marketing = false)]
pub struct RestrictedMissingGround;

#[derive(Activity, gdpr::Activity)]
#[pgorm(
    purposes = ["billing"],
    gate = opt_out,
    automated_decisions = [],
    when_restricted = continue,
)]
#[gdpr(basis = Contract, direct_marketing = false, restricted = Consent)]
pub struct RestrictedConsentNotOptIn;

fn main() {}
