//! Independent application crate: no pgorm repository fixture entities.

pub mod account;
pub mod booking;
pub mod graphs;
pub mod labels;
pub mod listings;
pub mod membership;
pub mod note;
pub mod old;
pub mod room;
pub mod scoped;
pub mod shipping;
pub mod sources;
pub mod stay;
pub mod temper;
pub mod tenant_note;
pub mod till;

#[cfg(test)]
mod graph_parity;
#[cfg(test)]
mod parity;
#[cfg(test)]
mod schema_parity;

use pyo3::prelude::*;

// [spec:pgorm:req:bindings.entities+6/test]
#[pymodule(gil_used = true)]
fn _native(module: &Bound<'_, PyModule>) -> PyResult<()> {
    let mut registry = pgorm_python::entities::Registry::default();
    registry.entity::<account::Entity>("app.Account")?;
    registry.entity::<note::Entity>("app.Note")?;
    registry.entity::<membership::Entity>("app.Membership")?;
    registry.entity::<booking::Entity>("app.Booking")?;
    registry.entity::<room::Entity>("app.Room")?;
    registry.entity::<stay::Entity>("app.Stay")?;
    registry.entity::<old::Entity>("app.Old")?;
    registry.entity::<temper::Entity>("app.Temper")?;
    registry.entity::<till::Entity>("app.Till")?;
    registry.entity::<tenant_note::Entity>("app.TenantNote")?;
    registry.entity_in(
        "app.AcmeTenantNote",
        tenant_note::Entity {
            tenant: "python_acme",
        },
    )?;
    registry.entity::<shipping::shipment::Entity>("app.Shipment")?;
    registry.entity::<shipping::parcel::Entity>("app.Parcel")?;
    registry.entity::<shipping::pallet::Entity>("app.Pallet")?;
    registry.disjoint::<shipping::shipment::Shipment>("app.Shipments")?;
    registry.entity::<labels::label::Entity>("app.Label")?;
    registry.one_of::<labels::label::Labelled>("app.Labelled")?;
    registry.entity::<listings::listing::Entity>("app.Listing")?;
    registry.entity::<listings::auction::Entity>("app.Auction")?;
    registry.entity::<listings::sale::Entity>("app.Sale")?;
    registry.disjoint::<listings::listing::Listing>("app.Listings")?;
    // [spec:pgorm:req:bindings.scopes-registered/test]    a scoped entity registers after its scopes, by scoped
    registry.scope::<scoped::CompanyId>()?;
    registry.scope::<scoped::UserId>()?;
    registry
        .scope_with::<scoped::Recipient, i64, _>(|id| Ok(scoped::Recipient(scoped::UserId(id))))?;
    registry.scoped::<scoped::company::Entity>("app.ScopedCompany")?;
    registry.scoped::<scoped::message::Entity>("app.ScopedMessage")?;
    registry.scoped::<scoped::note::Entity>("app.ScopedNote")?;
    registry.entity::<scoped::pin::Entity>("app.ScopedPin")?;
    registry.one_of::<scoped::pin::ScopedPinned>("app.ScopedPinned")?;
    registry.scoped::<scoped::item::Entity>("app.ScopedItem")?;
    registry.entity::<scoped::doc::Entity>("app.ScopedDoc")?;
    registry.entity::<scoped::link::Entity>("app.ScopedLink")?;
    registry.disjoint::<scoped::item::ScopedEntry>("app.ScopedEntries")?;
    graphs::register(&mut registry)?;
    sources::register(&mut registry)?;
    pgorm_python::install(module, registry)
}

#[cfg(test)]
mod tests {
    use super::*;

    // [spec:pgorm:req:bindings.entities+6/test]
    #[test]
    fn registry_refuses_name_and_type_collisions() -> PyResult<()> {
        Python::initialize();
        let mut registry = pgorm_python::entities::Registry::default();
        registry.entity::<account::Entity>("app.Account")?;
        assert!(registry.entity::<note::Entity>("app.Account").is_err());
        assert!(
            registry
                .entity::<account::Entity>("duplicate.Account")
                .is_err()
        );
        registry.entity::<note::Entity>("app.Note")?;
        // [spec:pgorm:req:bindings.entities+6/test]    a type registers once per table its
        // instances name, so one table twice is still a collision
        registry.entity::<tenant_note::Entity>("app.TenantNote")?;
        let acme = tenant_note::Entity {
            tenant: "python_acme",
        };
        registry.entity_in("app.AcmeTenantNote", acme)?;
        assert!(registry.entity_in("app.AcmeAgain", acme).is_err());
        assert!(
            registry
                .entity::<tenant_note::Entity>("app.DefaultAgain")
                .is_err()
        );
        // [spec:pgorm:req:bindings.disjoint+2/test]    a disjoint enum registers once its base and kind entities have, and a name or an enum registered twice is refused
        assert!(
            registry
                .disjoint::<shipping::shipment::Shipment>("app.Shipments")
                .is_err()
        );
        registry.entity::<shipping::shipment::Entity>("app.Shipment")?;
        registry.entity::<shipping::parcel::Entity>("app.Parcel")?;
        assert!(
            registry
                .disjoint::<shipping::shipment::Shipment>("app.Shipments")
                .is_err()
        );
        registry.entity::<shipping::pallet::Entity>("app.Pallet")?;
        registry.disjoint::<shipping::shipment::Shipment>("app.Shipments")?;
        assert!(
            registry
                .disjoint::<shipping::shipment::Shipment>("app.Others")
                .is_err()
        );
        // [spec:pgorm:req:bindings.one-of+1/test]    a one-of enum registers once its entity and its targets' entities have, and a name or an enum registered twice is refused
        assert!(
            registry
                .one_of::<labels::label::Labelled>("app.Labelled")
                .is_err()
        );
        registry.entity::<labels::label::Entity>("app.Label")?;
        registry.one_of::<labels::label::Labelled>("app.Labelled")?;
        assert!(
            registry
                .one_of::<labels::label::Labelled>("app.Others")
                .is_err()
        );
        // [spec:pgorm:req:bindings.scopes-registered/test]    a scoped entity before its scopes, an unscoped one by scoped, and a scope named twice are each refused
        assert!(
            registry
                .scoped::<scoped::note::Entity>("app.ScopedNote")
                .is_err()
        );
        registry.scope::<scoped::CompanyId>()?;
        assert!(registry.scope::<scoped::CompanyId>().is_err());
        assert!(
            registry
                .scoped::<scoped::note::Entity>("app.ScopedNote")
                .is_err()
        );
        registry.scope::<scoped::UserId>()?;
        assert!(registry.scoped::<account::Entity>("app.Scoped").is_err());
        registry.scoped::<scoped::note::Entity>("app.ScopedNote")?;
        Python::attach(|py| {
            let module = PyModule::new(py, "pgorm._native")?;
            pgorm_python::install(&module, registry)?;
            assert!(pgorm_python::install(&module, Default::default()).is_err());
            let manifest = module.call_method0("capabilities")?;
            assert_eq!(
                manifest
                    .get_item("registrations")?
                    .get_item("entities")?
                    .len()?,
                9
            );
            assert_eq!(
                manifest
                    .get_item("registrations")?
                    .get_item("disjoints")?
                    .len()?,
                1
            );
            assert_eq!(
                manifest
                    .get_item("registrations")?
                    .get_item("one_ofs")?
                    .len()?,
                1
            );
            Ok(())
        })
    }
}
