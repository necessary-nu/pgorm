//! The inventory report ([`Inventory::report`]): the inventory as neutral
//! data no law shapes — classification scheme and levels in rank order,
//! subjects, recipients, activities, categories (personal and classified)
//! with their columns and gates, holds, evidence retention, function
//! security, scopes, and each declaration's facts under each applied
//! regime — serializable as JSON and displayable as a Markdown document
//! with one section per classification level, then per activity.

use std::fmt;

use serde::Serialize;

use super::super::{
    Erase, Gate, Period, RecipientDef, RegimeFacts, Retain, Source, WhenRestricted,
};
use super::serialize::spelled;
use super::tables::Tables;
use super::{FunctionSecurity, Inventory};
use crate::TableShape;

/// The default schema when a `TableShape` names none.
const DEFAULT_SCHEMA: &str = "public";

/// The inventory as data no law shapes: the organisation's data map and the
/// neutral foundation a regime's reports are computed from.
///
/// Only declarations reached by the inventory's tables (plus the evidence
/// hold) appear in it. Implements [`Serialize`] and
/// [`Display`](fmt::Display), the latter as a Markdown document with one
/// section per classification level (in rank order), then per activity.
// [spec:pgorm:req:personal.report]
#[derive(Clone, Debug, PartialEq, Serialize)]
#[non_exhaustive]
pub struct InventoryReport {
    /// The classification scheme and its levels in rank order, `None` when
    /// no category names a level.
    pub classification: Option<ReportClassification>,
    /// Each subject reached by the inventory's tables, in name order.
    pub subjects: Vec<ReportSubject>,
    /// Each recipient reached by the inventory's activities, in name order,
    /// carrying its kind, countries and applied-regime facts.
    pub recipients: Vec<RecipientDef>,
    /// Each activity serving a category of the inventory, in name order.
    pub activities: Vec<ReportActivity>,
    /// Each category (personal or classified) held by the inventory's
    /// tables, in name order.
    pub categories: Vec<ReportCategory>,
    /// Each hold keeping categories or evidence, in name order.
    pub holds: Vec<ReportHold>,
    /// The evidence's retention period and hold.
    pub evidence: ReportEvidence,
    /// The security the layer's functions run under.
    pub function_security: FunctionSecurity,
    /// The scopes the inventory's context holds, in name order.
    pub scopes: Vec<ReportScope>,
    /// The names of the regimes the inventory applies, in the order named.
    pub regimes: Vec<String>,
}

/// The classification scheme and its levels in rank order, lowest first.
// [spec:pgorm:req:personal.report]
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct ReportClassification {
    /// Identifier declared on the classification scheme.
    pub name: String,
    /// The levels in rank order, `0` the lowest.
    pub levels: Vec<ReportLevel>,
}

/// One level of a [`ReportClassification`].
// [spec:pgorm:req:personal.report]
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct ReportLevel {
    /// Machine identifier for this level.
    pub name: String,
    /// The level's human-readable label.
    pub label: String,
    /// The level's rank, `0` the lowest.
    pub rank: usize,
}

/// A schema-qualified table reference in an [`InventoryReport`].
// [spec:pgorm:req:personal.report]
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct ReportTable {
    /// The table's schema, `public` when unqualified.
    pub schema: String,
    /// The table's name, unqualified.
    pub table: String,
}

/// One subject in an [`InventoryReport`].
// [spec:pgorm:req:personal.report]
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct ReportSubject {
    /// Machine identifier declared on the subject.
    pub name: String,
    /// Human-readable label shown in reports.
    pub label: String,
    /// The subject's home table, when the inventory holds one.
    pub home_table: Option<ReportTable>,
}

