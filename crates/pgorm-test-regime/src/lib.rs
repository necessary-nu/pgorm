//! The ledger: a personal-data regime written as a crate other than pgorm
//! writes one, so pgorm's tests hold the regimes' interface to the path a
//! third-party regime takes. It is no law's.
//!
//! The ledger asks each activity its `basis`, `Consent`, `Contract` or
//! `Duty`, the register `entry` it is recorded under, and whether its
//! automated decisions are `reviewed`; each recipient whether it is
//! `vetted`; each personal category whether it is `sensitive`; and each hold
//! its `ground`, `Law` or `Claims`. Its derives, beside the core's, write
//! the facts from `#[ledger(..)]`:
//!
//! ```
//! use pgorm::personal::{Activity, Recipient};
//! use pgorm_test_regime as ledger;
//!
//! #[derive(Recipient, ledger::Recipient)]
//! #[pgorm(kind = Processor, countries = ["AU"])]
//! #[ledger(vetted = true)]
//! pub struct Hosting;
//!
//! #[derive(Activity, ledger::Activity)]
//! #[pgorm(
//!     purposes = ["teaching"],
//!     recipients = (Hosting,),
//!     gate = none,
//!     automated_decisions = [],
//! )]
//! #[ledger(basis = Contract, entry = 1)]
//! pub struct Teaching;
//!
//! use pgorm::personal::Under;
//! assert_eq!(
//!     <Teaching as Under<ledger::Ledger>>::facts(),
//!     r#"{"basis":"Contract","entry":1,"reviewed":false}"#,
//! );
//! ```
//!
//! What the facts cannot mean does not compile, each refusal a constant
//! over [`check`]'s functions, which read the core's keys on the same
//! declaration (an activity's gate and automated decisions) and other
//! declarations' facts (a category's activities'); [`Ledger`]'s
//! [`Regime::refusals`] reads facts back from their JSON and refuses them
//! with the same functions, so a declaration built as the program runs is
//! refused in the same words; and [`Regime::check`] refuses two activities
//! recorded under one entry, which only the whole inventory shows.
//! [`Register`] is its report over an inventory, [`Portable`] its report
//! over a subject's export and [`ErasureNotice`] its report over an
//! erasure.

use std::fmt;

use pgorm::ScopeContext;
use pgorm::personal::check::Refusal;
use pgorm::personal::{
    self as declared, CategoryDef, Declaration, ErasureReport, Inventory, PersonalData, Regime,
    RegimeReport, Regimes, ReportOfErasure, ReportOfExport, ReportOfInventory, SubjectExport,
};
use serde::{Deserialize, Serialize};

#[doc(hidden)]
pub use pgorm;
/// The derives adding the ledger's facts to a recipient, an activity, a
/// personal category and a hold, each reading `#[ledger(..)]` and
/// implementing `Under<Ledger>` and the ledger's own trait for it.
pub use pgorm_test_regime_derive::{Activity, Category, Hold, Recipient};
#[doc(hidden)]
pub use serde_json;

#[derive(Debug)]
pub struct Ledger;

/// A recipient's facts under the ledger.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RecipientFacts {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vetted: Option<bool>,
}

/// An activity's facts under the ledger.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ActivityFacts<'a> {
    /// Its basis as written, `Consent`, `Contract` or `Duty`: required.
    #[serde(default, borrow, skip_serializing_if = "Option::is_none")]
    pub basis: Option<&'a str>,
    /// The register entry it is recorded under: required.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub entry: Option<u32>,
    #[serde(default)]
    pub reviewed: bool,
}

/// A personal category's facts under the ledger.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CategoryFacts {
    #[serde(default)]
    pub sensitive: bool,
}

/// A hold's facts under the ledger.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HoldFacts<'a> {
    /// Its ground as written, `Law` or `Claims`: required.
    #[serde(default, borrow, skip_serializing_if = "Option::is_none")]
    pub ground: Option<&'a str>,
}

/// A recipient's facts under the ledger, typed, for the derives' constant
/// checks.
#[diagnostic::on_unimplemented(message = "`{Self}` declares no facts of the ledger")]
pub trait LedgerRecipient: declared::Recipient {
    const FACTS: RecipientFacts;
}

