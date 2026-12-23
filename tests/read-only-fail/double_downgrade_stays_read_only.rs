use pgorm::entity::prelude::*;
use pgorm::tests_cfg::cake;

async fn write_on_double_downgraded_view(db: &DatabaseConnection) -> Result<(), Error> {
    let view = db.read_only().read_only();
    cake::ActiveModel {
        name: set("Lemon"),
        ..Default::default()
    }
    .insert(&view)
    .await?;
    Ok(())
}

async fn write_on_downgraded_read_only(db: &ReadOnlyConnection) -> Result<(), Error> {
    let view = db.read_only();
    cake::ActiveModel {
        name: set("Lemon"),
        ..Default::default()
    }
    .insert(&view)
    .await?;
    Ok(())
}

async fn text_on_downgraded_unchecked(db: &ReadOnlyConnection) -> Result<(), Error> {
    let view = db.unchecked().read_only();
    view.execute("SELECT 1", &[]).await?;
    Ok(())
}

fn main() {
    let _ = (
        write_on_double_downgraded_view,
        write_on_downgraded_read_only,
        text_on_downgraded_unchecked,
    );
}