/// One processing activity in an [`InventoryReport`].
// [spec:pgorm:req:personal.report]
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct ReportActivity {
    /// Machine identifier declared on the activity.
    pub name: String,
    /// Human-readable label shown in reports.
    pub label: String,
    /// The purposes it processes data for.
    pub purposes: Vec<String>,
    /// The names of the recipients it discloses data to, sorted.
    pub recipients: Vec<String>,
    /// Which subjects' data it processes by their choices.
    pub gate: Gate,
    /// The kinds of automated decision it makes or substantially informs.
    pub automated_decisions: Vec<String>,
    /// What it does with a restricted subject's data.
    pub when_restricted: WhenRestricted,
    /// Whether it is performed as a processor on a customer's behalf.
    pub processor: bool,
    /// The names of the subjects whose fields this activity processes,
    /// sorted.
    pub subjects: Vec<String>,
    /// The names of the categories this activity processes, sorted.
    pub categories: Vec<String>,
    /// Its facts under each regime the inventory applies.
    pub facts: RegimeFacts,
}

/// How long a category is kept, as an [`InventoryReport`] represents it.
// [spec:pgorm:req:personal.report]
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ReportRetention {
    /// Kept until the subject is erased (or the program deletes the row).
    UntilErasure,
    /// Kept until the program deletes the row (classified data).
    UntilDeleted,
    /// Kept for a period counted from a clock column.
    For {
        /// Retention duration counted from the clock column (e.g. `6 years`).
        period: Period,
        /// The default clock column named on the category, if any.
        from: Option<String>,
    },
}

/// One table column holding a [`ReportCategory`].
// [spec:pgorm:req:personal.report]
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct ReportColumn {
    /// The table's schema, `public` when unqualified.
    pub schema: String,
    /// The table's name, unqualified.
    pub table: String,
    /// The database column's name.
    pub column: String,
    /// The Rust field name (or column name when declared as data).
    pub field: String,
    /// Human-readable label from the field or column declaration.
    pub label: String,
}

/// One gate a [`ReportCategory`] carries.
// [spec:pgorm:req:personal.report]
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct ReportGate {
    /// The activity whose choice this gate reads.
    pub activity: String,
    /// The gate (`opt_in` or `opt_out`).
    pub gate: Gate,
    /// Whether this gate is carried across every activity serving the
    /// category because the category's source is `derived` and the activity
    /// is gated `opt_in`.
    pub derived: bool,
}

/// One category (personal or classified) in an [`InventoryReport`].
// [spec:pgorm:req:personal.report]
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct ReportCategory {
    /// Machine identifier declared on the category.
    pub name: String,
    /// Human-readable label shown in reports.
    pub label: String,
    /// `true` for personal data, `false` for classified data relating to no
    /// subject.
    pub personal: bool,
    /// The names of the activities serving this category, sorted.
    pub activities: Vec<String>,
    /// The classification level's name, when levelled.
    pub level: Option<String>,
    /// Where its data comes from (`subject`, `derived`, or
    /// `third_party: <name>`).
    pub source: String,
    /// How long its fields are kept.
    pub retain: ReportRetention,
    /// Its erasure strategy (`null`, `replace`, `pseudonymise`, or
    /// `delete_row`).
    pub erasure: String,
    /// The replacement value when `erasure` is `replace`.
    pub replacement: Option<String>,
    /// The hold keeping its fields past an erasure, by name.
    pub hold: Option<String>,
    /// Every table and column holding this category, in table and column
    /// order.
    pub columns: Vec<ReportColumn>,
    /// The gates this category carries (each gated activity serving it,
    /// with `derived: true` for `opt_in` activities on a `derived`
    /// category).
    pub gates: Vec<ReportGate>,
    /// Its facts under each regime the inventory applies (empty for
    /// classified categories).
    pub facts: RegimeFacts,
}

/// One hold in an [`InventoryReport`].
// [spec:pgorm:req:personal.report]
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct ReportHold {
    /// Machine identifier declared on the hold.
    pub name: String,
    /// Human-readable label shown in reports.
    pub label: String,
    /// The names of the categories this hold keeps past an erasure, sorted.
    pub categories: Vec<String>,
    /// Whether this hold also keeps the inventory's choices and disclosure
    /// records (its evidence).
    pub evidence: bool,
    /// Its facts under each regime the inventory applies.
    pub facts: RegimeFacts,
}

