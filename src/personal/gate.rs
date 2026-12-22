//! Runtime gates, derived consent, and restriction checks for statements
//! running under a processing activity.

use pgorm_query::{
    BinOper, Condition, Expr, Expression, IntoNamedTable, Name, Order, SelectStatement, SimpleExpr,
    TableName, Value,
};

pub(crate) use super::purpose::{DisallowedColumn, PurposeCheck, PurposeEntry, PurposeTable};
use super::{
    ActivityDef, CategoryDef, EntityPersonal, Gate, Link, Source, SubjectDef, WhenRestricted,
};
use crate::entity::{DynScopeContext, ScopeError, TableScope, table_label_of};
use crate::pipeline::{Binder, Expr as PipelineExpr, Piece, assembled_expr};
use crate::{Column, Entity, Held, Iterable, Relation, StaticName};

/// The alias every generated gate subquery uses for `<layer>.choices_<subject>`.
/// The purpose checker recognizes it so a subject column that is itself
/// personal is allowed inside the gate predicate pgorm emitted.
pub(super) const GATE_ALIAS: &str = "_pgorm_gate";

/// The alias every generated `via` gate subquery uses for the referenced table.
pub(super) const VIA_ALIAS: &str = "_pgorm_via";

/// The parameters the layer's functions take beside a subject's key and
/// their scopes, and the columns of a subject's records, which a scope's
/// parameter is renamed past.
const TAKEN_SCOPE_PARAMS: &[&str] = &[
    "id",
    "every",
    "key",
    "seq",
    "at",
    "activity",
    "kind",
    "statement",
    "by",
    "recipient",
    "categories",
    "source",
    "authority",
    "batch",
];

/// The column and parameter name a scope named `name` takes in the layer's
/// records (`choices_<subject>`, `disclosed_<subject>`) and functions: its
/// name in `snake_case`, prefixed `scope_` where that name is already taken.
// [spec:pgorm:sem:personal.scoped-functions]
// [spec:pgorm:req:personal.gated]
#[doc(hidden)]
pub fn scope_parameter(name: &str) -> String {
    let snake = pgorm_case_style::CaseStyle::SnakeCase.convert(name);
    match TAKEN_SCOPE_PARAMS.contains(&snake.as_str()) {
        true => format!("scope_{snake}"),
        false => snake,
    }
}

/// What a statement's gate needs to know of the target entity of a `via(E)`
/// link: its table, its one subject column, that subject, and any scopes it
/// is held to.
// [spec:pgorm:req:personal.gated]
#[doc(hidden)]
#[derive(Clone, Debug)]
pub struct ViaTarget {
    /// The target entity's table.
    pub table: TableName,
    /// The target table's one subject column.
    pub subject_column: String,
    /// The subject that column identifies.
    pub subject: SubjectDef,
    /// Any scopes the target table declares.
    pub scopes: Vec<TableScope>,
}

/// Read the [`ViaTarget`] metadata of `T`, `None` where `T` does not hold
/// exactly one subject column.
#[doc(hidden)]
pub fn via_target_of<T: Entity>() -> Option<ViaTarget> {
    let mut subjects = T::Column::iter().filter_map(|col| {
        let def = col.def();
        let subject = def.get_subject()?.clone();
        Some((col.as_str().to_owned(), subject))
    });
    let (subject_column, subject) = subjects.next()?;
    if subjects.next().is_some() {
        return None;
    }
    let scopes = T::scopes().map(|s| (s.declared)()).unwrap_or_default();
    Some(ViaTarget {
        table: T::default().table_ref(),
        subject_column,
        subject,
        scopes,
    })
}

/// Read the [`ViaTarget`] metadata of a [`TableShape`](crate::TableShape),
/// `None` where the table does not hold exactly one subject column.
fn via_target_of_shape(shape: &crate::TableShape) -> Option<ViaTarget> {
    let mut subjects = shape.columns.iter().filter_map(|col| {
        let subject = col.def.get_subject()?.clone();
        Some((col.name.to_string(), subject))
    });
    let (subject_column, subject) = subjects.next()?;
    if subjects.next().is_some() {
        return None;
    }
    Some(ViaTarget {
        table: shape.table.clone(),
        subject_column,
        subject,
        scopes: shape.scopes.clone(),
    })
}

