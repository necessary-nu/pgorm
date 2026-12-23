//! Disjoint models and registered `#[derive(Disjoint)]` enums, over pgorm's
//! [`DisjointShape`].
//!
//! Either is one [`DisjointCore`]: a shape, from models a program declares
//! or from the registered enum, and a codec reading each row back. Every
//! statement is the shape's, so a model's statements are the ones the Rust
//! declaration of the same tables sends; the codec only reads the rows back,
//! a model's as values the binding views by field and a registration's as
//! its entities' own models.

use std::{any::TypeId, fmt, sync::Arc};

use pgorm::pgorm_query::{
    BinOper, ColumnType, Condition, Expr, Expression, Name, SelectStatement, SqlName, Value,
};
use pgorm::{
    ActiveValue, Disjoint, DisjointShape, DisjointTable, DisjointValues, Iterable, KindModel,
    KindVisitor, QueryResult,
};
use serde_json::Value as Json;

use super::{
    Active, EntityBackend, EntityInfo, Model, Registry, disjoint_write, object, registration_name,
};
use crate::{
    Dialect, Failure, Tag, TypeName,
    scope::{Context, DeclaredScopes, ScopeList, Scoping},
};

/// A registered entity, as a disjoint registration's base or kind.
pub type Entity = Arc<dyn EntityBackend>;

/// How a disjoint read's rows become records: as values a model views by
/// field, or as the registered entities' own models.
#[derive(Debug)]
pub enum RowCodec {
    /// A model the program declares, whose rows the binding reads as values.
    Models,
    /// A registered enum, whose rows decode as its entities' models.
    Entities {
        /// The entity of the base table every kind shares.
        base: Entity,
        /// Each kind's entity, `None` for a kind without a table.
        kinds: Vec<Option<Entity>>,
    },
}

/// Scope declarations carried by a declared disjoint model: the base model's
/// scopes and each kind model's scopes (in kind declaration order).
#[derive(Clone, Debug)]
pub struct DisjointModelScopes {
    /// The base model's declared scopes.
    pub base: DeclaredScopes,
    /// Each kind model's declared scopes, `None` for a unit kind.
    pub kinds: Vec<Option<DeclaredScopes>>,
}

/// One disjoint model or registration: its shape, its codec, and its
/// description.
pub struct DisjointCore {
    /// The disjoint model's or registration's name.
    name: String,
    /// The binding dialect for error spelling.
    dialect: Dialect,
    /// pgorm's description of the base table and each kind's table, which
    /// its DDL and statements are written from.
    pub shape: DisjointShape,
    /// How a joined row of the base and its kind's table is decoded.
    pub codec: RowCodec,
    /// Scope columns for a declared disjoint model (`RowCodec::Models`).
    model_scopes: Option<DisjointModelScopes>,
    /// What `describe()` reports, spelled by the binding's rule.
    pub description: Json,
    /// The registered enum's type, which no second registration may name.
    rust: Option<TypeId>,
}

impl fmt::Debug for DisjointCore {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DisjointCore")
            .field("description", &self.description)
            .finish_non_exhaustive()
    }
}

/// Where a kinded model's base holds each row's kind: the column, the field
/// it is the column of, and the kind type.
#[derive(Clone, Debug)]
pub struct Kinded {
    /// The base table's column holding the kind.
    pub column: String,
    /// The model's field that column is read into.
    pub field: String,
    /// The enum type the kinds are labels of.
    pub kind_type: TypeName,
}

/// What a write of a kind gives the kind's own row.
#[derive(Debug)]
pub enum KindRow<'a> {
    /// A kind without a table, given no row's values.
    Absent,
    /// A kind with a table, given none: the row of its defaults.
    Empty(DisjointValues),
    /// A kind with a table, given its row's values, which the binding reads
    /// into the table, through the kind's entity for a registration.
    Given {
        /// The kind's table.
        table: &'a DisjointTable,
        /// The kind's entity, for a registration.
        entity: Option<&'a Entity>,
    },
}

/// A registration's decoded row: its base model, its kind, and its kind's
/// model, `None` for a kind without a table.
#[derive(Debug)]
pub struct EntityRow {
    /// The base table's row.
    pub base: Model,
    /// The kind's name, as the kind type's label spells it.
    pub kind: String,
    /// The kind's own row, `None` for a kind without a table.
    pub row: Option<Model>,
}

/// A judged row of a model: the index of its kind and the decoded source
/// its kind's row is under.
#[derive(Clone, Copy, Debug)]
pub struct Judged {
    /// The kind's index, in the order the model declares its kinds.
    pub kind: usize,
    /// The decoded source of the kind's row, `None` for a kind without one.
    pub source: Option<usize>,
}