/// The evidence's retention and hold in an [`InventoryReport`].
// [spec:pgorm:req:personal.report]
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct ReportEvidence {
    /// How long choices and disclosure records are kept.
    pub retain: Period,
    /// The evidence hold's name.
    pub hold: String,
    /// Human-readable label of the evidence hold.
    pub hold_label: String,
}

/// One scope of the inventory's context in an [`InventoryReport`].
// [spec:pgorm:req:personal.report]
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct ReportScope {
    /// The scope's Rust type name.
    pub name: String,
    /// The parameter name used by the generated layer functions.
    pub parameter: String,
    /// Each table and column scoped by this scope, in table order.
    pub tables: Vec<ReportScopeColumn>,
}

/// One table column scoped by a [`ReportScope`].
// [spec:pgorm:req:personal.report]
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct ReportScopeColumn {
    /// The table's schema, `public` when unqualified.
    pub schema: String,
    /// The table's name, unqualified.
    pub table: String,
    /// The column holding the scope's value.
    pub column: String,
}

impl<R, Cx> Inventory<R, Cx> {
    /// The neutral inventory report: classification scheme and levels in
    /// rank order, subjects, recipients, activities, categories (personal
    /// and classified) with their columns and gates, holds, evidence,
    /// function security, scopes, and each declaration's facts under each
    /// regime the inventory applies.
    ///
    /// Only declarations reached by the inventory's tables (plus the
    /// evidence hold) appear in it.
    // [spec:pgorm:req:personal.report]
    pub fn report(&self) -> InventoryReport {
        let classification = self.scheme.as_ref().map(|scheme| ReportClassification {
            name: scheme.name().to_owned(),
            levels: scheme
                .levels()
                .iter()
                .enumerate()
                .map(|(rank, level)| ReportLevel {
                    name: level.name().to_owned(),
                    label: level.label().to_owned(),
                    rank,
                })
                .collect(),
        });

        let subjects: Vec<ReportSubject> = self
            .subjects
            .iter()
            .map(|subject| ReportSubject {
                name: subject.name().to_owned(),
                label: subject.label().to_owned(),
                home_table: self.home_table(subject.name()).map(report_table),
            })
            .collect();

        let recipients = self.recipients.clone();

        let mut sorted_tables: Vec<(usize, &TableShape, ReportTable)> = self
            .tables
            .iter()
            .enumerate()
            .map(|(idx, shape)| (idx, shape, report_table(shape)))
            .collect();
        sorted_tables.sort_by(|a, b| (&a.2.schema, &a.2.table).cmp(&(&b.2.schema, &b.2.table)));

        let tables_helper = Tables::new(&self.tables);
        let activities = self.build_activities(&tables_helper);
        let categories = self.build_categories(&sorted_tables);
        let holds = self.build_holds();
        let evidence = ReportEvidence {
            retain: self.evidence.retain(),
            hold: self.evidence.hold().name().to_owned(),
            hold_label: self.evidence.hold().label().to_owned(),
        };
        let scopes = self.build_scopes(&sorted_tables);
        let regimes = self
            .applied_regimes()
            .into_iter()
            .map(str::to_owned)
            .collect();

        InventoryReport {
            classification,
            subjects,
            recipients,
            activities,
            categories,
            holds,
            evidence,
            function_security: self.security,
            scopes,
            regimes,
        }
    }