/// One personal column of an entity, as gate and purpose enforcement read it.
#[derive(Clone, Debug)]
struct PersonalColumn {
    column: String,
    field: String,
    category: CategoryDef,
    link: Link,
    own_subject: Option<SubjectDef>,
}

/// One belongs-to relation of an entity, for resolving `via(E)` links.
#[derive(Clone, Debug)]
struct RelationPairs {
    target_label: String,
    pairs: Vec<(String, String)>,
}

/// An entity's personal-data gating and purpose metadata, collected on demand
/// from its `Entity` and `EntityPersonal` implementations.
#[derive(Clone, Debug)]
pub(crate) struct EntityGate {
    schema: Option<String>,
    table: String,
    gated: bool,
    personal_columns: Vec<PersonalColumn>,
    subject_columns: Vec<(String, SubjectDef)>,
    relations: Vec<RelationPairs>,
    via_targets: Vec<ViaTarget>,
}

impl EntityGate {
    /// Collect `E`'s gating and purpose metadata, `None` when `E` is neither
    /// `#[pgorm(gated)]` nor holds any personal column.
    // [spec:pgorm:req:personal.gated]
    // [spec:pgorm:req:personal.purpose]
    pub(crate) fn of<E: Entity>() -> Option<Self> {
        let mut personal_columns = Vec::new();
        let mut subject_columns = Vec::new();
        let mut gated = <E as EntityPersonal>::GATED;

        for col in E::Column::iter() {
            let def = col.def();
            let col_name = col.as_str().to_owned();
            let own_subject = def.get_subject().cloned();
            if let Some(subject) = &own_subject {
                subject_columns.push((col_name.clone(), subject.clone()));
            }
            if let Some((category, link)) = def.get_personal() {
                if category
                    .activities()
                    .iter()
                    .any(|activity| activity.gate().is_gated())
                {
                    gated = true;
                }
                let field = def
                    .get_personal_field()
                    .map_or_else(|| col_name.clone(), str::to_owned);
                personal_columns.push(PersonalColumn {
                    column: col_name,
                    field,
                    category: category.clone(),
                    link: link.clone(),
                    own_subject,
                });
            }
        }

        if !gated && personal_columns.is_empty() {
            return None;
        }

        let relations = E::Relation::iter()
            .filter_map(|rel| {
                let def = rel.def();
                let target = def.to_tbl.table_name().map(table_label_of)?;
                let pairs = def
                    .columns
                    .iter()
                    .map(|(from, to)| (from.to_string(), to.to_string()))
                    .collect();
                Some(RelationPairs {
                    target_label: target,
                    pairs,
                })
            })
            .collect();

        let entity = E::default();
        Some(Self {
            schema: entity.schema_name().map(str::to_owned),
            table: entity.table_name().to_owned(),
            gated,
            personal_columns,
            subject_columns,
            relations,
            via_targets: <E as EntityPersonal>::via_targets(),
        })
    }