/// An activity's facts under the ledger, typed.
#[diagnostic::on_unimplemented(message = "`{Self}` declares no facts of the ledger")]
pub trait LedgerActivity: declared::Activity {
    const FACTS: ActivityFacts<'static>;
}

/// A personal category's facts under the ledger, typed.
#[diagnostic::on_unimplemented(message = "`{Self}` declares no facts of the ledger")]
pub trait LedgerCategory: PersonalData {
    const FACTS: CategoryFacts;
}

/// A hold's facts under the ledger, typed.
#[diagnostic::on_unimplemented(message = "`{Self}` declares no facts of the ledger")]
pub trait LedgerHold: declared::Hold {
    const FACTS: HoldFacts<'static>;
}

/// A category's activities, the core's list of their types, as the ledger
/// reads them in a constant: the first not resting on consent.
#[doc(hidden)]
pub trait LedgerActivities {
    const UNCONSENTED: Option<&'static str>;
}

impl LedgerActivities for () {
    const UNCONSENTED: Option<&'static str> = None;
}

impl<A: LedgerActivity, T: LedgerActivities> LedgerActivities for (A, T) {
    const UNCONSENTED: Option<&'static str> = if check::is_consent(&A::FACTS) {
        T::UNCONSENTED
    } else {
        Some(<A as declared::Activity>::NAME)
    };
}

/// The ledger's refusals as constant functions over its facts: the derives
/// evaluate them as the crate compiles, and [`Ledger`] as an inventory is
/// built, so a declaration is refused in the same words at either time.
pub mod check {
    use pgorm::personal::Gate;
    use pgorm::personal::check::{Refusal, position};

    use super::{ActivityFacts, CategoryFacts, HoldFacts, RecipientFacts};

    const BASES: [&str; 3] = ["Consent", "Contract", "Duty"];
    const GROUNDS: [&str; 2] = ["Law", "Claims"];

    /// Refuse a recipient that does not say whether it is vetted.
    pub const fn vetted<'a>(recipient: &'a str, facts: &RecipientFacts) -> Refusal<'a> {
        if facts.vetted.is_some() {
            return Refusal::NONE;
        }
        Refusal::of(&[
            "the recipient `",
            recipient,
            "` does not say whether it is vetted: the ledger asks `vetted = true` or `false`",
        ])
    }

    /// Refuse an activity naming no basis, or one the ledger has not.
    pub const fn basis<'a>(activity: &'a str, facts: &ActivityFacts<'a>) -> Refusal<'a> {
        match facts.basis {
            None => Refusal::of(&[
                "the activity `",
                activity,
                "` names no basis: the ledger asks `basis = Consent`, `Contract` or `Duty`",
            ]),
            Some(basis) if position(&BASES, basis).is_none() => Refusal::of(&[
                "the activity `",
                activity,
                "` rests on `",
                basis,
                "`, which is no basis of the ledger: a basis is `Consent`, `Contract` or `Duty`",
            ]),
            Some(_) => Refusal::NONE,
        }
    }

    /// Refuse an activity recorded under no register entry.
    pub const fn entry<'a>(activity: &'a str, facts: &ActivityFacts<'_>) -> Refusal<'a> {
        if facts.entry.is_some() {
            return Refusal::NONE;
        }
        Refusal::of(&[
            "the activity `",
            activity,
            "` names no register entry: the ledger records each activity under `entry = n`",
        ])
    }

    pub const fn is_consent(facts: &ActivityFacts<'_>) -> bool {
        matches!(facts.basis, Some(basis) if matches!(position(&BASES, basis), Some(0)))
    }

    /// Refuse an activity resting on consent behind a gate other than
    /// `opt_in`, which reads the core's `gate` on the same declaration.
    pub const fn consent_gate<'a>(
        activity: &'a str,
        gate: Gate,
        facts: &ActivityFacts<'_>,
    ) -> Refusal<'a> {
        if !is_consent(facts) || matches!(gate, Gate::OptIn) {
            return Refusal::NONE;
        }
        Refusal::of(&[
            "the activity `",
            activity,
            "` rests on consent under the ledger and its gate is not `opt_in`: the consent is \
             what the gate records",
        ])
    }

    /// Refuse an activity making automated decisions the ledger has not
    /// reviewed, which reads the core's `automated_decisions`.
    pub const fn reviewed<'a>(
        activity: &'a str,
        automated: usize,
        facts: &ActivityFacts<'_>,
    ) -> Refusal<'a> {
        if automated == 0 || facts.reviewed {
            return Refusal::NONE;
        }
        Refusal::of(&[
            "the activity `",
            activity,
            "` makes automated decisions the ledger has not reviewed: it says `reviewed`",
        ])
    }

    /// Refuse a sensitive category processed by an activity not resting on
    /// consent, `unconsented` naming the first, which reads another
    /// declaration's facts.
    pub const fn sensitive<'a>(
        category: &'a str,
        facts: &CategoryFacts,
        unconsented: Option<&'a str>,
    ) -> Refusal<'a> {
        match unconsented {
            Some(activity) if facts.sensitive => Refusal::of(&[
                "the sensitive category `",
                category,
                "` is processed by the activity `",
                activity,
                "`, which does not rest on consent under the ledger: sensitive data is \
                 processed on consent alone",
            ]),
            _ => Refusal::NONE,
        }
    }

    /// Refuse a hold naming no ground, or one the ledger has not.
    pub const fn ground<'a>(hold: &'a str, facts: &HoldFacts<'a>) -> Refusal<'a> {
        match facts.ground {
            None => Refusal::of(&[
                "the hold `",
                hold,
                "` names no ground: the ledger asks `ground = Law` or `Claims`",
            ]),
            Some(ground) if position(&GROUNDS, ground).is_none() => Refusal::of(&[
                "the hold `",
                hold,
                "` rests on `",
                ground,
                "`, which is no ground of the ledger: a ground is `Law` or `Claims`",
            ]),
            Some(_) => Refusal::NONE,
        }
    }
}