impl DisjointCore {
    /// The disjoint model `name` over the described `base` and each kind in
    /// order, its value beside its model's name and table, or `None` for a
    /// kind without one. A kinded model is kinded by `kinded`; an unkinded
    /// model's base holds no kind. What the shape refuses is refused.
    // [spec:pgorm:req:bindings.disjoint+2]
    // [spec:pgorm:req:bindings.disjoint-unkinded]
    pub fn model(
        dialect: Dialect,
        name: &str,
        base: (String, DisjointTable),
        kinded: Option<Kinded>,
        kinds: Vec<(String, Option<(String, DisjointTable)>)>,
    ) -> Result<Self, Failure> {
        let (base_name, base) = base;
        let mut described = Vec::with_capacity(kinds.len());
        let mut tables = Vec::with_capacity(kinds.len());
        for (value, table) in kinds {
            let (model, table) = match table {
                Some((model, table)) => (Json::from(model), Some(table)),
                None => (Json::Null, None),
            };
            described.push(object(
                dialect,
                [("value", value.clone().into()), ("model", model)],
            ));
            tables.push((value, table));
        }
        let (shape, kind_field, kind_type) = match kinded {
            Some(kinded) => (
                DisjointShape::new(base, &kinded.column, kinded.kind_type.rust_type(), tables),
                Json::from(kinded.field),
                object(
                    dialect,
                    [
                        ("schema", kinded.kind_type.schema.into()),
                        ("name", kinded.kind_type.name.into()),
                    ],
                ),
            ),
            None => (
                DisjointShape::unkinded(base, tables),
                Json::Null,
                object(dialect, [("schema", Json::Null), ("name", Json::Null)]),
            ),
        };
        Ok(Self {
            name: name.to_owned(),
            dialect,
            shape: shape.map_err(|error| Failure::Construction(error.to_string()))?,
            codec: RowCodec::Models,
            model_scopes: None,
            description: object(
                dialect,
                [
                    ("name", name.into()),
                    ("base", base_name.into()),
                    ("kind_field", kind_field),
                    ("kind_type", kind_type),
                    ("kinds", described.into()),
                ],
            ),
            rust: None,
        })
    }

    /// Attach the declared models' scope columns to a declared disjoint model.
    #[must_use]
    pub fn with_model_scopes(
        mut self,
        base: DeclaredScopes,
        kinds: Vec<Option<DeclaredScopes>>,
    ) -> Self {
        self.model_scopes = Some(DisjointModelScopes { base, kinds });
        self
    }

    /// The deduplicated scope names declared by the base or any kind of this
    /// disjoint model or registration, in declaration order.
    pub fn scopes(&self) -> Vec<String> {
        match &self.codec {
            RowCodec::Entities { base, kinds } => {
                let mut entities: Vec<&EntityInfo> = vec![base.info().as_ref()];
                for kind in kinds.iter().flatten() {
                    entities.push(kind.info().as_ref());
                }
                crate::scope::combined_scope_names(&entities)
                    .into_iter()
                    .map(str::to_owned)
                    .collect()
            }
            RowCodec::Models => {
                let Some(scopes) = &self.model_scopes else {
                    return Vec::new();
                };
                let mut list: Vec<&DeclaredScopes> = vec![&scopes.base];
                for kind in scopes.kinds.iter().flatten() {
                    list.push(kind);
                }
                crate::scope::combined_declared_names(&list)
                    .into_iter()
                    .map(str::to_owned)
                    .collect()
            }
        }
    }

    /// The registry's scope list for a registered disjoint enum, `None` for a
    /// declared disjoint model.
    pub fn scope_list(&self) -> Option<ScopeList> {
        match &self.codec {
            RowCodec::Entities { base, .. } => Some(base.info().scopes.clone()),
            RowCodec::Models => None,
        }
    }

    /// Check `cx` against every scope declared by this disjoint model or
    /// registration, returning the Rust [`Scoping`] for a registered enum.
    pub fn check_context(
        &self,
        cx: Option<&Context<Value>>,
    ) -> Result<Option<Arc<Scoping>>, Failure> {
        match &self.codec {
            RowCodec::Entities { base, kinds } => {
                let mut entities: Vec<&EntityInfo> = vec![base.info().as_ref()];
                for kind in kinds.iter().flatten() {
                    entities.push(kind.info().as_ref());
                }
                crate::scope::scoping_for_entities(&self.name, &entities, cx, self.dialect)
                    .map(Some)
            }
            RowCodec::Models => {
                if let Some(scopes) = &self.model_scopes {
                    let mut list: Vec<&DeclaredScopes> = vec![&scopes.base];
                    for kind in scopes.kinds.iter().flatten() {
                        list.push(kind);
                    }
                    crate::scope::check_many(&self.name, &list, cx, self.dialect)?;
                }
                Ok(None)
            }
        }
    }

