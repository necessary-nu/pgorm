use pgorm::entity::prelude::*;
use pgorm::pgorm_query::LockType;
use pgorm::tests_cfg::cake;

async fn on_unchecked(db: &ReadOnlyConnection) -> Result<(), Error> {
    cake::Entity::find()
        .lock_exclusive()
        .all(&db.unchecked())
        .await?;
    Ok(())
}

async fn projected_selector(db: &ReadOnlyConnection) -> Result<(), Error> {
    cake::Entity::find()
        .select(cake::Column::Name)
        .lock_shared()
        .into_tuple::<(String,)>()
        .all(db)
        .await?;
    Ok(())
}

async fn locked_cursor(db: &ReadOnlyConnection) -> Result<(), Error> {
    let mut cursor = cake::Entity::find()
        .cursor_by(cake::Column::Id)
        .lock(LockType::KeyShare);
    cursor.all(db).await?;
    Ok(())
}

async fn locked_paginate(db: &ReadOnlyConnection) -> Result<(), Error> {
    cake::Entity::find().lock_exclusive().count(db).await?;
    Ok(())
}

fn main() {
    let _ = (on_unchecked, projected_selector, locked_cursor, locked_paginate);
}
