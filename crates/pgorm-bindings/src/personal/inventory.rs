//! Shared personal-data inventory wrapping [`pgorm::personal::Inventory`]
//! over any mix of declared models (`TableShape`) and registered Rust entities,
//! applied regimes (built-in and host-language), and dynamic scope contexts.
// [spec:pgorm:req:bindings.personal-inventory]

use std::path::Path;

use pgorm::personal::{
    ChoiceReport, Customer, Disclosure, DisclosureRecord, DisposalReport, ErasureReport, Gap,
    Inventory, InventoryReport, ProcessorReport, PseudonymKey, ScopeExport, SubjectExport,
    SubjectValue, SweepReport,
};
use pgorm::pgorm_query::Value;
use pgorm::{MigrationFile, NoContext};

use super::inventory_views::{BindingChoiceView, BindingKeyed};
use crate::scope::{Context, Holding, ScopeList, Scoping};
use crate::{Database, Dialect, Failure, Redactions, classify};

/// A built personal-data inventory shared by both bindings, routing every
/// migration, verification, export, erasure, choice, disclosure, sweep,
/// offboarding, and reporting operation directly through pgorm's own
/// [`Inventory`].
// [spec:pgorm:req:bindings.personal-inventory]
#[derive(Debug)]
pub struct BindingInventory {
    inner: Inventory<(), NoContext>,
    dialect: Dialect,
    context_label: Option<String>,
    context_scopes: Vec<String>,
    registered_scopes: ScopeList,
}

impl BindingInventory {
    pub(super) fn from_parts(
        inner: Inventory<(), NoContext>,
        dialect: Dialect,
        context_label: Option<String>,
        context_scopes: Vec<String>,
        registered_scopes: ScopeList,
    ) -> Self {
        Self {
            inner,
            dialect,
            context_label,
            context_scopes,
            registered_scopes,
        }
    }

    /// Underlying pgorm [`Inventory`].
    pub fn inner(&self) -> &Inventory<(), NoContext> {
        &self.inner
    }

    /// Dialect this inventory formats refusals for.
    pub fn dialect(&self) -> Dialect {
        self.dialect
    }

    /// Applied regime names in order.
    pub fn regimes(&self) -> Vec<&str> {
        self.inner.applied_regimes()
    }

    /// Scope names the inventory's context holds.
    pub fn context_scopes(&self) -> &[String] {
        &self.context_scopes
    }

    /// SHA-256 digest of the generated personal-data layer.
    pub fn digest(&self) -> String {
        self.inner.digest()
    }

    /// Completeness gaps across the inventory's tables.
    pub fn completeness(&self) -> Vec<Gap> {
        self.inner.completeness()
    }

    /// Verify the database's catalogs against the inventory.
    pub async fn verify(
        &self,
        db: Database<'_>,
        secrets: &Redactions,
    ) -> Result<Vec<Gap>, Failure> {
        self.inner
            .verify(&db)
            .await
            .map_err(|err| classify(&err, secrets, self.dialect))
    }

    /// Generate the frozen personal-data layer [`MigrationFile`].
    pub fn migration_file(&self, name: &str) -> MigrationFile {
        self.inner.migration_file(name)
    }

    /// Generate the optional PostgreSQL Anonymizer [`MigrationFile`].
    pub fn anonymizer_file(&self, name: &str) -> MigrationFile {
        self.inner.anonymizer_file(name)
    }

    /// Generate the access-record [`MigrationFile`] (requires `access_record(role)`).
    pub fn access_record_file(&self, name: &str) -> Result<MigrationFile, Failure> {
        self.inner
            .access_record_file(name)
            .map_err(|err| Failure::Construction(err.to_string()))
    }

    /// Check that the last frozen personal-data migration in `dir` matches
    /// the current declarations.
    pub fn check_frozen(&self, dir: impl AsRef<Path>) -> Result<(), Failure> {
        self.inner
            .check_frozen(dir)
            .map_err(|err| Failure::Construction(err.to_string()))
    }

    /// Check that the last frozen anonymizer migration in `dir` matches the
    /// current declarations.
    pub fn check_frozen_anonymizer(&self, dir: impl AsRef<Path>) -> Result<(), Failure> {
        self.inner
            .check_frozen_anonymizer(dir)
            .map_err(|err| Failure::Construction(err.to_string()))
    }

    /// Check that the last frozen access-record migration in `dir` matches
    /// the current declarations.
    pub fn check_frozen_access_record(&self, dir: impl AsRef<Path>) -> Result<(), Failure> {
        self.inner
            .check_frozen_access_record(dir)
            .map_err(|err| Failure::Construction(err.to_string()))
    }