    /// Collect gating and purpose metadata from a runtime [`TableShape`](crate::TableShape)
    /// and any `via` target table shapes it references.
    // [spec:pgorm:req:personal.gated]
    // [spec:pgorm:req:personal.purpose]
    pub(crate) fn of_shape(
        shape: &crate::TableShape,
        via_shapes: &[&crate::TableShape],
    ) -> Option<Self> {
        let mut personal_columns = Vec::new();
        let mut subject_columns = Vec::new();
        let mut gated = shape.declares_gated();

        for col in &shape.columns {
            let col_name = col.name.to_string();
            let own_subject = col.def.get_subject().cloned();
            if let Some(subject) = &own_subject {
                subject_columns.push((col_name.clone(), subject.clone()));
            }
            if let Some((category, link)) = col.def.get_personal() {
                if category
                    .activities()
                    .iter()
                    .any(|activity| activity.gate().is_gated())
                {
                    gated = true;
                }
                let field = col
                    .def
                    .get_personal_field()
                    .map_or_else(|| col_name.clone(), str::to_owned);
                personal_columns.push(PersonalColumn {
                    column: col_name,
                    field,
                    category: category.clone(),
                    link: link.clone(),
                    own_subject,
                });
            }
        }

        if !gated && personal_columns.is_empty() {
            return None;
        }

        let relations = shape
            .relations
            .iter()
            .filter_map(|rel| {
                let target = rel.def.to_tbl.table_name().map(table_label_of)?;
                let pairs = rel
                    .def
                    .columns
                    .iter()
                    .map(|(from, to)| (from.to_string(), to.to_string()))
                    .collect();
                Some(RelationPairs {
                    target_label: target,
                    pairs,
                })
            })
            .collect();

        let via_targets = via_shapes
            .iter()
            .filter_map(|target| via_target_of_shape(target))
            .collect();

        Some(Self {
            schema: shape.table.schema().map(|s| s.to_string()),
            table: shape.table.table().to_string(),
            gated,
            personal_columns,
            subject_columns,
            relations,
            via_targets,
        })
    }

    /// Whether this table is gated (by `#[pgorm(gated)]` or by any personal
    /// category whose activities include one gated `opt_out` or `opt_in`).
    pub(crate) fn is_gated(&self) -> bool {
        self.gated
    }

    /// The bare table name.
    pub(crate) fn table(&self) -> &str {
        &self.table
    }

    /// Refuse if the table is gated and `activity` serves none of its personal
    /// categories.
    pub(super) fn check_serves(&self, activity: &ActivityDef) -> Result<(), ScopeError> {
        if !self.gated {
            return Ok(());
        }
        let serves = self.personal_columns.iter().any(|col| {
            col.category
                .activities()
                .iter()
                .any(|act| act.name() == activity.name())
        });
        match serves {
            true => Ok(()),
            false => Err(ScopeError::Purpose {
                table: self.table.clone(),
                field: None,
                category: None,
                activity: activity.name().to_owned(),
            }),
        }
    }

    /// Build a [`PurposeEntry`] for this table under `activity` (read under
    /// `alias`, if aliased), returning `None` when no personal column of this
    /// table is disallowed under `activity`.
    // [spec:pgorm:req:personal.purpose]
    pub(crate) fn purpose_entry(
        &self,
        activity: &ActivityDef,
        alias: Option<String>,
    ) -> Option<PurposeEntry> {
        let disallowed: Vec<DisallowedColumn> = self
            .personal_columns
            .iter()
            .filter(|col| {
                !col.category
                    .activities()
                    .iter()
                    .any(|act| act.name() == activity.name())
            })
            .map(|col| DisallowedColumn {
                column: col.column.clone(),
                field: col.field.clone(),
                category: col.category.name().to_owned(),
            })
            .collect();
        if disallowed.is_empty() {
            return None;
        }
        Some(PurposeEntry {
            activity: activity.name().to_owned(),
            table: PurposeTable {
                schema: self.schema.clone(),
                table: self.table.clone(),
                alias,
                disallowed,
            },
        })
    }