    fn declared_condition(
        table: &DisjointTable,
        scopes: &DeclaredScopes,
        cx: Option<&Context<Value>>,
        dialect: Dialect,
    ) -> Result<Option<Condition>, Failure> {
        let mut cond = Condition::all();
        let mut any = false;
        for (column, holding) in scopes.held(cx, dialect)? {
            if let crate::scope::Holding::One(value) = holding {
                let col = Expr::col((
                    Name::clone(table.qualifier()),
                    Name::runtime(&column.column),
                ));
                cond = cond.add(col.eq(value.clone()));
                any = true;
            }
        }
        Ok(any.then_some(cond))
    }

    fn kind_guard(&self, kind_index: usize, kind_cond: Condition) -> Result<Condition, Failure> {
        let entry = &self.shape.kinds()[kind_index];
        if self.shape.kind_column().is_some() {
            let kind_eq = self
                .shape
                .kind_is(entry.value())
                .map_err(|error| Failure::Construction(error.to_string()))?;
            let not_kind = match kind_eq {
                pgorm::pgorm_query::SimpleExpr::Binary(left, BinOper::Equal, right) => {
                    pgorm::pgorm_query::SimpleExpr::Binary(left, BinOper::NotEqual, right)
                }
                other => other.not(),
            };
            Ok(Condition::any().add(not_kind).add(kind_cond))
        } else if let Some(table) = entry.table()
            && let Some(first_key) = table.key().next()
        {
            let absent = Expr::col((
                Name::clone(table.qualifier()),
                Name::clone(first_key.name()),
            ))
            .is_null();
            Ok(Condition::any().add(absent).add(kind_cond))
        } else {
            Ok(kind_cond)
        }
    }

    /// The read statement held to every scope of this disjoint model or
    /// registration under `cx` (`None` for plain `find()`).
    pub fn find_under(&self, cx: Option<&Context<Value>>) -> Result<SelectStatement, Failure> {
        let scoping = self.check_context(cx)?;
        let mut select = self.shape.find();
        match &self.codec {
            RowCodec::Entities { base, kinds } => {
                let scoping = scoping.as_deref().ok_or_else(|| {
                    Failure::Internal("find_under requires a scoping context".to_owned())
                })?;
                if let Some(cond) = base.scope_condition(scoping) {
                    select.cond_where(cond);
                }
                for (index, kind_entity) in kinds.iter().enumerate() {
                    if let Some(entity) = kind_entity
                        && let Some(kcond) = entity.scope_condition(scoping)
                    {
                        select.cond_where(self.kind_guard(index, kcond)?);
                    }
                }
            }
            RowCodec::Models => {
                if let Some(scopes) = &self.model_scopes {
                    if let Some(cond) =
                        Self::declared_condition(self.shape.base(), &scopes.base, cx, self.dialect)?
                    {
                        select.cond_where(cond);
                    }
                    for (index, (entry, kind_scopes)) in
                        self.shape.kinds().iter().zip(&scopes.kinds).enumerate()
                    {
                        if let (Some(table), Some(kscopes)) = (entry.table(), kind_scopes)
                            && let Some(kcond) =
                                Self::declared_condition(table, kscopes, cx, self.dialect)?
                        {
                            select.cond_where(self.kind_guard(index, kcond)?);
                        }
                    }
                }
            }
        }
        Ok(select)
    }

    /// Fill a declared model's scope columns into `pairs` (SQL column name to
    /// `Value`), refusing conflicts and unset columns under `Every`.
    fn fill_declared(
        scopes: &DeclaredScopes,
        cx: Option<&Context<Value>>,
        pairs: &mut Vec<(String, Value)>,
        dialect: Dialect,
    ) -> Result<(), Failure> {
        let fills = match scopes.fill(
            cx,
            |field| {
                let sql = scopes
                    .columns()
                    .iter()
                    .find(|c| c.field == field)
                    .map(|c| c.column.as_str())?;
                pairs
                    .iter()
                    .find(|(col, _)| col == sql)
                    .map(|(_, val)| val.clone())
            },
            |_, val| Ok::<Value, std::convert::Infallible>(val.clone()),
            dialect,
        ) {
            Ok(res) => res?,
            Err(never) => match never {},
        };
        for (field, val) in fills {
            if let Some(col) = scopes.columns().iter().find(|c| c.field == field) {
                pairs.push((col.column.clone(), val));
            }
        }
        Ok(())
    }

