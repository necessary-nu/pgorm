use pgorm::entity::prelude::*;
use pgorm::personal::*;
use pgorm::pipeline::Pipeline;
use pgorm::tests_cfg::scoped::Member;
use pgorm_guide_support::privacy::{
    customer,
    declared::{BakeryId, CustomerId, Hosting},
};

#[derive(Activity)]
#[pgorm(
    purposes = ["analytics"],
    recipients = (Hosting,),
    gate = opt_out,
    automated_decisions = [],
)]
pub struct Analytics;

#[derive(Activity)]
#[pgorm(
    purposes = ["profiling"],
    recipients = (Hosting,),
    gate = opt_in,
    automated_decisions = [],
)]
pub struct Profiling;

#[derive(Activity)]
#[pgorm(
    purposes = ["operations"],
    recipients = (Hosting,),
    gate = none,
    automated_decisions = [],
)]
pub struct Ops;

#[derive(PersonalData)]
#[pgorm(
    label = "Activity log",
    activity = Analytics,
    retain = until_erasure,
    erase = null,
)]
pub struct ActivityLog;

#[derive(PersonalData)]
#[pgorm(
    label = "Derived score",
    source = derived,
    activity = (Ops, Profiling),
    retain = until_erasure,
    erase = null,
)]
pub struct DerivedScore;

#[derive(PersonalData)]
#[pgorm(
    label = "Ops note",
    activity = Ops,
    retain = until_erasure,
    erase = null,
)]
pub struct OpsNote;

mod analytics_row {
    use super::*;

    #[derive(Clone, Debug, PartialEq, Eq, Entity)]
    #[pgorm(table_name = "analytics_row")]
    pub struct Model {
        #[pgorm(primary_key)]
        pub id: i32,
        pub customer_id: CustomerId,
        #[pgorm(personal = ActivityLog)]
        pub event: Option<String>,
    }

    #[derive(Copy, Clone, Debug, Relation)]
    pub enum Relation {}
}

mod derived_row {
    use super::*;

    #[derive(Clone, Debug, PartialEq, Eq, Entity)]
    #[pgorm(table_name = "derived_row")]
    pub struct Model {
        #[pgorm(primary_key)]
        pub id: i32,
        pub customer_id: CustomerId,
        #[pgorm(personal = DerivedScore)]
        pub score: Option<i32>,
    }

    #[derive(Copy, Clone, Debug, Relation)]
    pub enum Relation {}
}

mod explicit_gated {
    use super::*;

    #[derive(Clone, Debug, PartialEq, Eq, Entity)]
    #[pgorm(table_name = "explicit_gated", gated)]
    pub struct Model {
        #[pgorm(primary_key)]
        pub id: i32,
        pub customer_id: CustomerId,
        #[pgorm(personal = OpsNote)]
        pub note: Option<String>,
    }

    #[derive(Copy, Clone, Debug, Relation)]
    pub enum Relation {}
}

#[derive(ScopeContext)]
struct TwoActivities {
    #[pgorm(activity)]
    first: Ops,
    #[pgorm(activity)]
    second: Analytics,
}

struct NotAnActivity;

#[derive(ScopeContext)]
struct BadActivityField {
    #[pgorm(activity)]
    act: NotAnActivity,
}

fn plain_forms(bakery: &BakeryId, member: &Member, am: customer::ActiveModel) {
    // opt_in gated entity (`customer`)
    let _ = customer::Entity::find();
    let _ = customer::Entity::find_by_id(CustomerId(1));
    let _ = customer::Entity::graph();
    let _ = Insert::one(am.clone());
    let _ = Update::one(am.clone());
    let _ = Update::many(customer::Entity);
    let _ = Delete::one(am);
    let _ = Delete::many(customer::Entity);
    let _ = Pipeline::from(customer::Entity);
    // _for under contexts with no activity
    let _ = customer::Entity::find_for(bakery);
    let _ = customer::Entity::find_for(member);

    // opt_out gated entity
    let _ = analytics_row::Entity::find();
    // derived + opt_in gated entity
    let _ = derived_row::Entity::find();
    // explicitly #[pgorm(gated)] entity
    let _ = explicit_gated::Entity::find();
    let _ = explicit_gated::Entity::find_for(bakery);
}

fn main() {
    drop(plain_forms);
}
