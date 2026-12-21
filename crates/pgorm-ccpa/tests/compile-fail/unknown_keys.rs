use pgorm::personal::*;
use pgorm_ccpa as ccpa;

#[derive(Recipient, ccpa::Recipient)]
#[pgorm(kind = Processor, countries = ["US"])]
#[ccpa(contract = true)]
pub struct UnknownRecipientKey;

#[derive(Activity, ccpa::Activity)]
#[pgorm(purposes = ["ops"], gate = none, automated_decisions = [])]
#[ccpa(business_purposes = [Security], sold = false, shared = false, basis = Contract)]
pub struct UnknownActivityKey;

#[derive(PersonalData, ccpa::Category)]
#[pgorm(activity = UnknownActivityKey, retain(for = years(1), from = created_at), erase = null)]
#[ccpa(category = Identifiers, portable = true)]
pub struct UnknownCategoryKey;

#[derive(Hold, ccpa::Hold)]
#[ccpa(ground = Law)]
pub struct UnknownHoldKey;

fn main() {}
