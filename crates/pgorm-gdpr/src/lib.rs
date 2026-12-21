//! The GDPR (Regulation (EU) 2016/679) and UK GDPR regimes for pgorm's
//! personal-data layer.
//!
//! Both laws share their articles' numbers and most of their vocabulary, so
//! they live in one crate: [`Gdpr`] (`gdpr`) and [`UkGdpr`] (`uk_gdpr`). Each
//! derive ([`Recipient`], [`Activity`], [`Category`] and [`Hold`]) reads
//! `#[gdpr(..)]` and `#[uk_gdpr(..)]`, implementing
//! [`Under<Gdpr>`](pgorm::personal::Under) from the first and
//! [`Under<UkGdpr>`](pgorm::personal::Under) from the second — or from the
//! first where no `#[uk_gdpr(..)]` is written and the two laws read the
//! declaration alike. A declaration with `#[uk_gdpr(..)]` alone implements
//! `Under<UkGdpr>` and carries no `Gdpr` facts, so an inventory applying
//! [`Gdpr`] refuses it at compile time.
//!
//! ```
//! use pgorm::personal::{Activity, Hold, PersonalData, Recipient, Under};
//! use pgorm_gdpr as gdpr;
//!
//! #[derive(Recipient, gdpr::Recipient)]
//! #[pgorm(kind = Processor, countries = ["DE", "US"])]
//! #[gdpr(transfers = [("US", StandardClauses)])]
//! #[uk_gdpr(transfers = [("DE", Adequacy), ("US", Addendum)])]
//! pub struct Hosting;
//!
//! #[derive(Activity, gdpr::Activity)]
//! #[pgorm(
//!     purposes = ["fulfilling orders"],
//!     recipients = (Hosting,),
//!     gate = none,
//!     automated_decisions = [],
//! )]
//! #[gdpr(basis = Contract, direct_marketing = false)]
//! pub struct Orders;
//!
//! #[derive(Hold, gdpr::Hold)]
//! #[gdpr(ground = LegalObligation)]
//! pub struct TaxRecords;
//!
//! #[derive(PersonalData, gdpr::Category)]
//! #[pgorm(
//!     activity = Orders,
//!     retain(for = years(6), from = issued_at),
//!     erase = null,
//!     hold = TaxRecords,
//! )]
//! pub struct Invoice;
//!
//! assert!(<Hosting as Under<gdpr::Gdpr>>::facts().contains("StandardClauses"));
//! assert!(<Hosting as Under<gdpr::UkGdpr>>::facts().contains("Addendum"));
//! assert_eq!(
//!     <Orders as Under<gdpr::Gdpr>>::facts(),
//!     <Orders as Under<gdpr::UkGdpr>>::facts(),
//! );
//! ```
//!
//! pgorm applies these facts, checks them at compile time and at inventory
//! build time, enforces the gates consent and objection ask for, and writes
//! Art. 30(1) controller records ([`Records`]), Art. 30(2) processor records
//! ([`ProcessorRecords`]) and Art. 20(1) portable exports ([`portable`]).
//! Whether the GDPR or UK GDPR applies to an application, and whether a
//! declared basis, condition, safeguard or ground is the right one, remains
//! the application's judgement.

#![deny(missing_debug_implementations)]
#![deny(clippy::unwrap_used)]
#![deny(clippy::missing_panics_doc)]
#![warn(missing_docs)]

pub mod check;
mod facts;
mod portable;
mod processor;
mod records;

use pgorm::ScopeContext;
use pgorm::personal::check::Refusal;
use pgorm::personal::{self as declared, Declaration, Inventory, PersonalData, Regime, Regimes};
use serde::Deserialize;

#[doc(hidden)]
pub use pgorm;
/// Derives adding GDPR and UK GDPR facts and compile-time checks to recipients,
/// activities, personal categories and holds.
// [spec:pgorm:def:gdpr.regime]
pub use pgorm_gdpr_derive::{Activity, Category, Hold, Recipient};
#[doc(hidden)]
pub use serde_json;

pub use check::{EEA_COUNTRIES, RegimeKind, UK_COUNTRY};
pub use facts::{
    ActivityFacts, CategoryFacts, Ground, HoldFacts, OwnedGround, RecipientFacts, Transfer,
};
pub use pgorm::personal::Customer;
pub use portable::portable;
pub use processor::{
    CustomerProcessorSection, ProcessorActivityRecord, ProcessorCategoryRecord, ProcessorRecords,
    RegimeProcessorRecords,
};
pub use records::{
    ActivityRecord, CategoryKind, CategoryRecord, ColumnRecord, HoldRecord, RecipientRecord,
    Records, RegimeRecords, RetentionRecord, SubjectEntry, TransferRecord,
};