/// The messages of what `checks` refuses of `facts` read back from their
/// JSON, or the refusal of JSON the ledger cannot read.
fn read<'a, T: Deserialize<'a>>(
    declaration: Declaration<'a>,
    facts: &'a str,
    checks: impl FnOnce(T) -> Vec<Refusal<'a>>,
) -> Vec<String> {
    match serde_json::from_str::<T>(facts) {
        Ok(facts) => checks(facts).iter().filter_map(Refusal::message).collect(),
        Err(error) => vec![format!(
            "the {} `{}`'s facts cannot be read: {error}",
            declaration.kind(),
            declaration.name()
        )],
    }
}

impl Regime for Ledger {
    const NAME: &'static str = "ledger";

    fn refusals(declaration: Declaration<'_>, facts: &str) -> Vec<String> {
        let name = declaration.name();
        match declaration {
            Declaration::Recipient(_) => read(declaration, facts, |facts: RecipientFacts| {
                vec![check::vetted(name, &facts)]
            }),
            Declaration::Activity(activity) => read(declaration, facts, |facts: ActivityFacts| {
                vec![
                    check::basis(name, &facts),
                    check::entry(name, &facts),
                    check::consent_gate(name, activity.gate(), &facts),
                    check::reviewed(name, activity.automated_decisions().len(), &facts),
                ]
            }),
            Declaration::Category(category) => read(declaration, facts, |facts: CategoryFacts| {
                let unconsented = category.activities().iter().find(|activity| {
                    activity
                        .facts()
                        .get(Self::NAME)
                        .and_then(|facts| serde_json::from_str::<ActivityFacts>(facts).ok())
                        .is_some_and(|facts| !check::is_consent(&facts))
                });
                vec![check::sensitive(
                    name,
                    &facts,
                    unconsented.map(|activity| activity.name()),
                )]
            }),
            Declaration::Hold(_) => read(declaration, facts, |facts: HoldFacts| {
                vec![check::ground(name, &facts)]
            }),
        }
    }

    fn check<R: Regimes, Cx: ScopeContext>(inventory: &Inventory<R, Cx>) -> Vec<String> {
        let entries = entries(inventory);
        let mut refusals = Vec::new();
        for (index, (entry, activity)) in entries.iter().enumerate() {
            if let Some((_, first)) = entries[..index].iter().find(|(seen, _)| seen == entry) {
                refusals.push(format!(
                    "the activities `{first}` and `{activity}` are recorded under one register \
                     entry, {entry}: an entry records one activity"
                ));
            }
        }
        refusals
    }
}

