//! The source tuples the application registers for its pipelines'
//! `select_sources`: one account alone, an account with a note, and the
//! widest tuple Rust admits.

use pgorm_napi::{RegistrationError, Registry};

use crate::{
    account::Entity as A,
    note::Entity as N,
    scoped::{company::Entity as SC, note::Entity as SN},
};

/// Register every tuple, once its entities are registered.
// [spec:pgorm:req:bindings.pipeline-sources+3/test]
pub fn register(registry: &mut Registry) -> Result<(), RegistrationError> {
    registry.sources::<(A,)>("app.SingleAccount")?;
    registry.sources::<(A, N)>("app.AccountWithNote")?;
    registry.sources::<(A, N, N, N, N, N)>("app.SixSources")?;
    registry.sources::<(SN,)>("app.ScopedNotes")?;
    registry.sources::<(SC, SN)>("app.ScopedCompanyNoteTuple")?;
    Ok(())
}
