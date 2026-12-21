//! The California Consumer Privacy Act (CCPA/CPRA) personal-data regime for
//! `pgorm`.
//!
//! This crate defines the [`Ccpa`] regime (`NAME = "ccpa"`), the derives
//! [`Recipient`], [`Activity`], [`Category`] and [`Hold`] (each reading
//! `#[ccpa(..)]` and implementing [`pgorm::personal::Under<Ccpa>`]), the
//! compile-time and run-time checks of [`check`], and [`Disclosures`], the
//! report computed from an [`Inventory`] via [`Disclosures::of`].
//!
//! ```
//! use pgorm::personal::{Activity, Hold, PersonalData, Recipient, Under};
//! use pgorm_ccpa as ccpa;
//!
//! #[derive(Recipient, ccpa::Recipient)]
//! #[pgorm(kind = Processor, countries = ["US"])]
//! #[ccpa(kind = ServiceProvider)]
//! pub struct Hosting;
//!
//! #[derive(Activity, ccpa::Activity)]
//! #[pgorm(
//!     purposes = ["operating customer accounts"],
//!     recipients = (Hosting,),
//!     gate = none,
//!     automated_decisions = [],
//! )]
//! #[ccpa(
//!     business_purposes = [PerformingServices],
//!     sold = false,
//!     shared = false,
//! )]
//! pub struct Accounts;
//!
//! #[derive(PersonalData, ccpa::Category)]
//! #[pgorm(label = "Email address", activity = Accounts, retain = until_erasure, erase = null)]
//! #[ccpa(category = Identifiers, retention_criteria = "while the account remains active")]
//! pub struct EmailAddress;
//!
//! #[derive(Hold, ccpa::Hold)]
//! #[ccpa(exception = LegalObligation)]
//! pub struct TaxRecords;
//!
//! assert_eq!(
//!     <Hosting as Under<ccpa::Ccpa>>::facts(),
//!     r#"{"kind":"ServiceProvider"}"#,
//! );
//! assert_eq!(
//!     <TaxRecords as Under<ccpa::Ccpa>>::facts(),
//!     r#"{"exception":"LegalObligation"}"#,
//! );
//! ```

#![warn(missing_docs)]
#![deny(
    missing_debug_implementations,
    clippy::missing_panics_doc,
    clippy::unwrap_used,
    clippy::print_stderr,
    clippy::print_stdout
)]

pub mod check;
mod disclosures;
mod types;

use pgorm::ScopeContext;
use pgorm::personal::check::Refusal;
use pgorm::personal::{
    self as declared, Declaration, Gate, Inventory, PersonalData, Regime, Regimes,
};
use serde::de::DeserializeOwned;

pub use disclosures::{
    CategoryDisclosure, DisclosedRecipient, Disclosures, RetentionDisclosure, SensitiveDisclosure,
    SignificantDecisionDisclosure,
};
#[doc(hidden)]
pub use pgorm;
/// Derives adding CCPA facts from `#[ccpa(..)]` to recipients, activities,
/// personal categories and holds, each implementing `Under<Ccpa>`.
// [spec:pgorm:def:ccpa.regime]
pub use pgorm_ccpa_derive::{Activity, Category, Hold, Recipient};
#[doc(hidden)]
pub use serde_json;
pub use types::{
    ActivityFacts, BusinessPurpose, CategoryFacts, DeletionException, HoldFacts, PersonalCategory,
    RecipientFacts, RecipientKind, SensitiveKind, SensitiveUse, SignificantDecision,
};

use types::{OwnedActivityFacts, OwnedCategoryFacts, OwnedHoldFacts, OwnedRecipientFacts};

/// The California Consumer Privacy Act (CCPA/CPRA) regime (`NAME = "ccpa"`).
///
/// Apply it to an inventory as `Inventory::<(Ccpa,)>::new()` (or alongside
/// other regimes in a tuple).
// [spec:pgorm:def:ccpa.regime]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Ccpa;