    fn build_activities(&self, tables_helper: &Tables<'_>) -> Vec<ReportActivity> {
        self.activities
            .iter()
            .map(|activity| {
                let mut act_recipients: Vec<String> = activity
                    .recipients()
                    .iter()
                    .map(|r| r.name().to_owned())
                    .collect();
                act_recipients.sort();
                act_recipients.dedup();

                let mut act_categories: Vec<String> = self
                    .categories
                    .iter()
                    .filter(|cat| {
                        cat.activities()
                            .iter()
                            .any(|serving| serving.name() == activity.name())
                    })
                    .map(|cat| cat.name().to_owned())
                    .collect();
                act_categories.sort();
                act_categories.dedup();

                let act_subjects = self.activity_subjects(activity.name(), tables_helper);
                ReportActivity {
                    name: activity.name().to_owned(),
                    label: activity.label().to_owned(),
                    purposes: activity.purposes().to_vec(),
                    recipients: act_recipients,
                    gate: activity.gate(),
                    automated_decisions: activity.automated_decisions().to_vec(),
                    when_restricted: activity.when_restricted(),
                    processor: activity.is_processor(),
                    subjects: act_subjects,
                    categories: act_categories,
                    facts: activity.facts().clone(),
                }
            })
            .collect()
    }

    fn activity_subjects(&self, activity_name: &str, tables_helper: &Tables<'_>) -> Vec<String> {
        let mut subjects = Vec::new();
        for (index, shape) in self.tables.iter().enumerate() {
            for column in &shape.columns {
                let Some((category, _)) = column.def.get_personal() else {
                    continue;
                };
                if !category
                    .activities()
                    .iter()
                    .any(|serving| serving.name() == activity_name)
                {
                    continue;
                }
                for subject in tables_helper.subjects_of(index, column) {
                    let name = subject.name().to_owned();
                    if !subjects.contains(&name) {
                        subjects.push(name);
                    }
                }
            }
        }
        subjects.sort();
        subjects
    }

    fn build_categories(
        &self,
        sorted_tables: &[(usize, &TableShape, ReportTable)],
    ) -> Vec<ReportCategory> {
        self.categories
            .iter()
            .map(|category| {
                let mut cat_activities: Vec<String> = category
                    .activities()
                    .iter()
                    .map(|a| a.name().to_owned())
                    .collect();
                cat_activities.sort();
                cat_activities.dedup();

                let source = match category.source() {
                    Source::Subject => "subject".to_owned(),
                    Source::Derived => "derived".to_owned(),
                    Source::ThirdParty(name) => format!("third_party: {name}"),
                };
                let retain = match category.retain() {
                    Retain::UntilErasure => ReportRetention::UntilErasure,
                    Retain::UntilDeleted => ReportRetention::UntilDeleted,
                    Retain::For { period, from } => ReportRetention::For {
                        period: *period,
                        from: from.clone(),
                    },
                };
                let replacement = match category.erase() {
                    Erase::Replace(value) => Some(value.to_string()),
                    _ => None,
                };
                let columns = category_columns(category.name(), sorted_tables);
                let is_derived = matches!(category.source(), Source::Derived);
                let mut gates: Vec<ReportGate> = category
                    .activities()
                    .iter()
                    .filter(|act| act.gate().is_gated())
                    .map(|act| ReportGate {
                        activity: act.name().to_owned(),
                        gate: act.gate(),
                        derived: is_derived && act.gate() == Gate::OptIn,
                    })
                    .collect();
                gates.sort_by(|a, b| a.activity.cmp(&b.activity));
                gates.dedup_by(|a, b| a.activity == b.activity);

                ReportCategory {
                    name: category.name().to_owned(),
                    label: category.label().to_owned(),
                    personal: category.is_personal(),
                    activities: cat_activities,
                    level: category.level().map(|l| l.name().to_owned()),
                    source,
                    retain,
                    erasure: category.erase().as_str().to_owned(),
                    replacement,
                    hold: category.hold().map(|h| h.name().to_owned()),
                    columns,
                    gates,
                    facts: category.facts().clone(),
                }
            })
            .collect()
    }

