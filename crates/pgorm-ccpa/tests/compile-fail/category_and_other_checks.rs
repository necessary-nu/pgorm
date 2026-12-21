use pgorm::personal::*;
use pgorm_ccpa as ccpa;

#[derive(Recipient, ccpa::Recipient)]
#[pgorm(kind = Processor, countries = ["US"])]
pub struct MissingRecipientKind;

#[derive(Recipient, ccpa::Recipient)]
#[pgorm(kind = Processor, countries = ["US"])]
#[ccpa(kind = Processor)]
pub struct BadRecipientKind;

#[derive(Activity, ccpa::Activity)]
#[pgorm(purposes = ["ops"], gate = none, automated_decisions = [])]
#[ccpa(business_purposes = [PerformingServices], sold = false, shared = false)]
pub struct NoSensitiveUse;

#[derive(Activity, ccpa::Activity)]
#[pgorm(purposes = ["profiling"], gate = none, automated_decisions = [])]
#[ccpa(
    business_purposes = [InternalResearch],
    sold = false,
    shared = false,
    sensitive_use = Beyond,
)]
pub struct UngatedBeyond;

#[derive(PersonalData, ccpa::Category)]
#[pgorm(activity = NoSensitiveUse, retain(for = years(1), from = created_at), erase = null)]
pub struct MissingCategory;

#[derive(PersonalData, ccpa::Category)]
#[pgorm(activity = NoSensitiveUse, retain(for = years(1), from = created_at), erase = null)]
#[ccpa(category = ContactInfo)]
pub struct BadCategory;

#[derive(PersonalData, ccpa::Category)]
#[pgorm(activity = NoSensitiveUse, retain(for = years(1), from = created_at), erase = null)]
#[ccpa(category = Identifiers, sensitive = Medical)]
pub struct BadSensitiveKind;

#[derive(PersonalData, ccpa::Category)]
#[pgorm(activity = NoSensitiveUse, retain(for = years(1), from = created_at), erase = null)]
#[ccpa(category = CustomerRecords, sensitive = Health)]
pub struct SensitiveMissingActivityUse;

#[derive(PersonalData, ccpa::Category)]
#[pgorm(activity = UngatedBeyond, retain(for = years(1), from = created_at), erase = null)]
#[ccpa(category = Geolocation, sensitive = PreciseGeolocation)]
pub struct SensitiveUngatedBeyond;

#[derive(PersonalData, ccpa::Category)]
#[pgorm(activity = NoSensitiveUse, retain = until_erasure, erase = null)]
#[ccpa(category = Identifiers)]
pub struct MissingRetentionCriteria;

#[derive(Hold, ccpa::Hold)]
pub struct MissingException;

#[derive(Hold, ccpa::Hold)]
#[ccpa(exception = TaxLaw)]
pub struct BadException;

fn main() {}