    /// Insert a value of a declared disjoint model under `cx`, filling scope
    /// columns on both the base and the kind row.
    pub fn insert_models(
        &self,
        cx: Option<&Context<Value>>,
        mut base_pairs: Vec<(String, Value)>,
        kind: &str,
        mut kind_pairs: Option<Vec<(String, Value)>>,
    ) -> Result<SelectStatement, Failure> {
        self.check_context(cx)?;
        let index = self.kind_index(kind)?;
        if let Some(scopes) = &self.model_scopes {
            Self::fill_declared(&scopes.base, cx, &mut base_pairs, self.dialect)?;
            if let Some(Some(kscopes)) = scopes.kinds.get(index) {
                let target = kind_pairs.get_or_insert_with(Vec::new);
                Self::fill_declared(kscopes, cx, target, self.dialect)?;
            }
        }
        let base_vals = self
            .shape
            .base()
            .values(
                base_pairs
                    .into_iter()
                    .map(|(col, val)| (col, ActiveValue::Set(val))),
            )
            .map_err(|error| Failure::Construction(error.to_string()))?;
        let kind_vals = match self.kind_row(kind, kind_pairs.is_some())? {
            KindRow::Absent => None,
            KindRow::Empty(values) => Some(values),
            KindRow::Given { table, .. } => match kind_pairs {
                Some(pairs) => Some(
                    table
                        .values(
                            pairs
                                .into_iter()
                                .map(|(col, val)| (col, ActiveValue::Set(val))),
                        )
                        .map_err(|error| Failure::Construction(error.to_string()))?,
                ),
                None => None,
            },
        };
        self.shape
            .insert(&base_vals, kind, kind_vals.as_ref())
            .map_err(|error| Failure::Construction(error.to_string()))
    }

    /// Update a value of a declared disjoint model under `cx`, refusing
    /// immutable/scope columns and scoping the base CTE's `WHERE`.
    pub fn update_models(
        &self,
        cx: Option<&Context<Value>>,
        base_pairs: Vec<(String, Value)>,
        kind: &str,
        kind_pairs: Option<Vec<(String, Value)>>,
    ) -> Result<SelectStatement, Failure> {
        self.check_context(cx)?;
        let index = self.kind_index(kind)?;
        let mut base_scope = None;
        let mut kind_scope = None;
        if let Some(scopes) = &self.model_scopes {
            let base_key_names = self.key_names();
            for (col, _) in &base_pairs {
                if !base_key_names.contains(col)
                    && scopes.base.columns().iter().any(|c| c.column == *col)
                {
                    return Err(crate::scope::immutable(scopes.base.table(), col));
                }
            }
            base_scope =
                Self::declared_condition(self.shape.base(), &scopes.base, cx, self.dialect)?;
            if let Some(Some(kscopes)) = scopes.kinds.get(index) {
                if let Some(kpairs) = &kind_pairs {
                    for (col, _) in kpairs {
                        if kscopes.columns().iter().any(|c| c.column == *col) {
                            return Err(crate::scope::immutable(kscopes.table(), col));
                        }
                    }
                }
                if let Some(table) = self.shape.kinds()[index].table() {
                    kind_scope = Self::declared_condition(table, kscopes, cx, self.dialect)?;
                }
            }
        }
        let base_active: Vec<(String, ActiveValue<Value>)> = base_pairs
            .into_iter()
            .map(|(col, val)| (col, ActiveValue::Set(val)))
            .collect();
        let base_vals = self
            .shape
            .base()
            .values(base_active.clone())
            .map_err(|error| Failure::Construction(error.to_string()))?;
        let kind_active: Option<Vec<(String, ActiveValue<Value>)>> = kind_pairs.map(|pairs| {
            pairs
                .into_iter()
                .map(|(col, val)| (col, ActiveValue::Set(val)))
                .collect()
        });
        let kind_vals = match self.kind_row(kind, kind_active.is_some())? {
            KindRow::Absent => None,
            KindRow::Empty(values) => Some(values),
            KindRow::Given { table, .. } => match &kind_active {
                Some(pairs) => Some(
                    table
                        .values(pairs.clone())
                        .map_err(|error| Failure::Construction(error.to_string()))?,
                ),
                None => None,
            },
        };
        disjoint_write::update_under(
            &self.shape,
            &base_vals,
            &base_active,
            kind,
            kind_vals.as_ref(),
            kind_active.as_deref(),
            disjoint_write::WriteScopes {
                base: base_scope,
                kind: kind_scope,
            },
        )
    }

