//! Keyed (`BindingKeyed`) and choice-statement (`BindingChoiceView`) views
//! borrowed from a [`BindingInventory`].
// [spec:pgorm:req:bindings.personal-inventory]

use std::fmt;

use pgorm::personal::{
    ChoiceReport, DisposalReport, ErasureReport, PseudonymKey, SubjectValue, SweepReport,
};
use pgorm::pgorm_query::Value;

use super::inventory::BindingInventory;
use crate::scope::Context;
use crate::{Database, Failure, Redactions, classify};

/// A [`BindingInventory`] lent a [`PseudonymKey`] for keyed `erase`, `sweep`,
/// and `dispose_scope` calls.
// [spec:pgorm:req:bindings.personal-inventory]
pub struct BindingKeyed<'a> {
    pub(super) inventory: &'a BindingInventory,
    pub(super) key: &'a PseudonymKey,
}

impl fmt::Debug for BindingKeyed<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("BindingKeyed")
            .field("key", self.key)
            .finish_non_exhaustive()
    }
}

impl BindingKeyed<'_> {
    /// Keyed `erase` (refused on a scoped inventory).
    pub async fn erase(
        &self,
        db: Database<'_>,
        subject: &SubjectValue,
        secrets: &Redactions,
    ) -> Result<ErasureReport, Failure> {
        self.inventory.refuse_plain_if_scoped()?;
        self.inventory
            .inner()
            .key(self.key)
            .erase(&db, subject)
            .await
            .map_err(|err| classify(&err, secrets, self.inventory.dialect()))
    }

    /// Keyed `erase_for` under `cx`.
    pub async fn erase_for(
        &self,
        db: Database<'_>,
        cx: &Context<Value>,
        subject: &SubjectValue,
        secrets: &Redactions,
    ) -> Result<ErasureReport, Failure> {
        let scoping = self.inventory.scoping_for(cx)?;
        self.inventory
            .inner()
            .key(self.key)
            .erase_for(&db, &scoping, subject)
            .await
            .map_err(|err| classify(&err, secrets, self.inventory.dialect()))
    }

    /// Keyed `sweep` across all scopes.
    pub async fn sweep(
        &self,
        db: Database<'_>,
        batch: u32,
        secrets: &Redactions,
    ) -> Result<SweepReport, Failure> {
        self.inventory
            .inner()
            .key(self.key)
            .sweep(&db, batch)
            .await
            .map_err(|err| classify(&err, secrets, self.inventory.dialect()))
    }

    /// Keyed `sweep_for` under `cx`.
    pub async fn sweep_for(
        &self,
        db: Database<'_>,
        cx: &Context<Value>,
        batch: u32,
        secrets: &Redactions,
    ) -> Result<SweepReport, Failure> {
        let scoping = self.inventory.scoping_for(cx)?;
        self.inventory
            .inner()
            .key(self.key)
            .sweep_for(&db, &scoping, batch)
            .await
            .map_err(|err| classify(&err, secrets, self.inventory.dialect()))
    }

    /// Keyed `dispose_scope` under `cx`.
    pub async fn dispose_scope(
        &self,
        db: Database<'_>,
        cx: &Context<Value>,
        secrets: &Redactions,
    ) -> Result<DisposalReport, Failure> {
        let scoping = self.inventory.exact_scope_scoping("dispose_scope", cx)?;
        self.inventory
            .inner()
            .key(self.key)
            .dispose_scope(&db, &scoping)
            .await
            .map_err(|err| classify(&err, secrets, self.inventory.dialect()))
    }
}

/// A [`BindingInventory`] lent a notice `statement` and who made the choice
/// (`by`), masking `by` in `Debug`.
// [spec:pgorm:req:bindings.personal-inventory]
pub struct BindingChoiceView<'a> {
    pub(super) inventory: &'a BindingInventory,
    pub(super) statement: Option<&'a str>,
    pub(super) by: Option<&'a str>,
}

impl fmt::Debug for BindingChoiceView<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("BindingChoiceView")
            .field("statement", &self.statement)
            .field("by", &self.by.map(|_| "<personal>"))
            .finish_non_exhaustive()
    }
}

