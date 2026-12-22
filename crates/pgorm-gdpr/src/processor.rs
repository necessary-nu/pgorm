//! Art. 30(2) processor records of processing activities ([`ProcessorRecords`]).

use std::fmt;

use pgorm::ScopeContext;
use pgorm::personal::{Customer, Inventory, RegimeReport, Regimes, ReportOfInventory, Source};
use serde::Serialize;

use crate::Gdpr;
use crate::records::{
    CategoryKind, RecipientRecord, applied_gdpr_regimes, category_kind, recipient_record,
    regime_heading, write_recipient_markdown,
};

/// The database's share of the record a processor keeps per customer
/// (Art. 30(2)), generated from the declarations under each GDPR regime the
/// inventory applies (`gdpr`, `uk_gdpr`, or both).
///
/// One section is produced per [`Customer`] the program names, carrying the
/// customer's name, contact details and scope context (Art. 30(2)(a)), the
/// processor activities with their purposes and categories (Art. 30(2)(b)),
/// and the recipients' third-country transfers and safeguards (Art. 30(2)(c)).
/// Security measures (Art. 30(2)(d)) are the organisation's to add, and
/// `ProcessorRecords` holds none.
// [spec:pgorm:req:gdpr.processor-records]
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct ProcessorRecords {
    /// One processor record per applied GDPR regime (`"gdpr"`, `"uk_gdpr"`, or
    /// both), in the order the inventory names them.
    pub regimes: Vec<RegimeProcessorRecords>,
}

/// One regime's Art. 30(2) processor record within [`ProcessorRecords`].
// [spec:pgorm:req:gdpr.processor-records]
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct RegimeProcessorRecords {
    /// Regime name: `"gdpr"` or `"uk_gdpr"`.
    pub regime: String,
    /// One section per customer, in the order supplied.
    pub sections: Vec<CustomerProcessorSection>,
}

/// One customer's section of an Art. 30(2) processor record.
// [spec:pgorm:req:gdpr.processor-records]
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct CustomerProcessorSection {
    /// The customer (controller) the processor acts for (Art. 30(2)(a)).
    pub customer: Customer,
    /// Activities performed as processor on the customer's behalf
    /// (Art. 30(2)(b) and (c)).
    pub activities: Vec<ProcessorActivityRecord>,
}

/// One activity performed as processor on a customer's behalf.
// [spec:pgorm:req:gdpr.processor-records]
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct ProcessorActivityRecord {
    /// Machine identifier declared on the activity.
    pub name: String,
    /// Human-readable label shown in reports.
    pub label: String,
    /// Purposes of the processing carried out on the controller's behalf.
    pub purposes: Vec<String>,
    /// Categories of personal data processed under this activity.
    pub categories: Vec<ProcessorCategoryRecord>,
    /// Recipients (sub-processors and others) with their Chapter V transfers
    /// and safeguards (Art. 30(2)(c)).
    pub recipients: Vec<RecipientRecord>,
}

/// One category of personal data in a [`ProcessorActivityRecord`].
// [spec:pgorm:req:gdpr.processor-records]
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct ProcessorCategoryRecord {
    /// Machine identifier declared on the category.
    pub name: String,
    /// Human-readable label shown in reports.
    pub label: String,
    /// Ordinary, special (Art. 9) or criminal (Art. 10).
    pub kind: CategoryKind,
    /// Where its data comes from (`subject`, `derived`, or
    /// `third_party: <name>`).
    pub source: String,
}