/// A recipient's typed CCPA facts, implemented by `#[derive(ccpa::Recipient)]`.
// [spec:pgorm:def:ccpa.recipient]
#[diagnostic::on_unimplemented(message = "`{Self}` declares no CCPA recipient facts")]
pub trait CcpaRecipient: declared::Recipient {
    /// Constant facts evaluated at compile time by `ccpa::Recipient` and
    /// serialized to JSON by `Under<Ccpa>`.
    const FACTS: RecipientFacts<'static>;
}

/// An activity's typed CCPA facts, implemented by `#[derive(ccpa::Activity)]`.
// [spec:pgorm:def:ccpa.activity]
#[diagnostic::on_unimplemented(message = "`{Self}` declares no CCPA activity facts")]
pub trait CcpaActivity: declared::Activity {
    /// Constant facts evaluated at compile time by `ccpa::Activity` and
    /// serialized to JSON by `Under<Ccpa>`.
    const FACTS: ActivityFacts<'static>;
}

/// A personal category's typed CCPA facts, implemented by
/// `#[derive(ccpa::Category)]`.
// [spec:pgorm:def:ccpa.category]
#[diagnostic::on_unimplemented(message = "`{Self}` declares no CCPA category facts")]
pub trait CcpaCategory: PersonalData {
    /// Constant facts evaluated at compile time by `ccpa::Category` and
    /// serialized to JSON by `Under<Ccpa>`.
    const FACTS: CategoryFacts<'static>;
}

/// A hold's typed CCPA facts, implemented by `#[derive(ccpa::Hold)]`.
// [spec:pgorm:def:ccpa.hold]
#[diagnostic::on_unimplemented(message = "`{Self}` declares no CCPA hold facts")]
pub trait CcpaHold: declared::Hold {
    /// Constant facts evaluated at compile time by `ccpa::Hold` and
    /// serialized to JSON by `Under<Ccpa>`.
    const FACTS: HoldFacts<'static>;
}

/// A category's activities list walked as a compile-time constant for CCPA's
/// sensitive-data cross-declaration checks.
// [spec:pgorm:req:ccpa.checks]
#[doc(hidden)]
pub trait CcpaActivities {
    /// Name of the first activity omitting `sensitive_use`, if any.
    const MISSING_SENSITIVE_USE: Option<&'static str>;
    /// Name of the first activity declaring `sensitive_use = Beyond` under a
    /// gate of `none`, if any.
    const UNGATED_BEYOND_SENSITIVE_USE: Option<&'static str>;
}

impl CcpaActivities for () {
    const MISSING_SENSITIVE_USE: Option<&'static str> = None;
    const UNGATED_BEYOND_SENSITIVE_USE: Option<&'static str> = None;
}

impl<A: CcpaActivity, T: CcpaActivities> CcpaActivities for (A, T) {
    const MISSING_SENSITIVE_USE: Option<&'static str> = match A::FACTS.sensitive_use {
        None => Some(<A as declared::Activity>::NAME),
        Some(_) => T::MISSING_SENSITIVE_USE,
    };

    const UNGATED_BEYOND_SENSITIVE_USE: Option<&'static str> =
        if check::is_sensitive_use_beyond(&A::FACTS)
            && matches!(<A as declared::Activity>::GATE, Gate::None)
        {
            Some(<A as declared::Activity>::NAME)
        } else {
            T::UNGATED_BEYOND_SENSITIVE_USE
        };
}

fn read_and_check<T: DeserializeOwned>(
    declaration: Declaration<'_>,
    facts: &str,
    checks: impl FnOnce(&T) -> Vec<String>,
) -> Vec<String> {
    match serde_json::from_str::<T>(facts) {
        Ok(parsed) => checks(&parsed),
        Err(error) => vec![format!(
            "the {} `{}`'s facts cannot be read: {error}",
            declaration.kind(),
            declaration.name(),
        )],
    }
}

