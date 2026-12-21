use std::num::NonZeroU64;

use pgorm::entity::prelude::*;
use pgorm::{DatabaseConnection, Paginate};
use pgorm_guide_support::privacy::{
    customer,
    declared::{CustomerId, Newsletter},
};

#[derive(Debug, PartialModel)]
#[pgorm(entity = customer::Entity)]
struct CustomerWithName {
    id: CustomerId,
    name: Option<String>,
    email: Option<String>,
}

async fn purpose_violations(db: &DatabaseConnection, am: customer::ActiveModel) {
    let _ = customer::Entity::find_for(&Newsletter).all(db).await;
    let _ = customer::Entity::find_for(&Newsletter).one(db).await;
    let _ = customer::Entity::find_for(&Newsletter).one_opt(db).await;
    let _ = customer::Entity::find_for(&Newsletter).stream(db).await;
    let _ = customer::Entity::find_for(&Newsletter).paginate(db, NonZeroU64::MIN);
    let _ = customer::Entity::find_for(&Newsletter).cursor_by(customer::Column::Id);
    let _ = customer::Entity::graph_for(&Newsletter);
    let _ = customer::Entity::find_for(&Newsletter).into_partial_model::<CustomerWithName>();
    let _ = am.clone().insert_for(&Newsletter, db).await;
    let _ = am.clone().update_for(&Newsletter, db).await;
    let _ = Insert::one_for(&Newsletter, am.clone())
        .exec_returning_model(db)
        .await;
    if let Ok(update) = Update::one_for(&Newsletter, am) {
        let _ = update.exec_returning_model(db).await;
    }
    let _ = Update::many_for(&Newsletter, customer::Entity)
        .exec_returning_models(db)
        .await;
}

fn main() {
    drop(purpose_violations);
}