impl ProcessorRecords {
    /// Compute the processor's Art. 30(2) record from `inventory` for
    /// `customers`, under each applied GDPR regime (`Gdpr`, `UkGdpr`, or both).
    // [spec:pgorm:req:gdpr.processor-records]
    pub fn of<R: Regimes, Cx: ScopeContext>(
        inventory: &Inventory<R, Cx>,
        customers: &[Customer],
    ) -> Self {
        let base = inventory.processor_report(customers);
        let regimes = applied_gdpr_regimes(&inventory.applied_regimes())
            .into_iter()
            .map(|regime| {
                let sections = base
                    .sections
                    .iter()
                    .map(|section| {
                        let activities = section
                            .activities
                            .iter()
                            .map(|activity| {
                                let categories = activity
                                    .categories
                                    .iter()
                                    .filter(|cat| cat.is_personal())
                                    .map(|cat| {
                                        let source = match cat.source() {
                                            Source::Subject => "subject".to_owned(),
                                            Source::Derived => "derived".to_owned(),
                                            Source::ThirdParty(name) => {
                                                format!("third_party: {name}")
                                            }
                                        };
                                        ProcessorCategoryRecord {
                                            name: cat.name().to_owned(),
                                            label: cat.label().to_owned(),
                                            kind: category_kind(cat.facts(), regime),
                                            source,
                                        }
                                    })
                                    .collect();
                                let recipients = activity
                                    .recipients
                                    .iter()
                                    .map(|recipient| recipient_record(recipient, regime))
                                    .collect();
                                ProcessorActivityRecord {
                                    name: activity.name.clone(),
                                    label: activity.label.clone(),
                                    purposes: activity.purposes.clone(),
                                    categories,
                                    recipients,
                                }
                            })
                            .collect();
                        CustomerProcessorSection {
                            customer: section.customer.clone(),
                            activities,
                        }
                    })
                    .collect();
                RegimeProcessorRecords {
                    regime: regime.to_owned(),
                    sections,
                }
            })
            .collect();
        Self { regimes }
    }

    /// Look up one regime's processor record by name (`"gdpr"` or `"uk_gdpr"`).
    pub fn regime(&self, name: &str) -> Option<&RegimeProcessorRecords> {
        self.regimes.iter().find(|r| r.regime == name)
    }
}

impl RegimeReport for ProcessorRecords {
    type Regime = Gdpr;
}

impl ReportOfInventory for ProcessorRecords {
    type Supplied = [Customer];

    fn of_inventory<R: Regimes, Cx: ScopeContext>(
        inventory: &Inventory<R, Cx>,
        customers: &[Customer],
    ) -> Self {
        Self::of(inventory, customers)
    }
}

fn write_customer_section(
    f: &mut fmt::Formatter<'_>,
    customer_heading: &str,
    activity_heading: &str,
    section: &CustomerProcessorSection,
) -> fmt::Result {
    writeln!(f)?;
    writeln!(f, "{customer_heading} {}", section.customer.name)?;
    writeln!(f)?;
    writeln!(f, "- Contact: {}", section.customer.contact)?;
    writeln!(f, "- Context: {}", section.customer.context)?;
    if section.activities.is_empty() {
        writeln!(f)?;
        writeln!(f, "No processor activities declared.")?;
        return Ok(());
    }
    for activity in &section.activities {
        writeln!(f)?;
        writeln!(
            f,
            "{activity_heading} {} (`{}`)",
            activity.label, activity.name
        )?;
        writeln!(f)?;
        writeln!(f, "- Purposes: {}", activity.purposes.join(", "))?;
        if activity.categories.is_empty() {
            writeln!(f, "- Categories: none")?;
        } else {
            writeln!(f, "- Categories:")?;
            for category in &activity.categories {
                writeln!(
                    f,
                    "  - **{}** (`{}`, {}, source: {})",
                    category.label, category.name, category.kind, category.source,
                )?;
            }
        }
        if activity.recipients.is_empty() {
            writeln!(f, "- Recipients: none")?;
        } else {
            writeln!(f, "- Recipients:")?;
            for recipient in &activity.recipients {
                write_recipient_markdown(f, recipient)?;
            }
        }
    }
    Ok(())
}

impl fmt::Display for ProcessorRecords {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.regimes.as_slice() {
            [] => {
                writeln!(f, "# Processor records of processing activities")?;
                writeln!(f)?;
                writeln!(f, "No GDPR or UK GDPR regime applied.")?;
            }
            [only] => {
                writeln!(
                    f,
                    "# Processor records of processing activities ({})",
                    regime_heading(&only.regime)
                )?;
                for section in &only.sections {
                    write_customer_section(f, "##", "###", section)?;
                }
            }
            many => {
                writeln!(f, "# Processor records of processing activities")?;
                for regime in many {
                    writeln!(f)?;
                    writeln!(f, "## {}", regime_heading(&regime.regime))?;
                    for section in &regime.sections {
                        write_customer_section(f, "###", "####", section)?;
                    }
                }
            }
        }
        Ok(())
    }
}