fn collect_refusals(refusals: &[Refusal<'_>]) -> Vec<String> {
    refusals.iter().filter_map(Refusal::message).collect()
}

// [spec:pgorm:def:ccpa.regime]
// [spec:pgorm:req:ccpa.checks]
impl Regime for Ccpa {
    const NAME: &'static str = "ccpa";

    fn refusals(declaration: Declaration<'_>, facts: &str) -> Vec<String> {
        let name = declaration.name();
        match declaration {
            Declaration::Recipient(_) => {
                read_and_check(declaration, facts, |parsed: &OwnedRecipientFacts| {
                    collect_refusals(&[check::recipient_kind(name, &parsed.borrowed())])
                })
            }
            Declaration::Activity(activity) => {
                read_and_check(declaration, facts, |parsed: &OwnedActivityFacts| {
                    let business: Vec<&str> = parsed
                        .business_purposes
                        .iter()
                        .map(String::as_str)
                        .collect();
                    let commercial: Vec<&str> = parsed
                        .commercial_purposes
                        .iter()
                        .map(String::as_str)
                        .collect();
                    let decisions: Vec<(&str, &str)> = parsed
                        .significant_decisions
                        .iter()
                        .map(|(d, k)| (d.as_str(), k.as_str()))
                        .collect();
                    let automated: Vec<&str> = activity
                        .automated_decisions()
                        .iter()
                        .map(String::as_str)
                        .collect();
                    let borrowed = ActivityFacts {
                        business_purposes: &business,
                        commercial_purposes: &commercial,
                        sold: parsed.sold,
                        shared: parsed.shared,
                        sensitive_use: parsed.sensitive_use.as_deref(),
                        significant_decisions: &decisions,
                        appeal: parsed.appeal,
                    };
                    collect_refusals(&[
                        check::purposes(name, &borrowed),
                        check::sold(name, &borrowed),
                        check::shared(name, &borrowed),
                        check::sale_or_sharing_gate(name, activity.gate(), &borrowed),
                        check::sensitive_use_kind(name, &borrowed),
                        check::significant_decisions(name, &automated, &borrowed),
                        check::significant_decision_gate(name, activity.gate(), &borrowed),
                    ])
                })
            }
            Declaration::Category(category) => {
                read_and_check(declaration, facts, |parsed: &OwnedCategoryFacts| {
                    let mut missing_use = None;
                    let mut ungated_beyond = None;
                    for activity in category.activities() {
                        if let Some(raw) = activity.facts().get(Self::NAME)
                            && let Ok(act_facts) = serde_json::from_str::<OwnedActivityFacts>(raw)
                        {
                            if act_facts.sensitive_use.is_none() && missing_use.is_none() {
                                missing_use = Some(activity.name());
                            }
                            if act_facts
                                .sensitive_use
                                .as_deref()
                                .and_then(SensitiveUse::from_name)
                                == Some(SensitiveUse::Beyond)
                                && activity.gate() == Gate::None
                                && ungated_beyond.is_none()
                            {
                                ungated_beyond = Some(activity.name());
                            }
                        }
                    }
                    let borrowed = parsed.borrowed();
                    collect_refusals(&[
                        check::personal_category(name, &borrowed),
                        check::sensitive_kind(name, &borrowed),
                        check::sensitive_activity_missing_use(name, &borrowed, missing_use),
                        check::sensitive_activity_beyond_ungated(name, &borrowed, ungated_beyond),
                        check::retention_criteria(name, category.retain().is_timed(), &borrowed),
                    ])
                })
            }
            Declaration::Hold(_) => {
                read_and_check(declaration, facts, |parsed: &OwnedHoldFacts| {
                    collect_refusals(&[check::deletion_exception(name, &parsed.borrowed())])
                })
            }
        }
    }

    fn check<R: Regimes, Cx: ScopeContext>(_: &Inventory<R, Cx>) -> Vec<String> {
        Vec::new()
    }
}