    /// Change the kind of a row of a declared disjoint model under `cx`,
    /// scoping the base CTE's `WHERE` and filling the new kind's scope columns.
    pub fn change_kind_models(
        &self,
        cx: Option<&Context<Value>>,
        key: Vec<Value>,
        kind: &str,
        mut kind_pairs: Option<Vec<(String, Value)>>,
    ) -> Result<SelectStatement, Failure> {
        self.check_context(cx)?;
        let index = self.kind_index(kind)?;
        let mut base_scope = None;
        if let Some(scopes) = &self.model_scopes {
            base_scope =
                Self::declared_condition(self.shape.base(), &scopes.base, cx, self.dialect)?;
            if let Some(Some(kscopes)) = scopes.kinds.get(index) {
                let target = kind_pairs.get_or_insert_with(Vec::new);
                Self::fill_declared(kscopes, cx, target, self.dialect)?;
            }
        }
        let kind_active: Option<Vec<(String, ActiveValue<Value>)>> = kind_pairs.map(|pairs| {
            pairs
                .into_iter()
                .map(|(col, val)| (col, ActiveValue::Set(val)))
                .collect()
        });
        let kind_vals = match self.kind_row(kind, kind_active.is_some())? {
            KindRow::Absent => None,
            KindRow::Empty(values) => Some(values),
            KindRow::Given { table, .. } => match &kind_active {
                Some(pairs) => Some(
                    table
                        .values(pairs.clone())
                        .map_err(|error| Failure::Construction(error.to_string()))?,
                ),
                None => None,
            },
        };
        disjoint_write::change_kind_under(
            &self.shape,
            key,
            kind,
            kind_vals.as_ref(),
            kind_active.as_deref(),
            base_scope,
        )
    }

    fn active_pairs(
        entity: &Entity,
        active: &Active,
    ) -> Result<Vec<(String, ActiveValue<Value>)>, Failure> {
        entity
            .info()
            .columns
            .iter()
            .map(|col| Ok((col.name.clone(), active.get(&col.name)?)))
            .collect()
    }

    /// Insert a value of a registered disjoint enum under `cx`, running
    /// `EntityScopes::fill_scopes` on both the base and kind entities.
    pub fn insert_entities(
        &self,
        cx: Option<&Context<Value>>,
        base: &Active,
        kind: &str,
        row: Option<&Active>,
    ) -> Result<SelectStatement, Failure> {
        let scoping = self.check_context(cx)?;
        let scoping = scoping.as_deref().ok_or_else(|| {
            Failure::Internal("insert_entities requires a registered disjoint enum".to_owned())
        })?;
        let index = self.kind_index(kind)?;
        let (Some(base_entity), kind_entity) = self.entities(index) else {
            return Err(Failure::Internal(
                "insert_entities requires a registered disjoint enum".to_owned(),
            ));
        };
        let filled_base = base_entity.fill_scopes(scoping, base)?;
        let base_vals = active_values(self.shape.base(), base_entity, &filled_base)?;
        let kind_vals = match (self.shape.kinds()[index].table(), kind_entity, row) {
            (None, _, Some(_)) => {
                return Err(Failure::Construction(format!(
                    "the kind `{kind}` has no table, so a write of it gives no row's values"
                )));
            }
            (None, _, None) => None,
            (Some(table), Some(entity), Some(active)) => {
                let filled = entity.fill_scopes(scoping, active)?;
                Some(active_values(table, entity, &filled)?)
            }
            (Some(table), Some(entity), None) => {
                let filled = entity.fill_scopes(scoping, &entity.active())?;
                Some(active_values(table, entity, &filled)?)
            }
            (Some(_), None, _) => None,
        };
        self.shape
            .insert(&base_vals, kind, kind_vals.as_ref())
            .map_err(|error| Failure::Construction(error.to_string()))
    }

