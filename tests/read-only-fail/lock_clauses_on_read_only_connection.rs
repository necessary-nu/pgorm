use pgorm::entity::prelude::*;
use pgorm::pgorm_query::{LockBehavior, LockType};
use pgorm::tests_cfg::cake;

async fn for_update(db: &ReadOnlyConnection) -> Result<(), Error> {
    cake::Entity::find().lock_exclusive().all(db).await?;
    Ok(())
}

async fn for_no_key_update(db: &ReadOnlyConnection) -> Result<(), Error> {
    cake::Entity::find()
        .lock(LockType::NoKeyUpdate)
        .one(db)
        .await?;
    Ok(())
}

async fn for_share(db: &ReadOnlyConnection) -> Result<(), Error> {
    cake::Entity::find().lock_shared().all(db).await?;
    Ok(())
}

async fn for_key_share(db: &ReadOnlyConnection) -> Result<(), Error> {
    cake::Entity::find()
        .lock(LockType::KeyShare)
        .one_opt(db)
        .await?;
    Ok(())
}

async fn with_behavior(db: &ReadOnlyConnection) -> Result<(), Error> {
    cake::Entity::find()
        .lock_with_behavior(LockType::Update, LockBehavior::SkipLocked)
        .all(db)
        .await?;
    Ok(())
}

fn main() {
    let _ = (
        for_update,
        for_no_key_update,
        for_share,
        for_key_share,
        with_behavior,
    );
}