    /// Resolve the required gate checks per link for a statement on this
    /// table under `activity`.
    fn plan(
        &self,
        activity: &ActivityDef,
    ) -> Result<Vec<(ResolvedLink, Vec<GateCheck>)>, ScopeError> {
        let served: Vec<&PersonalColumn> = self
            .personal_columns
            .iter()
            .filter(|col| {
                col.category
                    .activities()
                    .iter()
                    .any(|act| act.name() == activity.name())
            })
            .collect();

        if self.gated && served.is_empty() {
            return Err(ScopeError::Purpose {
                table: self.table.clone(),
                field: None,
                category: None,
                activity: activity.name().to_owned(),
            });
        }

        if served.is_empty() {
            return Ok(Vec::new());
        }

        let mut planned: Vec<(ResolvedLink, Vec<GateCheck>)> = Vec::new();
        for col in served {
            let mut checks = Vec::new();
            match activity.gate() {
                Gate::OptIn => checks.push(GateCheck::OptIn(activity.name().to_owned())),
                Gate::OptOut => checks.push(GateCheck::OptOut(activity.name().to_owned())),
                Gate::None => {}
            }
            // [spec:pgorm:sem:personal.derived-consent]
            if *col.category.source() == Source::Derived {
                for other in col.category.activities() {
                    if other.gate() == Gate::OptIn {
                        let check = GateCheck::OptIn(other.name().to_owned());
                        if !checks.contains(&check) {
                            checks.push(check);
                        }
                    }
                }
            }
            // [spec:pgorm:req:personal.restriction]
            if activity.when_restricted() == WhenRestricted::Stop {
                checks.push(GateCheck::NotRestricted);
            }
            if checks.is_empty() {
                continue;
            }

            let links = self.resolve_column_links(col);
            for link in links {
                match planned.iter_mut().find(|(existing, _)| *existing == link) {
                    Some((_, existing_checks)) => {
                        for check in &checks {
                            if !existing_checks.contains(check) {
                                existing_checks.push(check.clone());
                            }
                        }
                    }
                    None => planned.push((link, checks.clone())),
                }
            }
        }
        Ok(planned)
    }

    fn resolve_column_links(&self, col: &PersonalColumn) -> Vec<ResolvedLink> {
        if let Some(subject) = &col.own_subject {
            return vec![ResolvedLink::Direct {
                column: col.column.clone(),
                subject: subject.clone(),
            }];
        }
        self.resolve_link(&col.link)
    }

    fn resolve_link(&self, link: &Link) -> Vec<ResolvedLink> {
        match link {
            Link::Row => {
                if let [(col, subject)] = self.subject_columns.as_slice() {
                    vec![ResolvedLink::Direct {
                        column: col.clone(),
                        subject: subject.clone(),
                    }]
                } else {
                    Vec::new()
                }
            }
            Link::Column(name) => self
                .subject_columns
                .iter()
                .find(|(col, _)| col == name)
                .map(|(col, subject)| {
                    vec![ResolvedLink::Direct {
                        column: col.clone(),
                        subject: subject.clone(),
                    }]
                })
                .unwrap_or_default(),
            Link::Via(target_table) => self.resolve_via(target_table).into_iter().collect(),
            Link::Any(links) => links
                .iter()
                .flat_map(|inner| self.resolve_link(inner))
                .collect(),
            Link::All(names) => names
                .iter()
                .flat_map(|name| self.resolve_link(&Link::Column(name.clone())))
                .collect(),
        }
    }

    fn resolve_via(&self, target_table: &TableName) -> Option<ResolvedLink> {
        let label = table_label_of(target_table);
        let rel = self.relations.iter().find(|r| r.target_label == label)?;
        let target = self
            .via_targets
            .iter()
            .find(|t| table_label_of(&t.table) == label)?;
        if let [(from, to)] = rel.pairs.as_slice()
            && *to == target.subject_column
        {
            return Some(ResolvedLink::Direct {
                column: from.clone(),
                subject: target.subject.clone(),
            });
        }
        Some(ResolvedLink::Via {
            target: target.clone(),
            pairs: rel.pairs.clone(),
        })
    }
}

/// One resolved subject link on a row.
#[derive(Clone, Debug)]
enum ResolvedLink {
    /// Subject identifier held directly in a column of the row.
    Direct { column: String, subject: SubjectDef },
    /// Subject identifier reached through a belongs-to relation into another
    /// table whose row holds one subject column.
    Via {
        target: ViaTarget,
        pairs: Vec<(String, String)>,
    },
}