/// Each activity of `inventory` recorded in the register, by its entry, in
/// the order of their names.
fn entries<R, Cx>(inventory: &Inventory<R, Cx>) -> Vec<(u32, String)> {
    inventory
        .activities()
        .iter()
        .filter_map(|activity| {
            let facts = activity.facts().get(Ledger::NAME)?;
            let entry = serde_json::from_str::<ActivityFacts>(facts).ok()?.entry?;
            Some((entry, activity.name().to_owned()))
        })
        .collect()
}

/// The ledger's register: each activity the inventory's fields serve,
/// recorded by its entry, from the facts the inventory carries and the
/// keeper the program names, which no declaration holds.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Register {
    /// Who keeps the register, as the program names them.
    pub keeper: String,
    /// The entries, in the order of their numbers.
    pub entries: Vec<Entry>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Entry {
    pub entry: u32,
    pub activity: String,
    pub label: String,
    pub basis: String,
    /// The labels of the categories it processes, a sensitive one marked
    /// so.
    pub categories: Vec<String>,
    /// The recipients it discloses to, each with whether it is vetted.
    pub recipients: Vec<(String, bool)>,
}

impl RegimeReport for Register {
    type Regime = Ledger;
}

impl ReportOfInventory for Register {
    type Supplied = str;

    fn of_inventory<R: Regimes, Cx: ScopeContext>(
        inventory: &Inventory<R, Cx>,
        keeper: &str,
    ) -> Self {
        let mut entries: Vec<Entry> = inventory
            .activities()
            .iter()
            .filter_map(|activity| {
                let facts = activity.facts().get(Ledger::NAME)?;
                let facts = serde_json::from_str::<ActivityFacts>(facts).ok()?;
                let categories = inventory
                    .categories()
                    .iter()
                    .filter(|category| {
                        category
                            .activities()
                            .iter()
                            .any(|processing| processing.name() == activity.name())
                    })
                    .map(|category| {
                        let sensitive = category
                            .facts()
                            .get(Ledger::NAME)
                            .and_then(|facts| serde_json::from_str::<CategoryFacts>(facts).ok())
                            .is_some_and(|facts| facts.sensitive);
                        match sensitive {
                            true => format!("{} (sensitive)", category.label()),
                            false => category.label().to_owned(),
                        }
                    })
                    .collect();
                let recipients = activity
                    .recipients()
                    .iter()
                    .map(|recipient| {
                        let vetted = recipient
                            .facts()
                            .get(Ledger::NAME)
                            .and_then(|facts| serde_json::from_str::<RecipientFacts>(facts).ok())
                            .and_then(|facts| facts.vetted)
                            .unwrap_or(false);
                        (recipient.label().to_owned(), vetted)
                    })
                    .collect();
                Some(Entry {
                    entry: facts.entry?,
                    activity: activity.name().to_owned(),
                    label: activity.label().to_owned(),
                    basis: facts.basis?.to_owned(),
                    categories,
                    recipients,
                })
            })
            .collect();
        entries.sort_by_key(|entry| entry.entry);
        Self {
            keeper: keeper.to_owned(),
            entries,
        }
    }
}

impl fmt::Display for Register {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        writeln!(f, "# Register kept by {}", self.keeper)?;
        for entry in &self.entries {
            writeln!(f)?;
            writeln!(f, "## Entry {}: {}", entry.entry, entry.label)?;
            writeln!(f)?;
            writeln!(f, "- Activity: `{}`", entry.activity)?;
            writeln!(f, "- Basis: {}", entry.basis)?;
            writeln!(f, "- Categories: {}", entry.categories.join(", "))?;
            let recipients: Vec<String> = entry
                .recipients
                .iter()
                .map(|(label, vetted)| match vetted {
                    true => format!("{label} (vetted)"),
                    false => label.clone(),
                })
                .collect();
            writeln!(f, "- Recipients: {}", recipients.join(", "))?;
        }
        Ok(())
    }
}

/// The facts under the ledger `T` of a declaration whose facts are `facts`,
/// `None` where it gives none or they cannot be read.
fn facts_of<'a, T: Deserialize<'a>>(facts: &'a declared::RegimeFacts) -> Option<T> {
    serde_json::from_str(facts.get(Ledger::NAME)?).ok()
}

