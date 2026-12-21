//! A processor's report per customer ([`Inventory::processor_report`]): one
//! section per [`Customer`] the program names, listing the activities marked
//! `processor`, their purposes, categories and retention, recipients with
//! kinds and countries, and automated decisions.

use std::fmt;

use serde::Serialize;

use super::super::{CategoryDef, Period, RecipientDef, Retain};
use super::Inventory;

/// One customer a program acts as a processor for: its name, its contact
/// details and the context its data is held under, as the program states
/// them, since no declaration holds them.
// [spec:pgorm:req:personal.processor-report]
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct Customer {
    /// The customer's name, the controller the program acts for.
    pub name: String,
    /// The customer's contact details, as the program states them.
    pub contact: String,
    /// The context the customer's data is held under (for example a scope
    /// value such as `"bakery_id = 1"`), as the program states it.
    pub context: String,
}

impl Customer {
    /// A customer with its `name`, `contact` details and the `context` its
    /// data is held under.
    pub fn new(
        name: impl Into<String>,
        contact: impl Into<String>,
        context: impl Into<String>,
    ) -> Self {
        Self {
            name: name.into(),
            contact: contact.into(),
            context: context.into(),
        }
    }
}

/// The declarations' share of the record a processor keeps per customer
/// (ISO/IEC 27701 A.2.2.7): one section per [`Customer`] the program names,
/// each listing the activities marked `processor` that the inventory holds.
/// The security measures and each customer's instructions are the
/// organisation's to add.
///
/// Implements [`Serialize`] and [`Display`](fmt::Display), the latter as a
/// Markdown document with one section per customer.
// [spec:pgorm:req:personal.processor-report]
#[derive(Clone, Debug, PartialEq, Serialize)]
#[non_exhaustive]
pub struct ProcessorReport {
    /// One section per customer, in the order given to
    /// [`Inventory::processor_report`].
    pub sections: Vec<CustomerSection>,
}

/// One customer's section of a [`ProcessorReport`].
// [spec:pgorm:req:personal.processor-report]
#[derive(Clone, Debug, PartialEq, Serialize)]
#[non_exhaustive]
pub struct CustomerSection {
    /// The customer, as the program stated it.
    pub customer: Customer,
    /// The inventory's activities marked `processor`, in name order.
    pub activities: Vec<ProcessorActivity>,
}

/// One activity performed as a processor on a customer's behalf, with its
/// purposes, categories and retention, recipients with kinds and countries,
/// and automated decisions.
// [spec:pgorm:req:personal.processor-report]
#[derive(Clone, Debug, PartialEq, Serialize)]
#[non_exhaustive]
pub struct ProcessorActivity {
    /// The activity's name, as declared.
    pub name: String,
    /// The human-readable label printed in Markdown headings and reports.
    pub label: String,
    /// The purposes it processes data for.
    pub purposes: Vec<String>,
    /// The categories it processes, each with its retention, erasure, hold
    /// and facts.
    pub categories: Vec<CategoryDef>,
    /// The recipients it discloses data to, the processor's own processors
    /// among them, each with its kind, countries and facts.
    pub recipients: Vec<RecipientDef>,
    /// The kinds of automated decision it makes or substantially informs.
    pub automated_decisions: Vec<String>,
}

impl<R, Cx> Inventory<R, Cx> {
    /// The processor report for `customers`: one section per [`Customer`],
    /// each listing the inventory's activities marked `processor` with
    /// their purposes, the categories they process and their retention,
    /// their recipients with kinds and countries, and their automated
    /// decisions.
    // [spec:pgorm:req:personal.processor-report]
    pub fn processor_report(&self, customers: &[Customer]) -> ProcessorReport {
        let activities: Vec<ProcessorActivity> = self
            .activities
            .iter()
            .filter(|activity| activity.is_processor())
            .map(|activity| {
                let categories: Vec<CategoryDef> = self
                    .categories
                    .iter()
                    .filter(|category| {
                        category
                            .activities()
                            .iter()
                            .any(|serving| serving.name() == activity.name())
                    })
                    .cloned()
                    .collect();
                let mut recipients: Vec<RecipientDef> = activity.recipients().to_vec();
                recipients.sort_by(|a, b| a.name().cmp(b.name()));
                ProcessorActivity {
                    name: activity.name().to_owned(),
                    label: activity.label().to_owned(),
                    purposes: activity.purposes().to_vec(),
                    categories,
                    recipients,
                    automated_decisions: activity.automated_decisions().to_vec(),
                }
            })
            .collect();
        let sections = customers
            .iter()
            .map(|customer| CustomerSection {
                customer: customer.clone(),
                activities: activities.clone(),
            })
            .collect();
        ProcessorReport { sections }
    }
}

impl fmt::Display for ProcessorReport {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        writeln!(f, "# Processor report")?;
        for section in &self.sections {
            writeln!(f)?;
            writeln!(f, "## {}", section.customer.name)?;
            writeln!(f)?;
            writeln!(f, "- Contact: {}", section.customer.contact)?;
            writeln!(f, "- Context: {}", section.customer.context)?;
            if section.activities.is_empty() {
                writeln!(f)?;
                writeln!(f, "No processor activities declared.")?;
                continue;
            }
            for activity in &section.activities {
                writeln!(f)?;
                writeln!(f, "### {} (`{}`)", activity.label, activity.name)?;
                writeln!(f)?;
                writeln!(f, "- Purposes: {}", activity.purposes.join(", "))?;
                if activity.categories.is_empty() {
                    writeln!(f, "- Categories: none")?;
                } else {
                    writeln!(f, "- Categories:")?;
                    for category in &activity.categories {
                        writeln!(
                            f,
                            "  - {} (`{}`): {}",
                            category.label(),
                            category.name(),
                            retention(category),
                        )?;
                    }
                }
                if activity.recipients.is_empty() {
                    writeln!(f, "- Recipients: none")?;
                } else {
                    writeln!(f, "- Recipients:")?;
                    for recipient in &activity.recipients {
                        writeln!(
                            f,
                            "  - {} (`{}`): {} ({})",
                            recipient.label(),
                            recipient.name(),
                            recipient.kind().as_str(),
                            recipient.countries().join(", "),
                        )?;
                    }
                }
                let decisions = match activity.automated_decisions.is_empty() {
                    true => "none".to_owned(),
                    false => activity.automated_decisions.join(", "),
                };
                writeln!(f, "- Automated decisions: {decisions}")?;
            }
        }
        Ok(())
    }
}

/// How `category`'s retention reads in Markdown, with its hold if any.
fn retention(category: &CategoryDef) -> String {
    let base = match category.retain() {
        Retain::UntilErasure => "until erasure".to_owned(),
        Retain::UntilDeleted => "until deleted".to_owned(),
        Retain::For { period, from } => {
            let span = match *period {
                Period::Days(n) => format!("{n} days"),
                Period::Months(n) => format!("{n} months"),
                Period::Years(n) => format!("{n} years"),
            };
            match from {
                Some(column) => format!("{span} from `{column}`"),
                None => span,
            }
        }
    };
    match category.hold() {
        Some(hold) => format!("{base} (held for {})", hold.label()),
        None => base,
    }
}
