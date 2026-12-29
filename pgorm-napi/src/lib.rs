//! pgorm from Node.js and Deno, through Node-API.
//!
//! The addon is a Neon cdylib that both runtimes load as a `.node` file;
//! `lib/pgorm.js` loads it and hands it the error and value classes, and
//! `lib/index.js`, which re-exports that module, is what JavaScript imports.
//! pgorm's asynchronous work runs on one tokio runtime per
//! process ([`runtime`]), and each result crosses back to JavaScript by
//! settling a promise on the instance's JavaScript thread.

mod budget;
mod codec;
mod codegen;
mod connect;
mod decode;
mod disjoint;
pub mod entities;
mod errors;
mod migration_file;
mod models;
mod one_of;
mod params;
mod personal;
#[cfg(debug_assertions)]
mod probes;
mod raw;
mod rows;
mod runtime;
mod scopes;
mod settle;
mod statements;
mod values;

use neon::prelude::*;

pub use entities::{GraphSlots, RegistrationError, Registry};

/// The addon's own module, with no registered entity: what `lib/pgorm.js`
/// loads unless an application builds a module of its own around
/// [`install`].
// [spec:pgorm:def:napi.api+1]
// [spec:pgorm:req:bindings.optional]
// [spec:pgorm:req:napi.loading+1]
#[cfg(feature = "standalone-module")]
#[neon::main]
fn main(mut cx: ModuleContext) -> NeonResult<()> {
    install(&mut cx, Registry::default())
}

/// Install the binding's whole API, and `registry`'s entities and graphs,
/// into one module: what an application's own `#[neon::main]` calls, having
/// registered its entities, in a crate that depends on this one without its
/// `standalone-module` feature.
// [spec:pgorm:req:bindings.entities+6]
// [spec:pgorm:req:napi.application+2]
pub fn install(cx: &mut ModuleContext, registry: Registry) -> NeonResult<()> {
    runtime::runtime(cx)?;
    cx.export_function("setErrorFactory", errors::set_error_factory)?;
    cx.export_function("setCodec", codec::set_codec)?;
    connect::export(cx)?;
    budget::export(cx)?;
    values::export(cx)?;
    statements::export(cx)?;
    models::export(cx)?;
    scopes::export(cx)?;
    personal::export(cx)?;
    entities::install(cx, registry)?;
    disjoint::export(cx)?;
    migration_file::export(cx)?;
    codegen::export(cx)?;
    one_of::export(cx)?;
    raw::export(cx)?;
    #[cfg(debug_assertions)]
    probes::export(cx)?;
    let version = cx.string(env!("CARGO_PKG_VERSION"));
    cx.export_value("version", version)?;
    // [spec:pgorm:req:turso.javascript+1]
    let features = cx.empty_array();
    #[cfg(feature = "turso")]
    {
        let turso = cx.string("turso");
        features.set(cx, 0, turso)?;
    }
    cx.export_value("features", features)?;
    // [spec:pgorm:req:bindings.connections+5]    the channel pgorm-migration's runner notifies
    let channel = cx.string(pgorm::STATEMENT_CACHE_CHANNEL);
    cx.export_value("statementCacheChannel", channel)?;
    Ok(())
}
