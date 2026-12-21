use pgorm::personal::*;
use pgorm_gdpr as gdpr;

#[derive(Recipient, gdpr::Recipient)]
#[pgorm(kind = Processor, countries = ["DE"])]
#[gdpr(transfers = [("US", StandardClauses)])]
pub struct UnlistedCountry;

#[derive(Recipient, gdpr::Recipient)]
#[pgorm(kind = Processor, countries = ["DE"])]
#[gdpr(transfers = [("DE", Adequacy)])]
pub struct EeaNotThirdCountry;

#[derive(Recipient, gdpr::Recipient)]
#[pgorm(kind = Processor, countries = ["GB"])]
#[uk_gdpr(transfers = [("GB", Adequacy)])]
pub struct UkNotThirdCountry;

#[derive(Recipient, gdpr::Recipient)]
#[pgorm(kind = Processor, countries = ["US"])]
pub struct MissingEuTransfer;

#[derive(Recipient, gdpr::Recipient)]
#[pgorm(kind = Processor, countries = ["DE"])]
#[uk_gdpr]
pub struct MissingUkTransfer;

#[derive(Recipient, gdpr::Recipient)]
#[pgorm(kind = Processor, countries = ["US"])]
#[gdpr(transfers = [("US", Idta)])]
pub struct UkSafeguardInEu;

#[derive(Recipient, gdpr::Recipient)]
#[pgorm(kind = Processor, countries = ["US"])]
#[uk_gdpr(transfers = [("US", StandardClauses)])]
pub struct EuSafeguardInUk;

#[derive(Recipient, gdpr::Recipient)]
#[pgorm(kind = ThirdParty, countries = ["FR"])]
#[gdpr(organisation = Idta)]
pub struct InvalidOrgSafeguard;

#[derive(Recipient, gdpr::Recipient)]
#[pgorm(kind = Processor, countries = ["US"])]
#[gdpr(transfers = [("US", Adequacy), ("US", Derogation)])]
pub struct DuplicateTransfer;

fn main() {}
