use pgorm::{Error, ReadOnlyConnection, ReadOnlyPool};
use pgorm_migration::{Migration, Migrator};

struct EmptyMigrator;

#[async_trait::async_trait]
impl Migrator for EmptyMigrator {
    fn migrations(&self) -> Vec<Box<dyn Migration>> {
        Vec::new()
    }
}

async fn install_on_read_only(db: &ReadOnlyConnection) -> Result<(), Error> {
    EmptyMigrator.install(db).await
}

async fn adopt_on_read_only(db: &ReadOnlyConnection) -> Result<(), Error> {
    EmptyMigrator.adopt_legacy_ledger(db).await
}

async fn up_on_read_only_pool(pool: ReadOnlyPool) -> Result<(), Error> {
    EmptyMigrator.up(pool, None).await
}

fn main() {
    let _ = (install_on_read_only, adopt_on_read_only, up_on_read_only_pool);
}