/// The General Data Protection Regulation, Regulation (EU) 2016/679, named
/// `gdpr`.
// [spec:pgorm:def:gdpr.regime]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Gdpr;

/// The United Kingdom General Data Protection Regulation, as amended including
/// the Data (Use and Access) Act 2025, named `uk_gdpr`.
// [spec:pgorm:def:gdpr.regime]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct UkGdpr;

/// A recipient's typed facts under regime `R` ([`Gdpr`] or [`UkGdpr`]).
#[diagnostic::on_unimplemented(message = "`{Self}` declares no recipient facts of `{R}`")]
pub trait RecipientOf<R: Regime>: declared::Recipient {
    /// Typed facts evaluated at compile time.
    const FACTS: RecipientFacts<'static>;
}

/// An activity's typed facts under regime `R` ([`Gdpr`] or [`UkGdpr`]).
#[diagnostic::on_unimplemented(message = "`{Self}` declares no activity facts of `{R}`")]
pub trait ActivityOf<R: Regime>: declared::Activity {
    /// Typed facts evaluated at compile time.
    const FACTS: ActivityFacts<'static>;
}

/// A personal category's typed facts under regime `R` ([`Gdpr`] or [`UkGdpr`]).
#[diagnostic::on_unimplemented(message = "`{Self}` declares no category facts of `{R}`")]
pub trait CategoryOf<R: Regime>: PersonalData {
    /// Typed facts evaluated at compile time.
    const FACTS: CategoryFacts<'static>;
}

/// A hold's typed facts under regime `R` ([`Gdpr`] or [`UkGdpr`]).
#[diagnostic::on_unimplemented(message = "`{Self}` declares no hold facts of `{R}`")]
pub trait HoldOf<R: Regime>: declared::Hold {
    /// Typed facts evaluated at compile time.
    const FACTS: HoldFacts<'static>;
}

/// Compile-time walk over a personal category's activity type list
/// `(First, (Second, ()))` under regime `R`, used by `gdpr::Category` to check
/// Art. 9(2), Art. 10 and Art. 22(4) cross-declaration rules as constants.
// [spec:pgorm:req:gdpr.checks]
#[doc(hidden)]
pub trait ActivitiesOf<R: Regime> {
    /// First activity naming no Art. 9(2) `special` condition.
    const WITHOUT_SPECIAL: Option<&'static str>;
    /// First activity naming no Art. 10 `criminal` authority.
    const WITHOUT_CRIMINAL: Option<&'static str>;
    /// First activity making automated decisions under an Art. 9(2) condition
    /// other than `ExplicitConsent` or `SubstantialPublicInterest` (Art. 22(4)).
    const AUTOMATED_SPECIAL_DISALLOWED: Option<(&'static str, &'static str)>;
}

impl<R: Regime> ActivitiesOf<R> for () {
    const WITHOUT_SPECIAL: Option<&'static str> = None;
    const WITHOUT_CRIMINAL: Option<&'static str> = None;
    const AUTOMATED_SPECIAL_DISALLOWED: Option<(&'static str, &'static str)> = None;
}

impl<R: Regime, A: ActivityOf<R>, T: ActivitiesOf<R>> ActivitiesOf<R> for (A, T) {
    const WITHOUT_SPECIAL: Option<&'static str> = if A::FACTS.special.is_some() {
        T::WITHOUT_SPECIAL
    } else {
        Some(<A as declared::Activity>::NAME)
    };

    const WITHOUT_CRIMINAL: Option<&'static str> = if A::FACTS.criminal.is_some() {
        T::WITHOUT_CRIMINAL
    } else {
        Some(<A as declared::Activity>::NAME)
    };

    const AUTOMATED_SPECIAL_DISALLOWED: Option<(&'static str, &'static str)> =
        if !A::AUTOMATED_DECISIONS.is_empty() {
            match A::FACTS.special {
                Some(condition) if !check::allows_automated_special(condition) => {
                    Some((<A as declared::Activity>::NAME, condition))
                }
                _ => T::AUTOMATED_SPECIAL_DISALLOWED,
            }
        } else {
            T::AUTOMATED_SPECIAL_DISALLOWED
        };
}

fn read<'a, T: Deserialize<'a>>(
    declaration: Declaration<'a>,
    facts: &'a str,
    checks: impl FnOnce(T) -> Vec<String>,
) -> Vec<String> {
    match serde_json::from_str::<T>(facts) {
        Ok(parsed) => checks(parsed),
        Err(error) => vec![format!(
            "the {} `{}`'s facts cannot be read: {error}",
            declaration.kind(),
            declaration.name()
        )],
    }
}

