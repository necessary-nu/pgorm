use pgorm::personal::{Inventory, Period};
use pgorm_gdpr::{Gdpr, UkGdpr};

mod privacy {
    use pgorm::ValueType;
    use pgorm::personal::*;
    use pgorm_gdpr as gdpr;

    #[derive(Clone, Copy, Debug, PartialEq, Eq, ValueType, Subject)]
    pub struct CustomerId(pub i64);

    #[derive(Recipient, gdpr::Recipient)]
    #[pgorm(kind = Processor, countries = ["GB"])]
    #[uk_gdpr]
    pub struct UkHosting;

    #[derive(Recipient, gdpr::Recipient)]
    #[pgorm(kind = Processor, countries = ["DE"])]
    pub struct EuHosting;

    #[derive(Activity, gdpr::Activity)]
    #[pgorm(
        purposes = ["fraud checks"],
        recipients = (UkHosting,),
        gate = none,
        automated_decisions = [],
    )]
    #[uk_gdpr(basis = RecognisedLegitimateInterest, direct_marketing = false)]
    pub struct UkFraud;

    #[derive(Activity, gdpr::Activity)]
    #[pgorm(
        purposes = ["hosting"],
        recipients = (EuHosting,),
        gate = none,
        automated_decisions = [],
    )]
    #[gdpr(basis = Contract, direct_marketing = false)]
    pub struct EuOrder;

    #[derive(Hold, gdpr::Hold)]
    #[uk_gdpr(ground = LegalObligation)]
    pub struct UkHold;

    #[derive(PersonalData, gdpr::Category)]
    #[pgorm(activity = UkFraud, retain = until_erasure, erase = null)]
    #[uk_gdpr]
    pub struct UkFraudSignal;

    #[derive(PersonalData, gdpr::Category)]
    #[pgorm(activity = EuOrder, retain = until_erasure, erase = null)]
    pub struct EuName;
}

mod uk_record {
    use pgorm::entity::prelude::*;

    #[derive(Clone, Debug, PartialEq, Entity)]
    #[pgorm(table_name = "uk_record")]
    pub struct Model {
        #[pgorm(primary_key, auto_increment = false)]
        pub id: super::privacy::CustomerId,
        #[pgorm(personal = super::privacy::UkFraudSignal)]
        pub signal: Option<String>,
    }

    #[derive(Copy, Clone, Debug, Relation)]
    pub enum Relation {}
}

mod eu_record {
    use pgorm::entity::prelude::*;

    #[derive(Clone, Debug, PartialEq, Entity)]
    #[pgorm(table_name = "eu_record")]
    pub struct Model {
        #[pgorm(primary_key, auto_increment = false)]
        pub id: super::privacy::CustomerId,
        #[pgorm(personal = super::privacy::EuName)]
        pub name: Option<String>,
    }

    #[derive(Copy, Clone, Debug, Relation)]
    pub enum Relation {}
}

fn main() {
    // UK-only declarations carry no Gdpr facts and are refused by Inventory<(Gdpr,)>.
    let _ = Inventory::<(Gdpr,)>::new().entity::<uk_record::Entity>();
    let _ = Inventory::<(Gdpr,)>::new().evidence(Period::Years(3), privacy::UkHold);

    // An EU-only recipient (DE with no UK transfer) is refused by Inventory<(UkGdpr,)>.
    let _ = Inventory::<(UkGdpr,)>::new().entity::<eu_record::Entity>();
}