    /// Update a value of a registered disjoint enum under `cx`, scoping the
    /// base CTE's `WHERE` (and kind CTE's `WHERE` if scoped) and refusing
    /// immutable/scope columns.
    pub fn update_entities(
        &self,
        cx: Option<&Context<Value>>,
        base: &Active,
        kind: &str,
        row: Option<&Active>,
    ) -> Result<SelectStatement, Failure> {
        let scoping = self.check_context(cx)?;
        let scoping = scoping.as_deref().ok_or_else(|| {
            Failure::Internal("update_entities requires a registered disjoint enum".to_owned())
        })?;
        let index = self.kind_index(kind)?;
        let (Some(base_entity), kind_entity) = self.entities(index) else {
            return Err(Failure::Internal(
                "update_entities requires a registered disjoint enum".to_owned(),
            ));
        };
        base_entity.info().check_update_active(base)?;
        let base_pairs = Self::active_pairs(base_entity, base)?;
        let base_vals = self
            .shape
            .base()
            .values(base_pairs.clone())
            .map_err(|error| Failure::Construction(error.to_string()))?;
        let (kind_vals, kind_pairs, kind_scope) =
            match (self.shape.kinds()[index].table(), kind_entity, row) {
                (None, _, Some(_)) => {
                    return Err(Failure::Construction(format!(
                        "the kind `{kind}` has no table, so a write of it gives no row's values"
                    )));
                }
                (None, _, None) => (None, None, None),
                (Some(table), Some(entity), Some(active)) => {
                    entity.info().check_update_active(active)?;
                    let pairs = Self::active_pairs(entity, active)?;
                    let vals = table
                        .values(pairs.clone())
                        .map_err(|error| Failure::Construction(error.to_string()))?;
                    (Some(vals), Some(pairs), entity.scope_condition(scoping))
                }
                (Some(table), Some(_), None) => {
                    let vals = table
                        .values(Vec::<(String, ActiveValue<Value>)>::new())
                        .map_err(|error| Failure::Construction(error.to_string()))?;
                    (Some(vals), None, None)
                }
                (Some(_), None, _) => (None, None, None),
            };
        disjoint_write::update_under(
            &self.shape,
            &base_vals,
            &base_pairs,
            kind,
            kind_vals.as_ref(),
            kind_pairs.as_deref(),
            disjoint_write::WriteScopes {
                base: base_entity.scope_condition(scoping),
                kind: kind_scope,
            },
        )
    }

    /// Change the kind of a row of a registered disjoint enum under `cx`,
    /// scoping the base CTE's `WHERE` and filling the new kind's scopes.
    pub fn change_kind_entities(
        &self,
        cx: Option<&Context<Value>>,
        key: Vec<Value>,
        kind: &str,
        row: Option<&Active>,
    ) -> Result<SelectStatement, Failure> {
        let scoping = self.check_context(cx)?;
        let scoping = scoping.as_deref().ok_or_else(|| {
            Failure::Internal("change_kind_entities requires a registered disjoint enum".to_owned())
        })?;
        let index = self.kind_index(kind)?;
        let (Some(base_entity), kind_entity) = self.entities(index) else {
            return Err(Failure::Internal(
                "change_kind_entities requires a registered disjoint enum".to_owned(),
            ));
        };
        let (kind_vals, kind_pairs) = match (self.shape.kinds()[index].table(), kind_entity, row) {
            (None, _, Some(_)) => {
                return Err(Failure::Construction(format!(
                    "the kind `{kind}` has no table, so a write of it gives no row's values"
                )));
            }
            (None, _, None) => (None, None),
            (Some(table), Some(entity), Some(active)) => {
                let filled = entity.fill_scopes(scoping, active)?;
                let pairs = Self::active_pairs(entity, &filled)?;
                let vals = table
                    .values(pairs.clone())
                    .map_err(|error| Failure::Construction(error.to_string()))?;
                (Some(vals), Some(pairs))
            }
            (Some(table), Some(entity), None) => {
                let filled = entity.fill_scopes(scoping, &entity.active())?;
                let pairs = Self::active_pairs(entity, &filled)?;
                let vals = table
                    .values(pairs.clone())
                    .map_err(|error| Failure::Construction(error.to_string()))?;
                (Some(vals), Some(pairs))
            }
            (Some(_), None, _) => (None, None),
        };
        disjoint_write::change_kind_under(
            &self.shape,
            key,
            kind,
            kind_vals.as_ref(),
            kind_pairs.as_deref(),
            base_entity.scope_condition(scoping),
        )
    }

    /// The kind `kind`'s index.
    pub fn kind_index(&self, kind: &str) -> Result<usize, Failure> {
        self.shape
            .kind(kind)
            .map(|(index, _)| index)
            .map_err(|error| Failure::Construction(error.to_string()))
    }

    /// The kinds' values, in order.
    pub fn kinds(&self) -> Vec<String> {
        self.shape
            .kinds()
            .iter()
            .map(|kind| kind.value().to_owned())
            .collect()
    }

    /// The SQL names of the base's key columns, in key order.
    pub fn key_names(&self) -> Vec<String> {
        self.shape
            .base()
            .key()
            .map(|column| column.name().to_string())
            .collect()
    }