impl PartialEq for ResolvedLink {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (
                Self::Direct {
                    column: c1,
                    subject: s1,
                },
                Self::Direct {
                    column: c2,
                    subject: s2,
                },
            ) => c1 == c2 && s1.name() == s2.name() && s1.layer() == s2.layer(),
            (
                Self::Via {
                    target: t1,
                    pairs: p1,
                },
                Self::Via {
                    target: t2,
                    pairs: p2,
                },
            ) => {
                table_label_of(&t1.table) == table_label_of(&t2.table)
                    && t1.subject_column == t2.subject_column
                    && t1.subject.name() == t2.subject.name()
                    && p1 == p2
            }
            _ => false,
        }
    }
}

/// One check a subject's choices must satisfy for the row to be processed.
#[derive(Clone, Debug, PartialEq, Eq)]
enum GateCheck {
    /// Latest choice for `activity` after latest `erased` must be `'opt_in'`.
    OptIn(String),
    /// Latest choice for `activity` after latest `erased` must not be `'opt_out'`.
    OptOut(String),
    /// Latest restriction entry after latest `erased` must not be `'restrict'`.
    NotRestricted,
}

/// Build the gate `Condition` for entity `E` read/updated/deleted under `table`
/// and `cx`, if any.
// [spec:pgorm:req:personal.gated]
// [spec:pgorm:sem:personal.derived-consent]
// [spec:pgorm:req:personal.restriction]
pub(crate) fn gate_condition<E: Entity>(
    cx: &dyn DynScopeContext,
    table: Name,
) -> Result<Option<Condition>, ScopeError> {
    let Some(gate) = EntityGate::of::<E>() else {
        return Ok(None);
    };
    gate_condition_of(&gate, cx, table)
}

/// Build the gate `Condition` for `gate` read/updated/deleted under `table`
/// and `cx`, if any.
// [spec:pgorm:req:personal.gated]
// [spec:pgorm:sem:personal.derived-consent]
// [spec:pgorm:req:personal.restriction]
pub(crate) fn gate_condition_of(
    gate: &EntityGate,
    cx: &dyn DynScopeContext,
    table: Name,
) -> Result<Option<Condition>, ScopeError> {
    let Some(activity) = cx.dyn_activity() else {
        return match gate.gated {
            true => Err(ScopeError::NoActivity {
                table: gate.table.clone(),
            }),
            false => Ok(None),
        };
    };
    let planned = gate.plan(&activity)?;
    if planned.is_empty() {
        return Ok(None);
    }
    let scopes = cx.dyn_scope_values();
    let mut all = Condition::all();
    for (link, checks) in &planned {
        let cond = match link {
            ResolvedLink::Direct { column, subject } => {
                let col_expr = Expr::col((Name::clone(&table), Name::runtime(column)));
                let mut allowed = Condition::all();
                for check in checks {
                    allowed = allowed.add(check_expr(subject, col_expr.clone(), &scopes, check));
                }
                Condition::any().add(col_expr.is_null()).add(allowed)
            }
            ResolvedLink::Via { target, pairs } => {
                via_condition(target, pairs, &table, cx, &scopes, checks)?
            }
        };
        all = all.add(cond);
    }
    Ok(Some(all))
}