/// Whether `category` is processed by an activity the ledger records as
/// resting on consent or a contract, which makes its fields portable.
fn portable(category: &CategoryDef) -> bool {
    category.activities().iter().any(|activity| {
        facts_of::<ActivityFacts>(activity.facts())
            .and_then(|facts| facts.basis)
            .is_some_and(|basis| basis == "Consent" || basis == "Contract")
    })
}

/// The ledger's report over a subject's export: the fields the subject may
/// take elsewhere, those of a category an activity resting on consent or a
/// contract processes, each with its label and value.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Portable {
    /// The subject's label and identifier, `Educators 7`.
    pub subject: String,
    /// Each portable field's label and value, in the export's order.
    pub fields: Vec<(String, serde_json::Value)>,
}

impl RegimeReport for Portable {
    type Regime = Ledger;
}

impl ReportOfExport for Portable {
    type Supplied = ();

    fn of_export(export: &SubjectExport, (): &()) -> Self {
        let fields = export
            .tables
            .iter()
            .flat_map(|table| &table.rows)
            .flat_map(|row| &row.fields)
            .filter(|field| {
                export
                    .categories
                    .iter()
                    .any(|category| category.name() == field.category && portable(category))
            })
            .map(|field| (field.label.clone(), field.value.clone()))
            .collect();
        Self {
            subject: format!("{} {}", export.subject.label, export.subject.id),
            fields,
        }
    }
}

impl fmt::Display for Portable {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        writeln!(f, "# Portable data of {}", self.subject)?;
        writeln!(f)?;
        for (label, value) in &self.fields {
            writeln!(f, "- {label}: {value}")?;
        }
        Ok(())
    }
}

/// The ledger's report over an erasure: the categories erased, those kept
/// and the ground the ledger keeps each on, and the recipients to tell,
/// each with whether the ledger records it vetted.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ErasureNotice {
    /// The labels of the categories whose fields were erased or
    /// pseudonymised.
    pub erased: Vec<String>,
    /// Each held category's label and the ground its hold rests on.
    pub kept: Vec<(String, String)>,
    /// Each recipient the subject's data reached, by label, with whether it
    /// is vetted.
    pub recipients: Vec<(String, bool)>,
}

impl RegimeReport for ErasureNotice {
    type Regime = Ledger;
}

impl ReportOfErasure for ErasureNotice {
    type Supplied = ();

    fn of_erasure(erasure: &ErasureReport, (): &()) -> Self {
        let label = |name: &str| {
            erasure
                .categories
                .iter()
                .find(|category| category.name() == name)
                .map_or_else(|| name.to_owned(), |category| category.label().to_owned())
        };
        let mut erased: Vec<String> = Vec::new();
        let mut kept: Vec<(String, String)> = Vec::new();
        for table in &erasure.tables {
            let changed = table
                .erased
                .iter()
                .map(|field| &field.category)
                .chain(table.pseudonymised.iter().map(|field| &field.category));
            for category in changed {
                let category = label(category);
                if !erased.contains(&category) {
                    erased.push(category);
                }
            }
            for held in &table.held {
                let ground = erasure
                    .categories
                    .iter()
                    .find(|category| category.name() == held.category)
                    .and_then(CategoryDef::hold)
                    .and_then(|hold| facts_of::<HoldFacts>(hold.facts()))
                    .and_then(|facts| facts.ground)
                    .unwrap_or("none")
                    .to_owned();
                let entry = (label(&held.category), ground);
                if !kept.contains(&entry) {
                    kept.push(entry);
                }
            }
        }
        let recipients = erasure
            .recipients
            .declared
            .iter()
            .map(|recipient| {
                let vetted = facts_of::<RecipientFacts>(recipient.facts())
                    .and_then(|facts| facts.vetted)
                    .unwrap_or(false);
                (recipient.label().to_owned(), vetted)
            })
            .collect();
        Self {
            erased,
            kept,
            recipients,
        }
    }
}

impl fmt::Display for ErasureNotice {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        writeln!(f, "# Erasure notice")?;
        writeln!(f)?;
        writeln!(f, "- Erased: {}", self.erased.join(", "))?;
        for (category, ground) in &self.kept {
            writeln!(f, "- Kept: {category}, on the ground {ground}")?;
        }
        for (recipient, vetted) in &self.recipients {
            match vetted {
                true => writeln!(f, "- Tell: {recipient} (vetted)")?,
                false => writeln!(f, "- Tell: {recipient}")?,
            }
        }
        Ok(())
    }
}