    /// The entity of the base, and of the kind at `index`, of a
    /// registration.
    pub fn entities(&self, index: usize) -> (Option<&Entity>, Option<&Entity>) {
        match &self.codec {
            RowCodec::Models => (None, None),
            RowCodec::Entities { base, kinds } => (Some(base), kinds[index].as_ref()),
        }
    }

    /// What a write of the kind `kind` gives its own row, `given` saying
    /// whether the write gives that row's values: a kind without a table
    /// given them is refused.
    // [spec:pgorm:req:bindings.disjoint+2]
    pub fn kind_row(&self, kind: &str, given: bool) -> Result<KindRow<'_>, Failure> {
        let (position, entry) = self
            .shape
            .kind(kind)
            .map_err(|error| Failure::Construction(error.to_string()))?;
        match (entry.table(), given) {
            (Some(table), true) => Ok(KindRow::Given {
                table,
                entity: self.entities(position).1,
            }),
            (Some(table), false) => table
                .values(Vec::<(String, _)>::new())
                .map(KindRow::Empty)
                .map_err(|error| Failure::Construction(error.to_string())),
            (None, true) => Err(Failure::Construction(format!(
                "the kind `{kind}` has no table, so a write of it gives no row's values"
            ))),
            (None, false) => Ok(KindRow::Absent),
        }
    }

    /// Where each enum column of every source is in a read's result, by its
    /// result name, and its kind: the read projects one as its text, as
    /// pgorm's `Column::select_as` reads an entity's, and a model's
    /// field is the enum its column names.
    pub fn enum_columns(&self) -> Vec<(String, Tag)> {
        let shape = &self.shape;
        let tables = std::iter::once((0, shape.base()))
            .chain(shape.sources().map(|(source, _, table)| (source, table)));
        let mut found = Vec::new();
        for (source, table) in tables {
            let names = shape.result_names(source).unwrap_or_default();
            for (column, result_name) in table.columns().iter().zip(names) {
                let (column_type, array) = match column.def().get_column_type() {
                    ColumnType::Array(element) => (element.as_ref(), true),
                    column_type => (column_type, false),
                };
                let (ColumnType::Enum { .. }, Some(tag)) =
                    (column_type, Tag::of_column(column_type))
                else {
                    continue;
                };
                found.push((
                    result_name,
                    match array {
                        true => Tag::Array(Box::new(tag)),
                        false => tag,
                    },
                ));
            }
        }
        found
    }

    /// Judge a model's row by its kind, `value` giving the text of the
    /// result column of a name, which an error naming the row's key reads.
    // [spec:pgorm:req:bindings.disjoint+2]
    pub fn judge(
        &self,
        row: &QueryResult,
        value: impl Fn(&str) -> Option<String>,
    ) -> Result<Judged, Failure> {
        let key = || {
            let prefix = pgorm::source_prefix(0);
            self.shape
                .base()
                .key()
                .map(|column| {
                    value(&pgorm::result_column_name(
                        &prefix,
                        &column.name().to_string(),
                    ))
                    .unwrap_or_default()
                })
                .collect()
        };
        let judged = self
            .shape
            .judge(row, key)
            .map_err(|error| Failure::Decode(error.to_string()))?;
        Ok(Judged {
            kind: judged.kind,
            source: judged.source,
        })
    }

    /// A registration's row, judged by its kind and decoded by its entities.
    // [spec:pgorm:req:bindings.disjoint+2]
    pub fn entity_row(&self, row: &QueryResult) -> Result<EntityRow, Failure> {
        let RowCodec::Entities { base, kinds } = &self.codec else {
            return Err(Failure::Internal(
                "a disjoint model's rows have no entities".to_owned(),
            ));
        };
        let shape = &self.shape;
        let model = base
            .decode(row, &pgorm::source_prefix(0))
            .map_err(|error| Failure::Decode(error.to_string()))?;
        let key = || {
            shape
                .base()
                .key()
                .map(|column| {
                    model
                        .get(&column.name().to_string())
                        .map(|value| value.to_string())
                        .unwrap_or_default()
                })
                .collect()
        };
        let judged = shape
            .judge(row, key)
            .map_err(|error| Failure::Decode(error.to_string()))?;
        let kind_row = match (judged.source, &kinds[judged.kind]) {
            (Some(source), Some(entity)) => Some(
                entity
                    .decode(row, &pgorm::source_prefix(source))
                    .map_err(|error| Failure::Decode(error.to_string()))?,
            ),
            _ => None,
        };
        Ok(EntityRow {
            base: model,
            kind: shape.kinds()[judged.kind].value().to_owned(),
            row: kind_row,
        })
    }
}

