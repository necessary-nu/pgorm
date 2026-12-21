use pgorm::personal::*;
use pgorm_app as app;

#[derive(Recipient, app::Recipient)]
#[pgorm(kind = Processor, countries = ["AU"])]
#[app(overseas = [("US", ReasonableSteps)])]
pub struct Unlisted;

#[derive(Recipient, app::Recipient)]
#[pgorm(kind = Processor, countries = ["AU"])]
#[app(overseas = [("AU", ReasonableSteps)])]
pub struct AustraliaListed;

#[derive(Recipient, app::Recipient)]
#[pgorm(kind = Processor, countries = ["AU", "US"])]
pub struct MissingGround;

#[derive(Recipient, app::Recipient)]
#[pgorm(kind = Processor, countries = ["US"])]
#[app(overseas = [("US", ReasonableSteps), ("US", SimilarLaw)])]
pub struct DuplicateCountry;

fn main() {}
