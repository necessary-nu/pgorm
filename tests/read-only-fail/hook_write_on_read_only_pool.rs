use pgorm::entity::prelude::*;
use pgorm::tests_cfg::cake;
use pgorm::{Config, Hook, HookConnection, HookError, ReadOnlyHook, connect_read_only_with_builder};

fn write_in_read_only_hook(config: Config) -> Result<(), Error> {
    let _pool = connect_read_only_with_builder(config, |builder| {
        builder.post_create(ReadOnlyHook::async_fn(|db, _| {
            Box::pin(async move {
                let fail = |e: Error| HookError::message(e.to_string());
                cake::ActiveModel {
                    name: set("Lemon"),
                    ..Default::default()
                }
                .insert(&db)
                .await
                .map_err(fail)?;
                db.batch_execute("DELETE FROM cake").await.map_err(fail)?;
                db.execute("DELETE FROM cake", &[]).await.map_err(fail)?;
                Ok(())
            })
        }))
    })?;
    Ok(())
}

fn plain_hook_rejected(config: Config) -> Result<(), Error> {
    let _pool = connect_read_only_with_builder(config, |builder| {
        builder.post_create(Hook::async_fn(|client, _| {
            Box::pin(async move {
                let _db = HookConnection::new(client);
                Ok(())
            })
        }))
    })?;
    Ok(())
}

fn main() {
    let _ = (write_in_read_only_hook, plain_hook_rejected);
}