fn collect_refusals(refusals: &[Refusal<'_>]) -> Vec<String> {
    refusals.iter().filter_map(Refusal::message).collect()
}

fn regime_refusals(
    regime: RegimeKind,
    regime_name: &str,
    declaration: Declaration<'_>,
    facts: &str,
) -> Vec<String> {
    let name = declaration.name();
    match declaration {
        Declaration::Recipient(recipient) => {
            read(declaration, facts, |owned: facts::OwnedRecipientFacts| {
                let countries: Vec<&str> =
                    recipient.countries().iter().map(String::as_str).collect();
                let transfers: Vec<Transfer<'_>> = owned
                    .transfers
                    .iter()
                    .map(|t| Transfer {
                        country: &t.country,
                        safeguard: &t.safeguard,
                    })
                    .collect();
                let borrowed = RecipientFacts {
                    transfers: &transfers,
                    organisation: owned.organisation.as_deref(),
                };
                collect_refusals(&[check::recipient(regime, name, &countries, &borrowed)])
            })
        }
        Declaration::Activity(activity) => {
            read(declaration, facts, |owned: facts::OwnedActivityFacts| {
                let borrowed = owned.as_borrowed();
                collect_refusals(&[
                    check::activity_basis(regime, name, &borrowed),
                    check::activity_direct_marketing(name, &borrowed),
                    check::activity_consent_gate(name, activity.gate(), &borrowed),
                    check::activity_direct_marketing_gate(name, activity.gate(), &borrowed),
                    check::activity_special(name, activity.gate(), &borrowed),
                    check::activity_criminal(name, &borrowed),
                    check::activity_automated(
                        name,
                        activity.automated_decisions().len(),
                        activity.gate(),
                        &borrowed,
                    ),
                    check::activity_restricted(
                        name,
                        activity.when_restricted(),
                        activity.gate(),
                        &borrowed,
                    ),
                ])
            })
        }
        Declaration::Category(category) => {
            read(declaration, facts, |owned: facts::OwnedCategoryFacts| {
                let borrowed = owned.as_borrowed();
                let mut without_special: Option<&str> = None;
                let mut without_criminal: Option<&str> = None;
                let mut automated_disallowed: Option<(&str, String)> = None;

                for activity in category.activities() {
                    let Some(act_json) = activity.facts().get(regime_name) else {
                        continue;
                    };
                    let Ok(act_facts) = serde_json::from_str::<facts::OwnedActivityFacts>(act_json)
                    else {
                        continue;
                    };
                    if without_special.is_none() && act_facts.special.is_none() {
                        without_special = Some(activity.name());
                    }
                    if without_criminal.is_none() && act_facts.criminal.is_none() {
                        without_criminal = Some(activity.name());
                    }
                    if automated_disallowed.is_none()
                        && !activity.automated_decisions().is_empty()
                        && let Some(cond) = act_facts.special.as_deref()
                        && !check::allows_automated_special(cond)
                    {
                        automated_disallowed = Some((activity.name(), cond.to_owned()));
                    }
                }

                let disallowed_borrowed = automated_disallowed
                    .as_ref()
                    .map(|(act, cond)| (*act, cond.as_str()));

                collect_refusals(&[
                    check::category_kind(name, &borrowed),
                    check::category_special(name, &borrowed, without_special),
                    check::category_criminal(name, &borrowed, without_criminal),
                    check::category_automated_special(name, &borrowed, disallowed_borrowed),
                ])
            })
        }
        Declaration::Hold(_) => read(declaration, facts, |owned: facts::OwnedHoldFacts| {
            let borrowed = owned.as_borrowed();
            collect_refusals(&[check::hold_ground(name, &borrowed)])
        }),
    }
}

// [spec:pgorm:def:gdpr.regime]
// [spec:pgorm:req:gdpr.checks]
impl Regime for Gdpr {
    const NAME: &'static str = "gdpr";

    fn refusals(declaration: Declaration<'_>, facts: &str) -> Vec<String> {
        regime_refusals(RegimeKind::Gdpr, Self::NAME, declaration, facts)
    }

    fn check<R: Regimes, Cx: ScopeContext>(_: &Inventory<R, Cx>) -> Vec<String> {
        Vec::new()
    }
}

// [spec:pgorm:def:gdpr.regime]
// [spec:pgorm:req:gdpr.checks]
impl Regime for UkGdpr {
    const NAME: &'static str = "uk_gdpr";

    fn refusals(declaration: Declaration<'_>, facts: &str) -> Vec<String> {
        regime_refusals(RegimeKind::UkGdpr, Self::NAME, declaration, facts)
    }

    fn check<R: Regimes, Cx: ScopeContext>(_: &Inventory<R, Cx>) -> Vec<String> {
        Vec::new()
    }
}