/// One scalar-subquery gate check on `subject_expr` against
/// `<layer>.choices_<subject>` under `scopes`.
fn check_expr(
    subject: &SubjectDef,
    subject_expr: Expr,
    scopes: &[(String, Option<Value>)],
    check: &GateCheck,
) -> SimpleExpr {
    let gate_alias = Name::runtime(GATE_ALIAS);
    let choices_table = (
        Name::runtime(subject.layer()),
        Name::runtime(format!("choices_{}", subject.name())),
    )
        .into_named_table()
        .alias(Name::clone(&gate_alias));

    let mut sub = SelectStatement::new();
    sub.column((Name::clone(&gate_alias), Name::runtime("kind")))
        .from(choices_table)
        .and_where(Expr::col((Name::clone(&gate_alias), Name::runtime("id"))).eq(subject_expr));

    for (param, value) in scopes {
        let col = Expr::col((Name::clone(&gate_alias), Name::runtime(param)));
        match value {
            Some(v) => {
                sub.and_where(col.eq(Expr::val(v.clone())));
            }
            None => {
                sub.and_where(col.is_null());
            }
        }
    }

    match check {
        GateCheck::OptIn(activity) | GateCheck::OptOut(activity) => {
            sub.cond_where(
                Condition::any()
                    .add(
                        Expr::col((Name::clone(&gate_alias), Name::runtime("activity")))
                            .eq(Expr::val(activity.clone())),
                    )
                    .add(
                        Expr::col((Name::clone(&gate_alias), Name::runtime("kind")))
                            .eq(Expr::val("erased")),
                    ),
            );
        }
        GateCheck::NotRestricted => {
            sub.and_where(
                Expr::col((Name::clone(&gate_alias), Name::runtime("kind"))).is_in([
                    "restrict",
                    "unrestrict",
                    "erased",
                ]),
            );
        }
    }

    sub.order_by(
        (Name::clone(&gate_alias), Name::runtime("seq")),
        Order::Desc,
    )
    .limit(1);

    let scalar = SimpleExpr::SubQuery(None, Box::new(sub.into_sub_query_statement()));
    match check {
        GateCheck::OptIn(_) => scalar.binary(BinOper::IsNotDistinctFrom, Expr::val("opt_in")),
        GateCheck::OptOut(_) => scalar.binary(BinOper::IsDistinctFrom, Expr::val("opt_out")),
        GateCheck::NotRestricted => scalar.binary(BinOper::IsDistinctFrom, Expr::val("restrict")),
    }
}

/// `NOT EXISTS` subquery for a `via(Target)` link: excludes the row when the
/// referenced parent row's subject fails any gate check.
fn via_condition(
    target: &ViaTarget,
    pairs: &[(String, String)],
    table: &Name,
    cx: &dyn DynScopeContext,
    scopes: &[(String, Option<Value>)],
    checks: &[GateCheck],
) -> Result<Condition, ScopeError> {
    let via_alias = Name::runtime(VIA_ALIAS);
    let target_table = target
        .table
        .clone()
        .into_named_table()
        .alias(Name::clone(&via_alias));

    let mut sub = SelectStatement::new();
    sub.expr(Expr::raw("1")).from(target_table);

    for (from_col, to_col) in pairs {
        sub.and_where(
            Expr::col((Name::clone(&via_alias), Name::runtime(to_col)))
                .eq(Expr::col((Name::clone(table), Name::runtime(from_col)))),
        );
    }

    for scope in &target.scopes {
        let Some(col) = scope.column_name() else {
            continue;
        };
        if let Some(val) = held_via_scope_value(scope, cx, &target.table)? {
            sub.and_where(
                Expr::col((Name::clone(&via_alias), Name::runtime(col))).eq(Expr::val(val)),
            );
        }
    }

    let subj_col = Expr::col((
        Name::clone(&via_alias),
        Name::runtime(&target.subject_column),
    ));
    sub.and_where(subj_col.clone().is_not_null());

    // Fail the row if ANY check is false (every check uses IS [NOT] DISTINCT
    // FROM, so it is strictly boolean TRUE/FALSE, never NULL).
    let mut any_failed = Condition::any();
    for check in checks {
        any_failed =
            any_failed.add(check_expr(&target.subject, subj_col.clone(), scopes, check).not());
    }
    sub.cond_where(any_failed);

    Ok(Condition::all().add(Expr::exists(sub).not()))
}

/// Build the gate filter stage for a pipeline over `E` read under `qualifier`
/// and `cx`, binding values through `binder`.
// [spec:pgorm:req:personal.gated]
// [spec:pgorm:sem:personal.derived-consent]
// [spec:pgorm:req:personal.restriction]
pub(crate) fn gate_piped<'brand, E: Entity>(
    cx: &dyn DynScopeContext,
    qualifier: &str,
    binder: &mut Binder<'brand>,
) -> Result<Option<PipelineExpr<'brand>>, ScopeError> {
    let Some(gate) = EntityGate::of::<E>() else {
        return Ok(None);
    };
    gate_piped_of(&gate, cx, qualifier, binder)
}

