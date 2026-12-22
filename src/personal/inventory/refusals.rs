//! What [`build`](super::InventoryBuilder::build) refuses of an inventory's
//! tables and the declarations they reach.

use pgorm_query::{ColumnType, ForeignKeyAction, StringLen, TableName};

use super::super::check::{self, NameOf};
use super::super::regime::{DynamicRegime, Reader, named_by};
use super::super::shape::base;
use super::super::{
    ActivityDef, CategoryDef, ClassificationDef, Declaration, Erase, HoldDef, Link, PersonalError,
    RecipientDef, SubjectDef,
};
use super::Evidence;
use super::tables::{Deleting, Tables, target};
use crate::entity::table_label_of;
use crate::{ScopeId, TableShape};

/// The length of a pseudonym: `pseudonym:` and 64 hexadecimal digits.
const PSEUDONYM_LEN: u32 = 74;

type NamedReader<'a> = (&'a str, &'a dyn Fn(Declaration<'_>, &str) -> Vec<String>);

/// The declarations an inventory's tables reach, each once, by name.
#[derive(Default)]
pub(super) struct Declared {
    pub(super) subjects: Vec<SubjectDef>,
    pub(super) recipients: Vec<RecipientDef>,
    pub(super) activities: Vec<ActivityDef>,
    pub(super) holds: Vec<HoldDef>,
    pub(super) categories: Vec<CategoryDef>,
    pub(super) schemes: Vec<ClassificationDef>,
}

/// An inventory's tables being checked, and what the checks have found.
pub(super) struct Found<'a> {
    tables: Tables<'a>,
    context: &'a [ScopeId],
    dynamic_context: Option<&'a [String]>,
    context_label: &'a str,
    evidence_hold: Option<HoldDef>,
    declared: Declared,
    refusals: Vec<String>,
}

impl<'a> Found<'a> {
    pub(super) fn new(
        shapes: &'a [TableShape],
        context: &'a [ScopeId],
        dynamic_context: Option<&'a [String]>,
        context_label: &'a str,
    ) -> Self {
        Self {
            tables: Tables::new(shapes),
            context,
            dynamic_context,
            context_label,
            evidence_hold: None,
            declared: Declared::default(),
            refusals: Vec::new(),
        }
    }

    fn has_scopes(&self) -> bool {
        !self.context.is_empty()
            || self
                .dynamic_context
                .is_some_and(|scopes| !scopes.is_empty())
    }

    pub(super) fn refuse(&mut self, refusal: String) {
        if !self.refusals.contains(&refusal) {
            self.refusals.push(refusal);
        }
    }

    /// Hold the evidence's retention to what a category's is held to, and
    /// its hold among the inventory's.
    pub(super) fn evidence(&mut self, evidence: &Evidence) {
        if evidence.retain().amount() == 0 {
            self.refuse(
                "the inventory keeps its evidence for a period of 0: a period is `days(n)`, \
                 `months(n)` or `years(n)` with `n` positive"
                    .to_owned(),
            );
        }
        evidence.hold().refusals(&mut self.refusals);
        self.evidence_hold = Some(evidence.hold().clone());
    }

    pub(super) fn check(&mut self, restrictable: bool) {
        self.shapes();
        self.declare();
        self.layers();
        self.schemes();
        self.homes();
        self.scopes();
        self.vias();
        self.pseudonyms();
        self.held_beside_deleting();
        self.deletions();
        if restrictable {
            self.gated();
        }
    }

    /// Each regime named as a regime is and no two by one name.
    // [spec:pgorm:def:personal.regime]
    // [spec:pgorm:sem:personal.regimes-several]
    pub(super) fn regime_names(&mut self, regimes: &[&str]) {
        for (index, regime) in regimes.iter().enumerate() {
            if let Some(refusal) = check::name(NameOf::Regime, regime).message() {
                self.refuse(refusal);
            }
            if regimes[..index].contains(regime) {
                self.refuse(format!(
                    "the inventory applies two regimes named `{regime}`: a name names one regime"
                ));
            }
        }
    }