    fn build_holds(&self) -> Vec<ReportHold> {
        let evidence_hold_name = self.evidence.hold().name();
        self.holds
            .iter()
            .map(|hold| {
                let mut kept: Vec<String> = self
                    .categories
                    .iter()
                    .filter(|cat| cat.hold().is_some_and(|h| h.name() == hold.name()))
                    .map(|cat| cat.name().to_owned())
                    .collect();
                kept.sort();
                ReportHold {
                    name: hold.name().to_owned(),
                    label: hold.label().to_owned(),
                    categories: kept,
                    evidence: hold.name() == evidence_hold_name,
                    facts: hold.facts().clone(),
                }
            })
            .collect()
    }

    fn build_scopes(
        &self,
        sorted_tables: &[(usize, &TableShape, ReportTable)],
    ) -> Vec<ReportScope> {
        let mut scope_names: Vec<String> = match &self.dynamic_context {
            Some(dynamic) => dynamic.clone(),
            None => self.context.iter().map(|s| s.name().to_owned()).collect(),
        };
        scope_names.sort();
        scope_names
            .into_iter()
            .map(|scope_name| {
                let param = super::layer::scope_parameter(&scope_name);
                let mut tables = Vec::new();
                for (_, shape, rt) in sorted_tables {
                    for scope in shape.scopes() {
                        if scope.scope_name() == scope_name
                            && let Some(col) = scope.column_name()
                        {
                            tables.push(ReportScopeColumn {
                                schema: rt.schema.clone(),
                                table: rt.table.clone(),
                                column: col.to_owned(),
                            });
                        }
                    }
                }
                ReportScope {
                    name: scope_name,
                    parameter: param,
                    tables,
                }
            })
            .collect()
    }
}

fn category_columns(
    category_name: &str,
    sorted_tables: &[(usize, &TableShape, ReportTable)],
) -> Vec<ReportColumn> {
    let mut columns = Vec::new();
    for (_, shape, rt) in sorted_tables {
        for col in &shape.columns {
            if col
                .def
                .get_category()
                .is_none_or(|held| held.name() != category_name)
            {
                continue;
            }
            let col_name = col.name.to_string();
            columns.push(ReportColumn {
                schema: rt.schema.clone(),
                table: rt.table.clone(),
                field: col.personal_field().unwrap_or_else(|| col_name.clone()),
                label: col.personal_label().unwrap_or_else(|| col_name.clone()),
                column: col_name,
            });
        }
    }
    columns
}

fn report_table(shape: &TableShape) -> ReportTable {
    ReportTable {
        schema: shape
            .table
            .schema()
            .map_or_else(|| DEFAULT_SCHEMA.to_owned(), |s| s.to_string()),
        table: shape.table.table().to_string(),
    }
}

fn format_retention(retain: &ReportRetention) -> String {
    match retain {
        ReportRetention::UntilErasure => "until erasure".to_owned(),
        ReportRetention::UntilDeleted => "until deleted".to_owned(),
        ReportRetention::For { period, from } => match from {
            Some(col) => format!("{} from `{col}`", spelled(*period)),
            None => spelled(*period),
        },
    }
}

fn write_facts(f: &mut fmt::Formatter<'_>, indent: &str, facts: &RegimeFacts) -> fmt::Result {
    let entries: Vec<(&str, &str)> = facts.iter().collect();
    if entries.is_empty() {
        return Ok(());
    }
    writeln!(f, "{indent}- Regime facts:")?;
    for (regime, json) in entries {
        writeln!(f, "{indent}  - `{regime}`: `{json}`")?;
    }
    Ok(())
}