impl BindingChoiceView<'_> {
    /// Opt out with `statement` and `by` (refused on a scoped inventory).
    pub async fn opt_out(
        &self,
        db: Database<'_>,
        subject: &SubjectValue,
        activity: &str,
        secrets: &Redactions,
    ) -> Result<ChoiceReport, Failure> {
        self.inventory.refuse_plain_if_scoped()?;
        self.inventory
            .inner()
            .choice(self.statement, self.by)
            .opt_out(&db, subject, activity)
            .await
            .map_err(|err| classify(&err, secrets, self.inventory.dialect()))
    }

    /// Opt out with `statement` and `by` under `cx`.
    pub async fn opt_out_for(
        &self,
        db: Database<'_>,
        cx: &Context<Value>,
        subject: &SubjectValue,
        activity: &str,
        secrets: &Redactions,
    ) -> Result<ChoiceReport, Failure> {
        let scoping = self.inventory.scoping_for(cx)?;
        self.inventory
            .inner()
            .choice(self.statement, self.by)
            .opt_out_for(&db, &scoping, subject, activity)
            .await
            .map_err(|err| classify(&err, secrets, self.inventory.dialect()))
    }

    /// Opt in with `statement` and `by` (refused on a scoped inventory).
    pub async fn opt_in(
        &self,
        db: Database<'_>,
        subject: &SubjectValue,
        activity: &str,
        secrets: &Redactions,
    ) -> Result<ChoiceReport, Failure> {
        self.inventory.refuse_plain_if_scoped()?;
        self.inventory
            .inner()
            .choice(self.statement, self.by)
            .opt_in(&db, subject, activity)
            .await
            .map_err(|err| classify(&err, secrets, self.inventory.dialect()))
    }

    /// Opt in with `statement` and `by` under `cx`.
    pub async fn opt_in_for(
        &self,
        db: Database<'_>,
        cx: &Context<Value>,
        subject: &SubjectValue,
        activity: &str,
        secrets: &Redactions,
    ) -> Result<ChoiceReport, Failure> {
        let scoping = self.inventory.scoping_for(cx)?;
        self.inventory
            .inner()
            .choice(self.statement, self.by)
            .opt_in_for(&db, &scoping, subject, activity)
            .await
            .map_err(|err| classify(&err, secrets, self.inventory.dialect()))
    }

    /// Restrict with `statement` and `by` (refused on a scoped inventory).
    pub async fn restrict(
        &self,
        db: Database<'_>,
        subject: &SubjectValue,
        secrets: &Redactions,
    ) -> Result<ChoiceReport, Failure> {
        self.inventory.refuse_plain_if_scoped()?;
        self.inventory
            .inner()
            .choice(self.statement, self.by)
            .restrict(&db, subject)
            .await
            .map_err(|err| classify(&err, secrets, self.inventory.dialect()))
    }

    /// Restrict with `statement` and `by` under `cx`.
    pub async fn restrict_for(
        &self,
        db: Database<'_>,
        cx: &Context<Value>,
        subject: &SubjectValue,
        secrets: &Redactions,
    ) -> Result<ChoiceReport, Failure> {
        let scoping = self.inventory.scoping_for(cx)?;
        self.inventory
            .inner()
            .choice(self.statement, self.by)
            .restrict_for(&db, &scoping, subject)
            .await
            .map_err(|err| classify(&err, secrets, self.inventory.dialect()))
    }

    /// Unrestrict with `statement` and `by` (refused on a scoped inventory).
    pub async fn unrestrict(
        &self,
        db: Database<'_>,
        subject: &SubjectValue,
        secrets: &Redactions,
    ) -> Result<ChoiceReport, Failure> {
        self.inventory.refuse_plain_if_scoped()?;
        self.inventory
            .inner()
            .choice(self.statement, self.by)
            .unrestrict(&db, subject)
            .await
            .map_err(|err| classify(&err, secrets, self.inventory.dialect()))
    }

    /// Unrestrict with `statement` and `by` under `cx`.
    pub async fn unrestrict_for(
        &self,
        db: Database<'_>,
        cx: &Context<Value>,
        subject: &SubjectValue,
        secrets: &Redactions,
    ) -> Result<ChoiceReport, Failure> {
        let scoping = self.inventory.scoping_for(cx)?;
        self.inventory
            .inner()
            .choice(self.statement, self.by)
            .unrestrict_for(&db, &scoping, subject)
            .await
            .map_err(|err| classify(&err, secrets, self.inventory.dialect()))
    }
}
