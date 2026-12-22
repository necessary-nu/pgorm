//! Builder for a binding personal-data inventory over declared models and
//! registered Rust entities.
// [spec:pgorm:req:bindings.personal-inventory]

use std::sync::Arc;

use pgorm::personal::{FunctionSecurity, HoldDef, Inventory, Period};
use pgorm::{NoContext, TableShape};

use super::inventory::BindingInventory;
use super::regimes::BindingRegime;
use crate::entity::EntityBackend;
use crate::scope::ScopeList;
use crate::{Dialect, Failure, Redactions, classify};

/// Builder for a binding personal-data inventory over declared models and
/// registered Rust entities.
// [spec:pgorm:req:bindings.personal-inventory]
#[derive(Debug)]
pub struct BindingInventoryBuilder {
    dialect: Dialect,
    shapes: Vec<TableShape>,
    regimes: Vec<BindingRegime>,
    context: Option<(String, Vec<String>)>,
    registered_scopes: ScopeList,
    security: Option<FunctionSecurity>,
    evidence: Option<(Period, HoldDef)>,
    pgcrypto_schema: Option<String>,
    restrictable: bool,
    access_record: Option<String>,
}

impl BindingInventoryBuilder {
    /// Start an empty inventory builder worded for `dialect`.
    pub fn new(dialect: Dialect) -> Self {
        Self {
            dialect,
            shapes: Vec::new(),
            regimes: Vec::new(),
            context: None,
            registered_scopes: ScopeList::default(),
            security: None,
            evidence: None,
            pgcrypto_schema: None,
            restrictable: false,
            access_record: None,
        }
    }

    /// Add a declared model's [`TableShape`].
    #[must_use]
    pub fn shape(mut self, shape: TableShape) -> Self {
        self.shapes.push(shape);
        self
    }

    /// Add a registered Rust entity (lowering through `EntityBackend::table_shape`,
    /// carrying its personal/classified/scope/regime metadata and sharing its
    /// registered scope list).
    #[must_use]
    pub fn entity(mut self, entity: &Arc<dyn EntityBackend>) -> Self {
        self.shapes.push(entity.table_shape());
        self.registered_scopes = entity.info().scopes.clone();
        self
    }

    /// Provide the registry's [`ScopeList`] explicitly when converting binding
    /// contexts into Rust scope values for `_for` calls.
    #[must_use]
    pub fn registered_scopes(mut self, scopes: ScopeList) -> Self {
        self.registered_scopes = scopes;
        self
    }

    /// Apply one regime (built-in or host-language).
    #[must_use]
    pub fn regime(mut self, regime: BindingRegime) -> Self {
        self.regimes.push(regime);
        self
    }

    /// Apply multiple regimes in order.
    #[must_use]
    pub fn regimes(mut self, regimes: impl IntoIterator<Item = BindingRegime>) -> Self {
        self.regimes.extend(regimes);
        self
    }

    /// Set the scope context the inventory's layer functions are held to.
    #[must_use]
    pub fn context(mut self, label: impl Into<String>, scopes: Vec<String>) -> Self {
        self.context = Some((label.into(), scopes));
        self
    }

    /// Set the layer functions' `SECURITY DEFINER` / `SECURITY INVOKER` mode
    /// (required).
    #[must_use]
    pub fn functions(mut self, security: FunctionSecurity) -> Self {
        self.security = Some(security);
        self
    }

    /// Set the evidence retention period and hold for choices and disclosure
    /// records (required).
    #[must_use]
    pub fn evidence(mut self, retain: Period, hold: HoldDef) -> Self {
        self.evidence = Some((retain, hold));
        self
    }

    /// Set the schema where `pgcrypto` functions live (defaults to `public`).
    #[must_use]
    pub fn pgcrypto_schema(mut self, schema: impl Into<String>) -> Self {
        self.pgcrypto_schema = Some(schema.into());
        self
    }

    /// Enable subject processing restrictions (`restrict` / `unrestrict`).
    #[must_use]
    pub fn restrictable(mut self) -> Self {
        self.restrictable = true;
        self
    }

    /// Name the role the access-record migration grants privileges to.
    #[must_use]
    pub fn access_record(mut self, role: impl Into<String>) -> Self {
        self.access_record = Some(role.into());
        self
    }

    /// Validate and build the inventory through pgorm's own
    /// [`pgorm::personal::InventoryBuilder`], refusing every violation as
    /// [`Failure::Construction`] in Rust's exact words.
    // [spec:pgorm:req:bindings.personal-inventory]
    // [spec:pgorm:req:bindings.personal-regimes]
    pub fn build(self) -> Result<BindingInventory, Failure> {
        let mut builder = Inventory::<(), NoContext>::new();
        for shape in self.shapes {
            builder = builder.shape(shape);
        }
        if let Some(security) = self.security {
            builder = builder.functions(security);
        }
        if let Some((retain, hold)) = self.evidence {
            builder = builder.evidence(retain, hold);
        }
        if let Some(schema) = self.pgcrypto_schema {
            builder = builder.pgcrypto_schema(schema);
        }
        if self.restrictable {
            builder = builder.restrictable();
        }
        if let Some(role) = self.access_record {
            builder = builder.access_record(role);
        }
        let (context_label, context_scopes) = match self.context {
            Some((label, scopes)) => {
                builder = builder.with_dynamic_context(label.clone(), scopes.clone());
                (Some(label), scopes)
            }
            None => (None, Vec::new()),
        };
        for regime in self.regimes {
            builder = builder.with_dynamic_regime(regime.into_dynamic());
        }
        let inner = builder
            .build_dynamic()
            .map_err(|err| classify(&err, &Redactions::default(), self.dialect))?;
        Ok(BindingInventory::from_parts(
            inner,
            self.dialect,
            context_label,
            context_scopes,
            self.registered_scopes,
        ))
    }
}