fn write_category(f: &mut fmt::Formatter<'_>, category: &ReportCategory) -> fmt::Result {
    let kind = match category.personal {
        true => "personal",
        false => "classified",
    };
    writeln!(f, "- **{}** (`{}`, {kind})", category.label, category.name)?;
    writeln!(f, "  - Source: {}", category.source)?;
    writeln!(f, "  - Retention: {}", format_retention(&category.retain))?;
    match &category.replacement {
        Some(value) => writeln!(f, "  - Erasure: {} ({value})", category.erasure)?,
        None => writeln!(f, "  - Erasure: {}", category.erasure)?,
    }
    if let Some(hold) = &category.hold {
        writeln!(f, "  - Hold: `{hold}`")?;
    }
    if !category.activities.is_empty() {
        let acts: Vec<String> = category
            .activities
            .iter()
            .map(|a| format!("`{a}`"))
            .collect();
        writeln!(f, "  - Activities: {}", acts.join(", "))?;
    }
    if !category.gates.is_empty() {
        let gates: Vec<String> = category
            .gates
            .iter()
            .map(|g| match g.derived {
                true => format!("`{}` ({}, derived)", g.activity, g.gate.as_str()),
                false => format!("`{}` ({})", g.activity, g.gate.as_str()),
            })
            .collect();
        writeln!(f, "  - Gates: {}", gates.join(", "))?;
    }
    if !category.columns.is_empty() {
        let cols: Vec<String> = category
            .columns
            .iter()
            .map(|c| format!("`{}.{}.{}`", c.schema, c.table, c.column))
            .collect();
        writeln!(f, "  - Columns: {}", cols.join(", "))?;
    }
    write_facts(f, "  ", &category.facts)?;
    Ok(())
}

impl fmt::Display for InventoryReport {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write_overview(self, f)?;
        write_classification(self, f)?;
        write_activities(&self.activities, f)?;
        write_reference_sections(self, f)
    }
}

fn write_overview(report: &InventoryReport, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    writeln!(f, "# Inventory report")?;
    writeln!(f)?;
    let security = match report.function_security {
        FunctionSecurity::Definer => "definer",
        FunctionSecurity::Invoker => "invoker",
    };
    writeln!(f, "- Function security: {security}")?;
    writeln!(
        f,
        "- Evidence: {} (held for {} (`{}`))",
        spelled(report.evidence.retain),
        report.evidence.hold_label,
        report.evidence.hold,
    )?;
    if report.scopes.is_empty() {
        writeln!(f, "- Scopes: none")?;
    } else {
        let scopes: Vec<String> = report
            .scopes
            .iter()
            .map(|s| {
                if s.tables.is_empty() {
                    format!("{} (`{}`)", s.name, s.parameter)
                } else {
                    let cols: Vec<String> = s
                        .tables
                        .iter()
                        .map(|t| format!("`{}.{}.{}`", t.schema, t.table, t.column))
                        .collect();
                    format!("{} (`{}`: {})", s.name, s.parameter, cols.join(", "))
                }
            })
            .collect();
        writeln!(f, "- Scopes: {}", scopes.join("; "))?;
    }
    if !report.regimes.is_empty() {
        let regimes: Vec<String> = report.regimes.iter().map(|r| format!("`{r}`")).collect();
        writeln!(f, "- Regimes: {}", regimes.join(", "))?;
    }
    Ok(())
}

fn write_classification(report: &InventoryReport, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    if let Some(scheme) = &report.classification {
        writeln!(f)?;
        writeln!(f, "## Classification: {}", scheme.name)?;
        for level in &scheme.levels {
            writeln!(f)?;
            writeln!(
                f,
                "### {} (`{}`, rank {})",
                level.label, level.name, level.rank
            )?;
            writeln!(f)?;
            let at_level: Vec<&ReportCategory> = report
                .categories
                .iter()
                .filter(|c| c.level.as_deref() == Some(level.name.as_str()))
                .collect();
            if at_level.is_empty() {
                writeln!(f, "No categories at this level.")?;
            } else {
                for category in at_level {
                    write_category(f, category)?;
                }
            }
        }
        let unlevelled: Vec<&ReportCategory> = report
            .categories
            .iter()
            .filter(|c| c.level.is_none())
            .collect();
        if !unlevelled.is_empty() {
            writeln!(f)?;
            writeln!(f, "### Unclassified")?;
            writeln!(f)?;
            for category in unlevelled {
                write_category(f, category)?;
            }
        }
    } else if !report.categories.is_empty() {
        writeln!(f)?;
        writeln!(f, "## Categories")?;
        writeln!(f)?;
        for category in &report.categories {
            write_category(f, category)?;
        }
    }
    Ok(())
}