fn quote_ident(name: &str) -> String {
    let escaped = name.replace('"', "\"\"");
    let mut out = String::with_capacity(escaped.len() + 2);
    out.push('"');
    out.push_str(&escaped);
    out.push('"');
    out
}

fn quote_table_name(table: &TableName) -> String {
    match table.schema() {
        Some(schema) => format!(
            "{}.{}",
            quote_ident(&schema.to_string()),
            quote_ident(&table.table().to_string())
        ),
        None => quote_ident(&table.table().to_string()),
    }
}

fn push_piped_check<'brand>(
    pieces: &mut Vec<Piece>,
    subject: &SubjectDef,
    subject_piece: Piece,
    scopes: &[(String, Option<Value>)],
    check: &GateCheck,
    binder: &mut Binder<'brand>,
) {
    let choices = format!(
        "{}.{}",
        quote_ident(subject.layer()),
        quote_ident(&format!("choices_{}", subject.name()))
    );
    let alias = quote_ident(GATE_ALIAS);
    pieces.push(Piece::Text(format!(
        "(SELECT {alias}.\"kind\" FROM {choices} AS {alias} WHERE {alias}.\"id\" = "
    )));
    pieces.push(subject_piece);
    for (param, value) in scopes {
        let col = quote_ident(param);
        match value {
            Some(val) => {
                pieces.push(Piece::Text(format!(" AND {alias}.{col} = ")));
                pieces.push(Piece::Node(binder.bind(val.clone()).node));
            }
            None => {
                pieces.push(Piece::Text(format!(" AND {alias}.{col} IS NULL")));
            }
        }
    }
    match check {
        GateCheck::OptIn(activity) | GateCheck::OptOut(activity) => {
            pieces.push(Piece::Text(format!(" AND ({alias}.\"activity\" = ")));
            pieces.push(Piece::Node(binder.bind(activity.clone()).node));
            pieces.push(Piece::Text(format!(" OR {alias}.\"kind\" = 'erased')")));
        }
        GateCheck::NotRestricted => {
            pieces.push(Piece::Text(format!(
                " AND {alias}.\"kind\" IN ('restrict', 'unrestrict', 'erased')"
            )));
        }
    }
    pieces.push(Piece::Text(format!(
        " ORDER BY {alias}.\"seq\" DESC LIMIT 1)"
    )));
    match check {
        GateCheck::OptIn(_) => {
            pieces.push(Piece::Text(" IS NOT DISTINCT FROM 'opt_in'".to_owned()))
        }
        GateCheck::OptOut(_) => pieces.push(Piece::Text(" IS DISTINCT FROM 'opt_out'".to_owned())),
        GateCheck::NotRestricted => {
            pieces.push(Piece::Text(" IS DISTINCT FROM 'restrict'".to_owned()))
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn push_piped_via<'brand>(
    pieces: &mut Vec<Piece>,
    target: &ViaTarget,
    pairs: &[(String, String)],
    qualifier: &str,
    cx: &dyn DynScopeContext,
    scopes: &[(String, Option<Value>)],
    checks: &[GateCheck],
    binder: &mut Binder<'brand>,
) -> Result<(), ScopeError> {
    let via_alias = quote_ident(VIA_ALIAS);
    let target_sql = quote_table_name(&target.table);
    pieces.push(Piece::Text(format!(
        "(NOT EXISTS (SELECT 1 FROM {target_sql} AS {via_alias} WHERE "
    )));
    for (idx, (from_col, to_col)) in pairs.iter().enumerate() {
        if idx > 0 {
            pieces.push(Piece::Text(" AND ".to_owned()));
        }
        pieces.push(Piece::Text(format!(
            "{via_alias}.{} = {}.{}",
            quote_ident(to_col),
            quote_ident(qualifier),
            quote_ident(from_col),
        )));
    }
    for scope in &target.scopes {
        let Some(col) = scope.column_name() else {
            continue;
        };
        if let Some(val) = held_via_scope_value(scope, cx, &target.table)? {
            pieces.push(Piece::Text(format!(
                " AND {via_alias}.{} = ",
                quote_ident(col)
            )));
            pieces.push(Piece::Node(binder.bind(val).node));
        }
    }
    let subj_ref = format!("{via_alias}.{}", quote_ident(&target.subject_column));
    pieces.push(Piece::Text(format!(" AND {subj_ref} IS NOT NULL AND (")));
    for (idx, check) in checks.iter().enumerate() {
        if idx > 0 {
            pieces.push(Piece::Text(" OR ".to_owned()));
        }
        pieces.push(Piece::Text("NOT (".to_owned()));
        push_piped_check(
            pieces,
            &target.subject,
            Piece::Text(subj_ref.clone()),
            scopes,
            check,
            binder,
        );
        pieces.push(Piece::Text(")".to_owned()));
    }
    pieces.push(Piece::Text(")))".to_owned()));
    Ok(())
}

/// Resolve a `via` target's scope value from `cx`, supporting both typed Rust
/// scopes and runtime-named binding scopes.
fn held_via_scope_value(
    scope: &TableScope,
    cx: &dyn DynScopeContext,
    target_table: &TableName,
) -> Result<Option<Value>, ScopeError> {
    if !scope.is_dynamic()
        && let Some(held) = cx.dyn_held(scope.scope().type_id())
    {
        return Ok(match held {
            Held::One(val) => scope.value().and_then(|f| f(val)),
            Held::Every => None,
        });
    }
    if let Some(held) = cx.dyn_held_named(scope.scope_name()) {
        return Ok(match held {
            Held::One(val) => Some(val.clone()),
            Held::Every => None,
        });
    }
    if scope.is_dynamic() {
        Err(ScopeError::Refused(format!(
            "`{}` is scoped by `{}`, which the context does not hold",
            table_label_of(target_table),
            scope.scope_name()
        )))
    } else {
        Err(ScopeError::NotHeld {
            table: table_label_of(target_table),
            scope: scope.scope().name(),
        })
    }
}

/// Build the gate filter stage for `gate` read under `qualifier` and `cx`.
pub(super) fn gate_piped_of<'brand>(
    gate: &EntityGate,
    cx: &dyn DynScopeContext,
    qualifier: &str,
    binder: &mut Binder<'brand>,
) -> Result<Option<PipelineExpr<'brand>>, ScopeError> {
    let Some(activity) = cx.dyn_activity() else {
        return match gate.gated {
            true => Err(ScopeError::NoActivity {
                table: gate.table.clone(),
            }),
            false => Ok(None),
        };
    };
    let planned = gate.plan(&activity)?;
    if planned.is_empty() {
        return Ok(None);
    }
    let scopes = cx.dyn_scope_values();
    let mut pieces: Vec<Piece> = Vec::new();
    for (idx, (link, checks)) in planned.iter().enumerate() {
        if idx > 0 {
            pieces.push(Piece::Text(" AND ".to_owned()));
        }
        match link {
            ResolvedLink::Direct { column, subject } => {
                let qualified_col = format!("{}.{}", quote_ident(qualifier), quote_ident(column));
                pieces.push(Piece::Text(format!("({qualified_col} IS NULL OR (")));
                for (c_idx, check) in checks.iter().enumerate() {
                    if c_idx > 0 {
                        pieces.push(Piece::Text(" AND ".to_owned()));
                    }
                    push_piped_check(
                        &mut pieces,
                        subject,
                        Piece::Text(qualified_col.clone()),
                        &scopes,
                        check,
                        binder,
                    );
                }
                pieces.push(Piece::Text("))".to_owned()));
            }
            ResolvedLink::Via { target, pairs } => {
                push_piped_via(
                    &mut pieces,
                    target,
                    pairs,
                    qualifier,
                    cx,
                    &scopes,
                    checks,
                    binder,
                )?;
            }
        }
    }
    Ok(Some(assembled_expr(pieces)))
}