/// The refusal, a binding's `TypeError`, of an ActiveModel `active` of
/// another registration than `entity`.
pub fn foreign_active(entity: &EntityInfo, active: &EntityInfo) -> Option<String> {
    (active.name != entity.name).then(|| {
        format!(
            "the ActiveModel is {}'s, not {}'s",
            active.name, entity.name
        )
    })
}

/// What `active`, an ActiveModel of `entity`, gives `table`'s columns.
// [spec:pgorm:req:bindings.disjoint+2]
pub fn active_values(
    table: &DisjointTable,
    entity: &Entity,
    active: &Active,
) -> Result<DisjointValues, Failure> {
    let values = entity
        .info()
        .columns
        .iter()
        .map(|column| Ok((column.name.clone(), active.get(&column.name)?)))
        .collect::<Result<Vec<(String, ActiveValue<_>)>, Failure>>()?;
    table
        .values(values)
        .map_err(|error| Failure::Construction(error.to_string()))
}

/// Finds each kind's registered entity.
struct Kinds<'r>(&'r Registry);

impl<D: Disjoint> KindVisitor<D> for Kinds<'_> {
    type Output = Result<Option<Entity>, Failure>;

    fn table<M: KindModel<D>>(self, _: D::Kind) -> Self::Output {
        self.0
            .backend::<M::Entity>("the disjoint entity over it")
            .map(Some)
    }

    fn unit(self, _: D) -> Self::Output {
        Ok(None)
    }
}

impl Registry {
    /// Register the `#[derive(Disjoint)]` enum `D` under `name`, its base and
    /// each kind's entity registered before it. A name or an enum registered
    /// twice, an entity not registered, and a declaration `check_disjoint`
    /// refuses are each refused, and nothing is added. An unkinded enum
    /// registers the same way and is read-only: its shape refuses every
    /// write and its schema.
    // [spec:pgorm:req:bindings.disjoint+2]
    // [spec:pgorm:req:bindings.disjoint-unkinded]
    // [spec:pgorm:req:bindings.entities+6]
    // [spec:pgorm:sem:disjoint.unkinded+1]
    pub fn disjoint<D: Disjoint + 'static>(&mut self, name: &str) -> Result<(), Failure> {
        registration_name(name)?;
        let rust = TypeId::of::<D>();
        if self.disjoints.contains_key(name)
            || self.disjoints.values().any(|core| core.rust == Some(rust))
        {
            return Err(Failure::Construction(format!(
                "{name:?} or its Rust disjoint enum is already registered"
            )));
        }
        let shape = DisjointShape::of::<D>();
        shape
            .check()
            .map_err(|error| Failure::Construction(error.to_string()))?;
        let base = self.backend::<D::Base>("the disjoint entity over it")?;
        let kinds = D::Kind::iter()
            .map(|kind| D::visit_kind(kind, Kinds(self)))
            .collect::<Result<Vec<_>, _>>()?;
        let dialect = self.dialect();
        let kind_type = shape.kind_type_name();
        let description = object(
            dialect,
            [
                ("name", name.into()),
                ("base", base.info().name.clone().into()),
                (
                    "kind_field",
                    shape
                        .kind_column()
                        .map(|column| column.name().to_string())
                        .into(),
                ),
                (
                    "kind_type",
                    object(
                        dialect,
                        [
                            (
                                "schema",
                                kind_type
                                    .as_ref()
                                    .and_then(|name| name.schema.as_ref())
                                    .map(|schema| SqlName::to_string(&**schema))
                                    .into(),
                            ),
                            (
                                "name",
                                kind_type.map(|name| SqlName::to_string(&*name.name)).into(),
                            ),
                        ],
                    ),
                ),
                (
                    "kinds",
                    shape
                        .kinds()
                        .iter()
                        .zip(&kinds)
                        .map(|(kind, entity)| {
                            object(
                                dialect,
                                [
                                    ("value", kind.value().into()),
                                    (
                                        "model",
                                        entity
                                            .as_ref()
                                            .map(|entity| entity.info().name.clone())
                                            .into(),
                                    ),
                                ],
                            )
                        })
                        .collect::<Vec<_>>()
                        .into(),
                ),
            ],
        );
        self.disjoints.insert(
            name.to_owned(),
            Arc::new(DisjointCore {
                name: name.to_owned(),
                dialect,
                shape,
                codec: RowCodec::Entities { base, kinds },
                model_scopes: None,
                description,
                rust: Some(rust),
            }),
        );
        Ok(())
    }
}