fn write_code_list(f: &mut fmt::Formatter<'_>, label: &str, items: &[String]) -> fmt::Result {
    if items.is_empty() {
        writeln!(f, "- {label}: none")
    } else {
        let listed: Vec<String> = items.iter().map(|item| format!("`{item}`")).collect();
        writeln!(f, "- {label}: {}", listed.join(", "))
    }
}

fn write_activities(activities: &[ReportActivity], f: &mut fmt::Formatter<'_>) -> fmt::Result {
    writeln!(f)?;
    writeln!(f, "## Activities")?;
    if activities.is_empty() {
        writeln!(f)?;
        return writeln!(f, "No activities declared.");
    }
    for activity in activities {
        writeln!(f)?;
        writeln!(f, "### {} (`{}`)", activity.label, activity.name)?;
        writeln!(f)?;
        writeln!(f, "- Purposes: {}", activity.purposes.join(", "))?;
        writeln!(f, "- Gate: {}", activity.gate.as_str())?;
        let when_restricted = match activity.when_restricted {
            WhenRestricted::Stop => "stop",
            WhenRestricted::Continue => "continue",
        };
        writeln!(f, "- When restricted: {when_restricted}")?;
        writeln!(
            f,
            "- Processor: {}",
            if activity.processor { "yes" } else { "no" }
        )?;
        let decisions = match activity.automated_decisions.is_empty() {
            true => "none".to_owned(),
            false => activity.automated_decisions.join(", "),
        };
        writeln!(f, "- Automated decisions: {decisions}")?;
        write_code_list(f, "Subjects", &activity.subjects)?;
        write_code_list(f, "Categories", &activity.categories)?;
        write_code_list(f, "Recipients", &activity.recipients)?;
        write_facts(f, "", &activity.facts)?;
    }
    Ok(())
}

fn write_reference_sections(report: &InventoryReport, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    if !report.subjects.is_empty() {
        writeln!(f)?;
        writeln!(f, "## Subjects")?;
        writeln!(f)?;
        for subject in &report.subjects {
            match &subject.home_table {
                Some(home) => writeln!(
                    f,
                    "- **{}** (`{}`): home table `{}.{}`",
                    subject.label, subject.name, home.schema, home.table
                )?,
                None => writeln!(
                    f,
                    "- **{}** (`{}`): no home table",
                    subject.label, subject.name
                )?,
            }
        }
    }
    if !report.recipients.is_empty() {
        writeln!(f)?;
        writeln!(f, "## Recipients")?;
        writeln!(f)?;
        for recipient in &report.recipients {
            writeln!(
                f,
                "- **{}** (`{}`): {} ({})",
                recipient.label(),
                recipient.name(),
                recipient.kind().as_str(),
                recipient.countries().join(", "),
            )?;
            write_facts(f, "  ", recipient.facts())?;
        }
    }
    if !report.holds.is_empty() {
        writeln!(f)?;
        writeln!(f, "## Holds")?;
        writeln!(f)?;
        for hold in &report.holds {
            let mut kept: Vec<String> = hold.categories.iter().map(|c| format!("`{c}`")).collect();
            if hold.evidence {
                kept.push("evidence".to_owned());
            }
            let keeps = match kept.is_empty() {
                true => "nothing".to_owned(),
                false => kept.join(", "),
            };
            writeln!(f, "- **{}** (`{}`): keeps {keeps}", hold.label, hold.name)?;
            write_facts(f, "  ", &hold.facts)?;
        }
    }
    Ok(())
}
