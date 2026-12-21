use pgorm::ValueType;
use pgorm::personal::*;
use pgorm_ccpa as ccpa;

#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueType, Subject)]
#[pgorm(subject(name = "consumer"))]
pub struct ConsumerId(pub i64);

#[derive(Activity)]
#[pgorm(purposes = ["ops"], gate = none, automated_decisions = [])]
pub struct UndecoratedActivity;

#[derive(PersonalData)]
#[pgorm(activity = UndecoratedActivity, retain(for = years(1), from = created_at), erase = null)]
pub struct UndecoratedCategory;

#[derive(Hold)]
pub struct UndecoratedHold;

mod account {
    use pgorm::entity::prelude::*;

    #[derive(Clone, Debug, PartialEq, Entity)]
    #[pgorm(table_name = "account")]
    pub struct Model {
        #[pgorm(primary_key, auto_increment = false)]
        pub id: super::ConsumerId,
        #[pgorm(personal = super::UndecoratedCategory)]
        pub email: Option<String>,
        pub created_at: DateTimeWithTimeZone,
    }

    #[derive(Copy, Clone, Debug, Relation)]
    pub enum Relation {}
}

fn main() {
    let _ = Inventory::<(ccpa::Ccpa,)>::new()
        .functions(FunctionSecurity::Invoker)
        .evidence(Period::Years(2), UndecoratedHold)
        .entity::<account::Entity>();
}