    /// Lend a [`PseudonymKey`] for keyed `erase`, `sweep`, and `dispose_scope`
    /// calls.
    pub fn key<'a>(&'a self, key: &'a PseudonymKey) -> BindingKeyed<'a> {
        BindingKeyed {
            inventory: self,
            key,
        }
    }

    /// Lend a notice `statement` and who made the choice (`by`) for choice and
    /// restriction calls.
    pub fn choice<'a>(
        &'a self,
        statement: Option<&'a str>,
        by: Option<&'a str>,
    ) -> BindingChoiceView<'a> {
        BindingChoiceView {
            inventory: self,
            statement,
            by,
        }
    }

    /// Export one subject's data (refused on a scoped inventory).
    pub async fn export(
        &self,
        db: Database<'_>,
        subject: &SubjectValue,
        secrets: &Redactions,
    ) -> Result<SubjectExport, Failure> {
        self.refuse_plain_if_scoped()?;
        self.inner
            .export(&db, subject)
            .await
            .map_err(|err| classify(&err, secrets, self.dialect))
    }

    /// Export one subject's data under `cx`.
    pub async fn export_for(
        &self,
        db: Database<'_>,
        cx: &Context<Value>,
        subject: &SubjectValue,
        secrets: &Redactions,
    ) -> Result<SubjectExport, Failure> {
        let scoping = self.scoping_for(cx)?;
        self.inner
            .export_for(&db, &scoping, subject)
            .await
            .map_err(|err| classify(&err, secrets, self.dialect))
    }

    /// Erase one subject's data without a pseudonymisation key (refused on a
    /// scoped inventory or when any category pseudonymises).
    pub async fn erase(
        &self,
        db: Database<'_>,
        subject: &SubjectValue,
        secrets: &Redactions,
    ) -> Result<ErasureReport, Failure> {
        self.refuse_plain_if_scoped()?;
        self.inner
            .erase(&db, subject)
            .await
            .map_err(|err| classify(&err, secrets, self.dialect))
    }

    /// Erase one subject's data under `cx` without a pseudonymisation key.
    pub async fn erase_for(
        &self,
        db: Database<'_>,
        cx: &Context<Value>,
        subject: &SubjectValue,
        secrets: &Redactions,
    ) -> Result<ErasureReport, Failure> {
        let scoping = self.scoping_for(cx)?;
        self.inner
            .erase_for(&db, &scoping, subject)
            .await
            .map_err(|err| classify(&err, secrets, self.dialect))
    }

    /// Sweep up to `batch` expired rows per table and category across all
    /// scopes (without a pseudonymisation key).
    pub async fn sweep(
        &self,
        db: Database<'_>,
        batch: u32,
        secrets: &Redactions,
    ) -> Result<SweepReport, Failure> {
        self.inner
            .sweep(&db, batch)
            .await
            .map_err(|err| classify(&err, secrets, self.dialect))
    }

    /// Sweep up to `batch` expired rows per table and category under `cx`.
    pub async fn sweep_for(
        &self,
        db: Database<'_>,
        cx: &Context<Value>,
        batch: u32,
        secrets: &Redactions,
    ) -> Result<SweepReport, Failure> {
        let scoping = self.scoping_for(cx)?;
        self.inner
            .sweep_for(&db, &scoping, batch)
            .await
            .map_err(|err| classify(&err, secrets, self.dialect))
    }

    /// Record an opt-out for `subject` and `activity` (refused on a scoped
    /// inventory).
    pub async fn opt_out(
        &self,
        db: Database<'_>,
        subject: &SubjectValue,
        activity: &str,
        secrets: &Redactions,
    ) -> Result<ChoiceReport, Failure> {
        self.refuse_plain_if_scoped()?;
        self.inner
            .opt_out(&db, subject, activity)
            .await
            .map_err(|err| classify(&err, secrets, self.dialect))
    }

    /// Record an opt-out for `subject` and `activity` under `cx`.
    pub async fn opt_out_for(
        &self,
        db: Database<'_>,
        cx: &Context<Value>,
        subject: &SubjectValue,
        activity: &str,
        secrets: &Redactions,
    ) -> Result<ChoiceReport, Failure> {
        let scoping = self.scoping_for(cx)?;
        self.inner
            .opt_out_for(&db, &scoping, subject, activity)
            .await
            .map_err(|err| classify(&err, secrets, self.dialect))
    }

    /// Record an opt-in for `subject` and `activity` (refused on a scoped
    /// inventory).
    pub async fn opt_in(
        &self,
        db: Database<'_>,
        subject: &SubjectValue,
        activity: &str,
        secrets: &Redactions,
    ) -> Result<ChoiceReport, Failure> {
        self.refuse_plain_if_scoped()?;
        self.inner
            .opt_in(&db, subject, activity)
            .await
            .map_err(|err| classify(&err, secrets, self.dialect))
    }

    /// Record an opt-in for `subject` and `activity` under `cx`.
    pub async fn opt_in_for(
        &self,
        db: Database<'_>,
        cx: &Context<Value>,
        subject: &SubjectValue,
        activity: &str,
        secrets: &Redactions,
    ) -> Result<ChoiceReport, Failure> {
        let scoping = self.scoping_for(cx)?;
        self.inner
            .opt_in_for(&db, &scoping, subject, activity)
            .await
            .map_err(|err| classify(&err, secrets, self.dialect))
    }

    /// Record a processing restriction for `subject` (refused on a scoped
    /// inventory).
    pub async fn restrict(
        &self,
        db: Database<'_>,
        subject: &SubjectValue,
        secrets: &Redactions,
    ) -> Result<ChoiceReport, Failure> {
        self.refuse_plain_if_scoped()?;
        self.inner
            .restrict(&db, subject)
            .await
            .map_err(|err| classify(&err, secrets, self.dialect))
    }

    /// Record a processing restriction for `subject` under `cx`.
    pub async fn restrict_for(
        &self,
        db: Database<'_>,
        cx: &Context<Value>,
        subject: &SubjectValue,
        secrets: &Redactions,
    ) -> Result<ChoiceReport, Failure> {
        let scoping = self.scoping_for(cx)?;
        self.inner
            .restrict_for(&db, &scoping, subject)
            .await
            .map_err(|err| classify(&err, secrets, self.dialect))
    }

    /// Lift a processing restriction for `subject` (refused on a scoped
    /// inventory).
    pub async fn unrestrict(
        &self,
        db: Database<'_>,
        subject: &SubjectValue,
        secrets: &Redactions,
    ) -> Result<ChoiceReport, Failure> {
        self.refuse_plain_if_scoped()?;
        self.inner
            .unrestrict(&db, subject)
            .await
            .map_err(|err| classify(&err, secrets, self.dialect))
    }

    /// Lift a processing restriction for `subject` under `cx`.
    pub async fn unrestrict_for(
        &self,
        db: Database<'_>,
        cx: &Context<Value>,
        subject: &SubjectValue,
        secrets: &Redactions,
    ) -> Result<ChoiceReport, Failure> {
        let scoping = self.scoping_for(cx)?;
        self.inner
            .unrestrict_for(&db, &scoping, subject)
            .await
            .map_err(|err| classify(&err, secrets, self.dialect))
    }

    /// Record a disclosure for `subject` (refused on a scoped inventory).
    pub async fn disclose(
        &self,
        db: Database<'_>,
        subject: &SubjectValue,
        disclosure: &Disclosure,
        secrets: &Redactions,
    ) -> Result<DisclosureRecord, Failure> {
        self.refuse_plain_if_scoped()?;
        self.inner
            .disclose(&db, subject, disclosure)
            .await
            .map_err(|err| classify(&err, secrets, self.dialect))
    }

    /// Record a disclosure for `subject` under `cx`.
    pub async fn disclose_for(
        &self,
        db: Database<'_>,
        cx: &Context<Value>,
        subject: &SubjectValue,
        disclosure: &Disclosure,
        secrets: &Redactions,
    ) -> Result<DisclosureRecord, Failure> {
        let scoping = self.scoping_for(cx)?;
        self.inner
            .disclose_for(&db, &scoping, subject, disclosure)
            .await
            .map_err(|err| classify(&err, secrets, self.dialect))
    }

    /// List recipients for `subject` (refused on a scoped inventory).
    pub async fn recipients(
        &self,
        db: Database<'_>,
        subject: &SubjectValue,
        secrets: &Redactions,
    ) -> Result<pgorm::personal::Recipients, Failure> {
        self.refuse_plain_if_scoped()?;
        self.inner
            .recipients(&db, subject)
            .await
            .map_err(|err| classify(&err, secrets, self.dialect))
    }

    /// List recipients for `subject` under `cx`.
    pub async fn recipients_for(
        &self,
        db: Database<'_>,
        cx: &Context<Value>,
        subject: &SubjectValue,
        secrets: &Redactions,
    ) -> Result<pgorm::personal::Recipients, Failure> {
        let scoping = self.scoping_for(cx)?;
        self.inner
            .recipients_for(&db, &scoping, subject)
            .await
            .map_err(|err| classify(&err, secrets, self.dialect))
    }

    /// Export all data under one customer's exact scope values.
    pub async fn export_scope(
        &self,
        db: Database<'_>,
        cx: &Context<Value>,
        secrets: &Redactions,
    ) -> Result<ScopeExport, Failure> {
        let scoping = self.exact_scope_scoping("export_scope", cx)?;
        self.inner
            .export_scope(&db, &scoping)
            .await
            .map_err(|err| classify(&err, secrets, self.dialect))
    }

    /// Dispose of all data under one customer's exact scope values without a
    /// pseudonymisation key.
    pub async fn dispose_scope(
        &self,
        db: Database<'_>,
        cx: &Context<Value>,
        secrets: &Redactions,
    ) -> Result<DisposalReport, Failure> {
        let scoping = self.exact_scope_scoping("dispose_scope", cx)?;
        self.inner
            .dispose_scope(&db, &scoping)
            .await
            .map_err(|err| classify(&err, secrets, self.dialect))
    }

    /// Processor report over `customers`.
    pub fn processor_report(&self, customers: &[Customer]) -> ProcessorReport {
        self.inner.processor_report(customers)
    }

    /// Neutral inventory data map report.
    pub fn report(&self) -> InventoryReport {
        self.inner.report()
    }

    /// Refuse plain subject calls when the inventory's context holds scopes,
    /// in Rust's exact `HoldsNoScope` compile-error words.
    // [spec:pgorm:req:bindings.personal-inventory]
    pub(super) fn refuse_plain_if_scoped(&self) -> Result<(), Failure> {
        if self.context_scopes.is_empty() {
            return Ok(());
        }
        let label = self.context_label.as_deref().unwrap_or("Context");
        Err(Failure::Construction(format!(
            "the inventory's context `{label}` holds a scope, so each of its calls is given a \
             context holding it: call the `{}` form, given a context first: `{}(conn, cx, \
             subject)`, `{}(conn, cx, subject)`",
            self.dialect.option("_for"),
            self.dialect.option("export_for"),
            self.dialect.option("erase_for"),
        )))
    }

    /// Verify `cx` covers every scope in the inventory's context (in Rust's
    /// exact `CoveredBy` words) and convert it into a [`Scoping`].
    pub(super) fn scoping_for(&self, cx: &Context<Value>) -> Result<Scoping, Failure> {
        if let Some(label) = self.context_label.as_deref()
            && !self
                .context_scopes
                .iter()
                .all(|scope| cx.holding(scope).is_some())
        {
            return Err(Failure::Construction(format!(
                "`{}` does not hold every scope of `{label}`, the inventory's context",
                cx.label()
            )));
        }
        Scoping::new(&self.registered_scopes.get(), cx)
    }

    pub(super) fn exact_scope_scoping(
        &self,
        call: &'static str,
        cx: &Context<Value>,
    ) -> Result<Scoping, Failure> {
        if self.context_scopes.is_empty() {
            return Err(Failure::Construction(
                pgorm::personal::PersonalError::Unscoped { call }.to_string(),
            ));
        }
        for scope in &self.context_scopes {
            if matches!(cx.holding(scope), Some(Holding::Every)) {
                return Err(Failure::Construction(format!(
                    "`{call}` acts on one customer's scope, and the context holds `{scope}` under \
                     `Every`: give it one value of `{scope}` instead"
                )));
            }
        }
        self.scoping_for(cx)
    }
}

/// Build and validate a [`Disclosure`] from activity/recipient/category names
/// and optional `source` and `authority`.
// [spec:pgorm:req:bindings.personal-inventory]
pub fn build_disclosure(
    activity: &str,
    recipient: &str,
    categories: Vec<String>,
    source: Option<String>,
    authority: Option<String>,
) -> Result<Disclosure, Failure> {
    let mut disclosure = Disclosure::of(activity, recipient, categories)
        .map_err(|err| Failure::Construction(err.to_string()))?;
    if let Some(src) = source {
        disclosure = disclosure.with_source(src);
    }
    if let Some(auth) = authority {
        disclosure = disclosure.with_authority(auth);
    }
    Ok(disclosure)
}