    /// Each recipient, activity, personal category and hold the tables
    /// reach, the evidence's hold among them, read by each regime from its
    /// facts: refused where it carries none of a regime's, where they are no
    /// JSON object, and for what the regime refuses of them, named by the
    /// regime.
    // [spec:pgorm:req:personal.regime-checks]
    // [spec:pgorm:def:personal.regime-facts]
    // [spec:pgorm:sem:personal.regimes-several]
    pub(super) fn regime_facts(&mut self, readers: &[(&'static str, Reader)]) {
        let boxed: Vec<NamedReader<'_>> = readers
            .iter()
            .map(|(name, read)| (*name, read as &_))
            .collect();
        self.check_regime_facts(&boxed);
    }

    /// Same check as [`regime_facts`](Self::regime_facts) for dynamically
    /// attached regimes.
    pub(super) fn dynamic_regime_facts(&mut self, regimes: &[DynamicRegime]) {
        let pairs: Vec<NamedReader<'_>> = regimes
            .iter()
            .map(|r| (r.name.as_str(), r.refusals.as_ref() as &_))
            .collect();
        self.check_regime_facts(&pairs);
    }

    fn check_regime_facts(&mut self, readers: &[NamedReader<'_>]) {
        let Declared {
            recipients,
            activities,
            holds,
            categories,
            ..
        } = &self.declared;
        let declarations: Vec<Declaration<'_>> = recipients
            .iter()
            .map(Declaration::Recipient)
            .chain(activities.iter().map(Declaration::Activity))
            .chain(
                categories
                    .iter()
                    .filter(|category| category.is_personal())
                    .map(Declaration::Category),
            )
            .chain(holds.iter().map(Declaration::Hold))
            .collect();
        let mut refused = Vec::new();
        for (regime, read) in readers {
            for declaration in &declarations {
                let (kind, name) = (declaration.kind(), declaration.name());
                let Some(facts) = declaration.facts().get(regime) else {
                    refused.push(format!(
                        "the {kind} `{name}` declares no facts of the regime `{regime}`"
                    ));
                    continue;
                };
                if let Err(error) =
                    serde_json::from_str::<serde_json::Map<String, serde_json::Value>>(facts)
                {
                    refused.push(format!(
                        "the {kind} `{name}`'s facts of the regime `{regime}` are no JSON object: \
                         {error}"
                    ));
                    continue;
                }
                for refusal in read(*declaration, facts) {
                    refused.push(named_by(regime, &refusal));
                }
            }
        }
        for refusal in refused {
            self.refuse(refusal);
        }
    }

    /// The declarations, each list in the order of its names, and the
    /// refusals.
    pub(super) fn finish(self) -> (Declared, Vec<String>) {
        let mut declared = self.declared;
        declared.subjects.sort_by(|a, b| a.name().cmp(b.name()));
        declared.recipients.sort_by(|a, b| a.name().cmp(b.name()));
        declared.activities.sort_by(|a, b| a.name().cmp(b.name()));
        declared.holds.sort_by(|a, b| a.name().cmp(b.name()));
        declared.categories.sort_by(|a, b| a.name().cmp(b.name()));
        declared.schemes.sort_by(|a, b| a.name().cmp(b.name()));
        (declared, self.refusals)
    }

    /// Each table added once, and refused for what its shape's checks refuse.
    fn shapes(&mut self) {
        for (index, shape) in self.tables.shapes.iter().enumerate() {
            let label = &self.tables.labels[index];
            if self.tables.labels[..index].contains(label) {
                let refusal = format!("the table `{label}` is added to the inventory twice");
                self.refuse(refusal);
            }
            if let Err(PersonalError::Declaration(found)) = shape.check_personal() {
                for refusal in found {
                    self.refuse(refusal);
                }
            }
        }
    }

    /// Gather every subject, category, activity, recipient, hold and scheme
    /// the tables reach, refusing two of one name declared differently.
    fn declare(&mut self) {
        let Self {
            tables,
            evidence_hold,
            declared,
            refusals,
            ..
        } = self;
        for shape in tables.shapes {
            for column in &shape.columns {
                if let Some(subject) = column.def.get_subject() {
                    add(
                        &mut declared.subjects,
                        subject,
                        SubjectDef::name,
                        PartialEq::eq,
                        "subjects",
                        refusals,
                    );
                }
                let Some(category) = column.def.get_category() else {
                    continue;
                };
                add(
                    &mut declared.categories,
                    category,
                    CategoryDef::name,
                    same_category,
                    "categories",
                    refusals,
                );
                for activity in category.activities() {
                    add(
                        &mut declared.activities,
                        activity,
                        ActivityDef::name,
                        same_activity,
                        "activities",
                        refusals,
                    );
                    for recipient in activity.recipients() {
                        add(
                            &mut declared.recipients,
                            recipient,
                            RecipientDef::name,
                            PartialEq::eq,
                            "recipients",
                            refusals,
                        );
                    }
                }
                if let Some(hold) = category.hold() {
                    add(
                        &mut declared.holds,
                        hold,
                        HoldDef::name,
                        PartialEq::eq,
                        "holds",
                        refusals,
                    );
                }
                if let Some(level) = category.level() {
                    add(
                        &mut declared.schemes,
                        level.scheme(),
                        ClassificationDef::name,
                        PartialEq::eq,
                        "classification schemes",
                        refusals,
                    );
                }
            }
        }
        if let Some(hold) = evidence_hold {
            add(
                &mut declared.holds,
                hold,
                HoldDef::name,
                PartialEq::eq,
                "holds",
                refusals,
            );
        }
    }

    /// Every subject's layer the one schema the layer lives in.
    fn layers(&mut self) {
        let mut layers: Vec<&str> = Vec::new();
        for subject in &self.declared.subjects {
            if !layers.contains(&subject.layer()) {
                layers.push(subject.layer());
            }
        }
        if layers.len() > 1 {
            let each: Vec<String> = self
                .declared
                .subjects
                .iter()
                .map(|subject| format!("`{}` in `{}`", subject.name(), subject.layer()))
                .collect();
            let refusal = format!(
                "the inventory's subjects live in more than one layer, {}: its layer is one \
                 schema",
                each.join(", ")
            );
            self.refuse(refusal);
        }
    }

    /// The categories levelled by one scheme.
    fn schemes(&mut self) {
        if self.declared.schemes.len() > 1 {
            let names: Vec<String> = self
                .declared
                .schemes
                .iter()
                .map(|scheme| scheme.name().to_owned())
                .collect();
            let refusal = format!(
                "the inventory's categories are levelled by more than one classification scheme, \
                 {}: one scheme levels an inventory's data",
                listed(&names)
            );
            self.refuse(refusal);
        }
    }

    /// Each subject's one home table, its primary key the subject's
    /// identifier.
    fn homes(&mut self) {
        let mut homes: Vec<(&str, Vec<String>)> = Vec::new();
        for (index, shape) in self.tables.shapes.iter().enumerate() {
            let Some(subject) = super::tables::home(shape) else {
                continue;
            };
            let label = self.tables.labels[index].clone();
            match homes.iter_mut().find(|(name, _)| *name == subject.name()) {
                Some((_, tables)) => tables.push(label),
                None => homes.push((subject.name(), vec![label])),
            }
        }
        let refused: Vec<String> = homes
            .iter()
            .filter(|(_, tables)| tables.len() > 1)
            .map(|(subject, tables)| {
                format!(
                    "the subject `{subject}` has more than one home table, {}, each keyed by its \
                     identifier: a subject's home table holds the one row its erasure locks",
                    listed(tables)
                )
            })
            .collect();
        for refusal in refused {
            self.refuse(refusal);
        }
    }

    /// Each scope of the context named uniquely and with a parameter name
    /// of its own, and each table's scopes column scopes the context holds.
    fn scopes(&mut self) {
        let mut refused = Vec::new();
        if let Some(dynamic) = self.dynamic_context {
            for (index, name) in dynamic.iter().enumerate() {
                let param = super::layer::parameter(name);
                for prior in &dynamic[..index] {
                    if prior == name {
                        refused.push(format!(
                            "the inventory's context `{}` lists `{name}` more than once: a context \
                             holds each scope once",
                            self.context_label
                        ));
                    } else if super::layer::parameter(prior) == param {
                        refused.push(format!(
                            "the inventory's context `{}` holds `{prior}` and `{name}`, which both \
                             become the layer parameter `{param}`: each scope of a context takes a \
                             parameter of its own",
                            self.context_label,
                        ));
                    }
                }
            }
        } else {
            for (index, scope) in self.context.iter().enumerate() {
                let name = scope.name();
                let param = super::layer::parameter(name);
                for prior in &self.context[..index] {
                    if prior.type_id() == scope.type_id() {
                        refused.push(format!(
                            "the inventory's context `{}` lists `{name}` more than once: a context \
                             holds each scope once",
                            self.context_label
                        ));
                    } else if prior.name() == name {
                        refused.push(format!(
                            "the inventory's context `{}` holds two scopes named `{name}`: the \
                             layer's functions and catalog name each scope by its type's name",
                            self.context_label
                        ));
                    } else if super::layer::parameter(prior.name()) == param {
                        refused.push(format!(
                            "the inventory's context `{}` holds `{}` and `{name}`, which both \
                             become the layer parameter `{param}`: each scope of a context takes a \
                             parameter of its own",
                            self.context_label,
                            prior.name()
                        ));
                    }
                }
            }
        }
        for (index, shape) in self.tables.shapes.iter().enumerate() {
            let label = &self.tables.labels[index];
            for scope in shape.scopes() {
                let name = scope.scope_name();
                if scope.column_name().is_none() {
                    refused.push(format!(
                        "`{label}` is scoped by `{name}`, a scope written by hand, whose \
                         condition is pgorm-query's and which no generated function can hold"
                    ));
                } else {
                    let held = match self.dynamic_context {
                        Some(dynamic) => dynamic.iter().any(|s| s == name),
                        None => !scope.is_dynamic() && self.context.contains(&scope.scope()),
                    };
                    if !held {
                        refused.push(format!(
                            "`{label}` is scoped by `{name}`, which the inventory's context `{}` \
                             does not hold: the layer's functions are held to its context's scopes",
                            self.context_label
                        ));
                    }
                }
            }
        }
        for refusal in refused {
            self.refuse(refusal);
        }
    }

    /// Each `via` reaching, by one belongs-to relation, a table of the
    /// inventory whose row links exactly one subject. A `via` no relation
    /// reaches is the shape's own refusal.
    fn vias(&mut self) {
        let mut refused = Vec::new();
        for (index, shape) in self.tables.shapes.iter().enumerate() {
            let label = &self.tables.labels[index];
            for column in &shape.columns {
                let Some((_, link)) = column.def.get_personal() else {
                    continue;
                };
                let vias: Vec<&TableName> = match link {
                    Link::Via(table) => vec![table],
                    Link::Any(links) => links
                        .iter()
                        .filter_map(|link| match link {
                            Link::Via(table) => Some(table),
                            _ => None,
                        })
                        .collect(),
                    _ => Vec::new(),
                };
                let field = format!("{label}.{}", column.name.to_string());
                for via in vias {
                    let reached = table_label_of(via);
                    let relations = shape
                        .relations
                        .iter()
                        .filter(|relation| target(&relation.def).as_deref() == Some(&*reached))
                        .count();
                    if relations > 1 {
                        refused.push(format!(
                            "`{field}` is linked `via` `{reached}`, which `{label}` references \
                             through more than one belongs-to relation: a `via` reads the one \
                             row its table's foreign key references"
                        ));
                    }
                    let Some(target) = self.tables.index(&reached) else {
                        refused.push(format!(
                            "`{field}` is linked `via` `{reached}`, which the inventory does not \
                             hold: the row a `via` reads is a row of the inventory's"
                        ));
                        continue;
                    };
                    let linked = match self.tables.subject_columns(target).len() {
                        1 => continue,
                        0 => "no subject",
                        _ => "more than one subject",
                    };
                    refused.push(format!(
                        "`{field}` is linked `via` `{reached}`, whose row links {linked}: the row \
                         a `via` reads links exactly one subject, by its one subject column"
                    ));
                }
            }
        }
        for refusal in refused {
            self.refuse(refusal);
        }
    }

    /// Each pseudonymised column long enough for a pseudonym.
    fn pseudonyms(&mut self) {
        let mut refused = Vec::new();
        for (index, shape) in self.tables.shapes.iter().enumerate() {
            for column in &shape.columns {
                let Some(category) = column.def.get_category() else {
                    continue;
                };
                if !matches!(category.erase(), Erase::Pseudonymise) {
                    continue;
                }
                if let ColumnType::String(StringLen::N(length)) = base(column.def.get_column_type())
                    && *length < PSEUDONYM_LEN
                {
                    refused.push(format!(
                        "`{}.{}` is pseudonymised by `{}`, and its column is declared \
                         `varchar({length})`, shorter than a pseudonym's {PSEUDONYM_LEN} \
                         characters",
                        self.tables.labels[index],
                        column.name.to_string(),
                        category.name()
                    ));
                }
            }
        }
        for refusal in refused {
            self.refuse(refusal);
        }
    }

    /// No table holding a subject's held category beside another category
    /// of the subject deleting the row, which erasing them would delete
    /// while the hold keeps it.
    fn held_beside_deleting(&mut self) {
        let mut refused = Vec::new();
        for (index, shape) in self.tables.shapes.iter().enumerate() {
            let fields: Vec<(String, &CategoryDef, Vec<&SubjectDef>)> = shape
                .columns
                .iter()
                .filter_map(|column| {
                    let (category, _) = column.def.get_personal()?;
                    let subjects = self.tables.subjects_of(index, column);
                    Some((column.name.to_string(), category, subjects))
                })
                .collect();
            for (held, kept, held_subjects) in &fields {
                if kept.hold().is_none() {
                    continue;
                }
                for (deleting, deletes, deleting_subjects) in &fields {
                    if !matches!(deletes.erase(), Erase::DeleteRow) || deletes.name() == kept.name()
                    {
                        continue;
                    }
                    for subject in held_subjects {
                        if !deleting_subjects
                            .iter()
                            .any(|other| other.name() == subject.name())
                        {
                            continue;
                        }
                        refused.push(format!(
                            "`{}` holds `{held}`, of the subject `{}`'s held category `{}`, \
                             beside `{deleting}`, whose category `{}` deletes the row: erasing \
                             `{}` would delete the row `{}`'s hold keeps",
                            self.tables.labels[index],
                            subject.name(),
                            kept.name(),
                            deletes.name(),
                            subject.name(),
                            kept.name(),
                        ));
                    }
                }
            }
        }
        for refusal in refused {
            self.refuse(refusal);
        }
    }

    /// No cycle among the belongs-to relations of the tables erasure, the
    /// sweep or a disposal deletes from, and no relation into one of them
    /// keeping a row it deletes referenced, but one whose rows erasure
    /// deletes first.
    fn deletions(&mut self) {
        let shapes = self.tables.shapes;
        let deleting = self.tables.deleting(self.has_scopes());
        let deletes: Vec<bool> = (0..shapes.len()).map(|index| deleting.any(index)).collect();
        let Deleting {
            erased,
            swept,
            disposed,
        } = deleting;
        let mut edges: Vec<Vec<usize>> = vec![Vec::new(); shapes.len()];
        let mut refused = Vec::new();
        for (index, shape) in shapes.iter().enumerate() {
            for relation in &shape.relations {
                let Some(referenced) = self.tables.referenced(&relation.def) else {
                    continue;
                };
                if !deletes[referenced] {
                    continue;
                }
                if deletes[index] && referenced != index && !edges[index].contains(&referenced) {
                    edges[index].push(referenced);
                }
                let action = match relation.def.on_delete {
                    Some(ForeignKeyAction::Restrict) => "`Restrict`",
                    Some(ForeignKeyAction::NoAction) => "`NoAction`",
                    None => "unset",
                    Some(_) => continue,
                };
                let columns = &relation.def.columns;
                let exempt = erased[referenced]
                    && !swept[referenced]
                    && !disposed[referenced]
                    && columns.arity() == 1
                    && self
                        .tables
                        .deleted_through(index, &columns.first().0.to_string());
                if exempt {
                    continue;
                }
                let by: Vec<String> = [
                    (erased[referenced], "erasure"),
                    (swept[referenced], "the sweep"),
                    (disposed[referenced], "a disposal"),
                ]
                .into_iter()
                .filter(|(deleting, _)| *deleting)
                .map(|(_, by)| by.to_owned())
                .collect();
                refused.push(format!(
                    "relation `{}` of `{}` references `{}`, which {} deletes from, and its \
                     `on_delete` is {action}: a row the deletion leaves would reference a row it \
                     deletes, so it is `Cascade`, `SetNull` or `SetDefault`",
                    relation.label,
                    self.tables.labels[index],
                    self.tables.labels[referenced],
                    or_listed(&by),
                ));
            }
        }
        for cycle in cycles(&edges) {
            let names: Vec<String> = cycle
                .iter()
                .map(|index| self.tables.labels[*index].clone())
                .collect();
            refused.push(format!(
                "the tables {} reference each other in a cycle of belongs-to relations, and \
                 erasure, the sweep or a disposal deletes from each: no order deletes each table \
                 before every table it references",
                listed(&names)
            ));
        }
        for refusal in refused {
            self.refuse(refusal);
        }
    }

    /// Every table holding a personal field gated, which a restriction
    /// reaches every statement through.
    // [spec:pgorm:req:personal.restriction]
    fn gated(&mut self) {
        let mut refused = Vec::new();
        for (index, shape) in self.tables.shapes.iter().enumerate() {
            let personal: Vec<(String, &CategoryDef)> = shape
                .columns
                .iter()
                .filter_map(|column| {
                    column
                        .def
                        .get_personal()
                        .map(|(category, _)| (column.name.to_string(), category))
                })
                .collect();
            let gated = shape.declares_gated()
                || personal.iter().any(|(_, category)| {
                    category
                        .activities()
                        .iter()
                        .any(|activity| activity.gate().is_gated())
                });
            if let (false, Some((column, category))) = (gated, personal.first()) {
                refused.push(format!(
                    "the inventory is `restrictable()`, and `{}` holds `{column}`, personal in \
                     `{}`, and is not gated: a restriction reaches every statement on a gated \
                     table, gated by its categories' activities or `#[pgorm(gated)]`",
                    self.tables.labels[index],
                    category.name()
                ));
            }
        }
        for refusal in refused {
            self.refuse(refusal);
        }
    }
}

/// Add `item` to `list`, refusing it where `list` holds another of its name
/// that is not `same`.
fn add<T: Clone>(
    list: &mut Vec<T>,
    item: &T,
    name: fn(&T) -> &str,
    same: fn(&T, &T) -> bool,
    kind: &str,
    refusals: &mut Vec<String>,
) {
    match list.iter().find(|seen| name(seen) == name(item)) {
        Some(seen) if same(seen, item) => {}
        Some(_) => {
            let refusal = format!(
                "the inventory holds two {kind} named `{}`, declared differently: a name names \
                 one declaration",
                name(item)
            );
            if !refusals.contains(&refusal) {
                refusals.push(refusal);
            }
        }
        None => list.push(item.clone()),
    }
}

/// Two categories alike in their own keys, their activities and hold
/// compared by name, which their own comparisons compare whole.
fn same_category(a: &CategoryDef, b: &CategoryDef) -> bool {
    let level = |category: &CategoryDef| {
        category
            .level()
            .map(|level| (level.scheme().name().to_owned(), level.name().to_owned()))
    };
    let activities = |category: &CategoryDef| -> Vec<String> {
        category
            .activities()
            .iter()
            .map(|activity| activity.name().to_owned())
            .collect()
    };
    a.label() == b.label()
        && a.is_personal() == b.is_personal()
        && a.retain() == b.retain()
        && a.erase() == b.erase()
        && level(a) == level(b)
        && a.source() == b.source()
        && a.anon() == b.anon()
        && a.facts() == b.facts()
        && activities(a) == activities(b)
        && a.hold().map(HoldDef::name) == b.hold().map(HoldDef::name)
}

/// Two activities alike in their own keys, their recipients compared by
/// name.
fn same_activity(a: &ActivityDef, b: &ActivityDef) -> bool {
    let recipients = |activity: &ActivityDef| -> Vec<String> {
        activity
            .recipients()
            .iter()
            .map(|recipient| recipient.name().to_owned())
            .collect()
    };
    a.label() == b.label()
        && a.purposes() == b.purposes()
        && a.gate() == b.gate()
        && a.automated_decisions() == b.automated_decisions()
        && a.when_restricted() == b.when_restricted()
        && a.is_processor() == b.is_processor()
        && a.facts() == b.facts()
        && recipients(a) == recipients(b)
}

/// The groups of the graph `edges` whose tables reach each other, each of
/// two or more tables in the order of the tables, in the order of their
/// first table: Tarjan's strongly connected components.
fn cycles(edges: &[Vec<usize>]) -> Vec<Vec<usize>> {
    struct Walk<'e> {
        edges: &'e [Vec<usize>],
        next: usize,
        order: Vec<Option<usize>>,
        low: Vec<usize>,
        stack: Vec<usize>,
        on_stack: Vec<bool>,
        found: Vec<Vec<usize>>,
    }
    impl Walk<'_> {
        fn visit(&mut self, node: usize) {
            self.order[node] = Some(self.next);
            self.low[node] = self.next;
            self.next += 1;
            self.stack.push(node);
            self.on_stack[node] = true;
            for &next in &self.edges[node] {
                match self.order[next] {
                    None => {
                        self.visit(next);
                        self.low[node] = self.low[node].min(self.low[next]);
                    }
                    Some(order) if self.on_stack[next] => {
                        self.low[node] = self.low[node].min(order);
                    }
                    Some(_) => {}
                }
            }
            if Some(self.low[node]) == self.order[node] {
                let mut group = Vec::new();
                while let Some(member) = self.stack.pop() {
                    self.on_stack[member] = false;
                    group.push(member);
                    if member == node {
                        break;
                    }
                }
                if group.len() > 1 {
                    group.sort_unstable();
                    self.found.push(group);
                }
            }
        }
    }
    let mut walk = Walk {
        edges,
        next: 0,
        order: vec![None; edges.len()],
        low: vec![0; edges.len()],
        stack: Vec::new(),
        on_stack: vec![false; edges.len()],
        found: Vec::new(),
    };
    for node in 0..edges.len() {
        if walk.order[node].is_none() {
            walk.visit(node);
        }
    }
    walk.found.sort_unstable();
    walk.found
}

/// `` `a` ``, `` `a` and `b` ``, `` `a`, `b` and `c` ``.
pub(super) fn listed(names: &[String]) -> String {
    joined(
        names.iter().map(|name| format!("`{name}`")).collect(),
        "and",
    )
}

/// `a`, `a or b`, `a, b or c`.
fn or_listed(words: &[String]) -> String {
    joined(words.to_vec(), "or")
}

fn joined(mut items: Vec<String>, last: &str) -> String {
    match items.pop() {
        None => String::new(),
        Some(only) if items.is_empty() => only,
        Some(final_item) => format!("{} {last} {final_item}", items.join(", ")),
    }
}
