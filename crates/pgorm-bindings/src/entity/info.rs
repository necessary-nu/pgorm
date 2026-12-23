//! What a binding knows of a registered entity: its table, its columns, each
//! one's SQL name, nullability, key membership and the kind its values bind
//! and read as, and its relations as `describe()` reports them.

use std::sync::{Arc, PoisonError, RwLock};

use pgorm::personal::ShapeGate;
use pgorm::pgorm_query::{
    ArrayType, ConditionType, Deferrability, Enforcement, FromItem, Mask, Value,
};
use pgorm::{
    Column, Entity, FromQueryResult, IntoActiveModel, Iterable, NoContext, PrimaryKey,
    PrimaryKeyToColumn, Relation, RelationDef, RelationType, ScopedIn, StaticName, TableShape,
};
use serde_json::{Map, Value as Json};

use super::reach::{Instance, Reach};
use crate::{
    Dialect, Failure, Tag,
    kind::labels,
    scope::{ScopeList, Scoping},
};

/// A JSON object whose keys are neutral names, spelled as `dialect` spells
/// them.
pub fn object<const N: usize>(dialect: Dialect, fields: [(&str, Json); N]) -> Json {
    Json::Object(
        fields
            .into_iter()
            .map(|(key, value)| (dialect.option(key), value))
            .collect::<Map<_, _>>(),
    )
}

/// One column of a registered entity.
#[derive(Clone, Debug)]
pub struct ColumnInfo {
    /// The column's name in its table.
    pub name: String,
    /// The key the Rust field serializes under, `Column::json_key`.
    pub json_key: String,
    /// The `ColumnType` it declares, as Rust's `Debug` writes it.
    pub sql_type: String,
    /// The Rust type of its field, where the model reflects it.
    pub rust_type: Option<&'static str>,
    /// Whether the column takes null.
    pub nullable: bool,
    /// Whether it is part of the primary key.
    pub primary_key: bool,
    /// Whether the column is immutable (written on insert and never changed,
    /// including every column scope).
    pub immutable: bool,
    /// The kind its values bind and read as, or `None` for a type no kind
    /// names, whose values are given tagged.
    pub tag: Option<Tag>,
    /// An enum column's labels, an array's or a domain's over one included.
    pub labels: Option<Vec<String>>,
    /// The column's masking class (`Personal`, `Classified`, or `Redacted`),
    /// if any, used when formatting a record as text (`bindings.personal-masking`).
    pub mask: Option<Mask>,
}

impl ColumnInfo {
    /// The kind `value`, read from the column, carries: the column's own
    /// where it names a type, an enum's or a created range's, that the
    /// value, a string or an array of strings, does not carry, and otherwise
    /// the value's own. A value of another shape than such a column holds is
    /// refused.
    pub fn tag_of(&self, value: &Value) -> Result<Tag, Failure> {
        let incompatible = |what: &str| {
            Failure::Decode(format!(
                "compiled {what} returned an incompatible Rust Value"
            ))
        };
        Ok(match &self.tag {
            Some(tag @ Tag::Enum(_)) => match value {
                Value::String(_) => tag.clone(),
                _ => return Err(incompatible("enum")),
            },
            Some(tag @ Tag::Created(_)) => match value {
                Value::String(_) => tag.clone(),
                _ => return Err(incompatible("created range")),
            },
            Some(tag @ Tag::Array(element)) => match (element.as_ref(), value) {
                (Tag::Enum(_) | Tag::Created(_), Value::Array(ArrayType::String, _)) => tag.clone(),
                (Tag::Enum(_), _) => return Err(incompatible("enum array")),
                (Tag::Created(_), _) => return Err(incompatible("created range array")),
                _ => Tag::of_value(value),
            },
            _ => Tag::of_value(value),
        })
    }

    fn describe(&self, dialect: Dialect) -> Json {
        object(
            dialect,
            [
                ("name", self.name.clone().into()),
                ("json_key", self.json_key.clone().into()),
                ("sql_type", self.sql_type.clone().into()),
                ("rust_type", self.rust_type.into()),
                ("nullable", self.nullable.into()),
                ("primary_key", self.primary_key.into()),
                ("kind", self.tag.as_ref().map(Tag::key).into()),
                ("values", self.labels.clone().into()),
            ],
        )
    }
}

/// A registration name: 1–255 UTF-8 bytes without NUL.
pub fn registration_name(name: &str) -> Result<(), Failure> {
    if name.is_empty() || name.len() > 255 || name.contains('\0') {
        return Err(Failure::Construction(
            "a registration's name is 1–255 UTF-8 bytes without NUL".to_owned(),
        ));
    }
    Ok(())
}

/// An identifier part an entity names: 1–63 UTF-8 bytes without NUL, as
/// PostgreSQL keeps one.
fn identifier(name: &str) -> Result<(), Failure> {
    if name.is_empty() || name.contains('\0') || name.len() > 63 {
        return Err(Failure::Construction(format!(
            "{name:?} is no identifier: identifier parts are 1–63 UTF-8 bytes without NUL"
        )));
    }
    Ok(())
}

type RegimeFiller = fn(&mut TableShape);

/// A registered entity: its registration name, table, columns, key and
/// relations, and the Rust types behind it.
#[derive(Debug)]
pub struct EntityInfo {
    /// The name the registration is found by.
    pub name: String,
    /// The table's schema, the entity instance's own.
    pub schema: Option<String>,
    /// The table, the entity instance's own.
    pub table: String,
    /// The columns, in the entity's `Column` order.
    pub columns: Vec<ColumnInfo>,
    /// The primary key's columns, in order.
    pub primary_key: Vec<String>,
    /// Whether the key's last part is a period matched `WITHOUT OVERLAPS`.
    /// A lookup, update or delete by the key still compares it for equality.
    pub without_overlaps: bool,
    /// The table's unique keys over two columns or more, as the entity's
    /// `EntityName::unique_keys` declares them.
    pub unique_keys: &'static [pgorm::UniqueKey],
    relations: Vec<(String, RelationDef)>,
    rust: [&'static str; 4],
    /// The scopes the entity declares, by name, empty for an unscoped one.
    pub scoped: Vec<&'static str>,
    /// The exact Rust scope identities the entity declares, matching
    /// [`RegisteredScope::type_id`](crate::scope::RegisteredScope::type_id)
    /// so two scope types sharing a last path segment are never confused.
    pub scope_ids: Vec<pgorm::ScopeId>,
    /// Whether the entity is gated by personal-data choices (`#[pgorm(gated)]`
    /// or any personal category with an `opt_out` or `opt_in` activity).
    pub gated: bool,
    /// Personal-data gate and purpose metadata for this entity, if it is gated
    /// or holds any personal column.
    pub gate: Option<ShapeGate>,
    /// Masked columns `(column_name, mask)` of this entity for record text
    /// masking and error scrubbing.
    pub masked_columns: Vec<(String, Mask)>,
    /// Attached Rust regime-facts fillers registered via `Registry::under`.
    pub(crate) regime_fillers: Arc<RwLock<Vec<RegimeFiller>>>,
    /// The scopes the registry knows, through which a program's context
    /// becomes the Rust scope values its statements run under.
    pub scopes: ScopeList,
    /// How the registration's statements reach the entity, an
    /// `Arc<dyn Reach<E>>`, kept type-erased because the metadata is shared
    /// by every adapter of the registration whatever its Rust type.
    reach: Arc<dyn std::any::Any + Send + Sync>,
}

impl EntityInfo {
    /// The metadata of `entity` registered under `name`, its table and
    /// schema the instance's own, its statements built by the `_in` forms.
    // [spec:pgorm:req:bindings.entities+6]
    pub fn of<E>(name: &str, entity: E) -> Result<Self, Failure>
    where
        E: Entity + ScopedIn<NoContext> + Send + Sync + 'static,
        E::Model: IntoActiveModel<E::ActiveModel> + Sync,
        E::ActiveModel: Send + Sync,
    {
        Self::reached(name, Arc::new(Instance(entity)), ScopeList::default())
    }

    /// The metadata of the entity `reach` reaches, registered under `name`,
    /// its statements' contexts read through `scopes`.
    // [spec:pgorm:req:bindings.entities+6]
    // [spec:pgorm:req:bindings.scopes-registered]
    pub(crate) fn reached<E: Entity + Send + Sync + 'static>(
        name: &str,
        reach: Arc<dyn Reach<E>>,
        scopes: ScopeList,
    ) -> Result<Self, Failure> {
        let entity = reach.entity();
        registration_name(name)?;
        let table = entity.table_name().to_owned();
        let schema = entity.schema_name().map(str::to_owned);
        identifier(&table)?;
        if let Some(schema) = &schema {
            identifier(schema)?;
        }
        let primary_key: Vec<String> = <E::PrimaryKey as Iterable>::iter()
            .map(|key| key.into_column().as_str().to_owned())
            .collect();
        let reflected = E::Model::expected_columns();
        let mut columns: Vec<ColumnInfo> = Vec::new();
        for column in <E::Column as Iterable>::iter() {
            let column_name = column.as_str().to_owned();
            identifier(&column_name)?;
            if columns.iter().any(|seen| seen.name == column_name) {
                return Err(Failure::Construction(format!(
                    "{name} names the column {column_name:?} twice"
                )));
            }
            let definition = column.def();
            columns.push(ColumnInfo {
                rust_type: reflected.as_ref().and_then(|fields| {
                    fields
                        .iter()
                        .find(|field| field.name() == column_name)
                        .map(|field| field.rust_type())
                }),
                primary_key: primary_key.contains(&column_name),
                immutable: definition.is_immutable(),
                json_key: column.json_key().to_owned(),
                sql_type: format!("{:?}", definition.get_column_type()),
                nullable: definition.is_null(),
                tag: Tag::of_column(definition.get_column_type()),
                labels: labels(definition.get_column_type()),
                mask: definition.mask(),
                name: column_name,
            });
        }
        if columns.is_empty() {
            return Err(Failure::Construction(format!("{name} has no column")));
        }
        let gate = ShapeGate::of_entity::<E>();
        let gated = gate.as_ref().is_some_and(ShapeGate::is_gated);
        let masked_columns = columns
            .iter()
            .filter_map(|col| col.mask.map(|mask| (col.name.clone(), mask)))
            .collect();
        let scope_ids: Vec<pgorm::ScopeId> = TableShape::of_entity(entity)
            .scopes()
            .iter()
            .map(pgorm::TableScope::scope)
            .collect();
        Ok(Self {
            name: name.to_owned(),
            schema,
            table,
            columns,
            primary_key,
            without_overlaps: <E::PrimaryKey as PrimaryKey>::without_overlaps(),
            unique_keys: entity.unique_keys(),
            relations: <E::Relation as Iterable>::iter()
                .map(|relation| (format!("{relation:?}"), relation.def()))
                .collect(),
            rust: [
                std::any::type_name::<E>(),
                std::any::type_name::<E::Model>(),
                std::any::type_name::<E::ActiveModel>(),
                std::any::type_name::<E::Column>(),
            ],
            scoped: E::scopes()
                .map(|scopes| scopes.names().to_vec())
                .unwrap_or_default(),
            scope_ids,
            gated,
            gate,
            masked_columns,
            regime_fillers: Arc::new(RwLock::new(Vec::new())),
            scopes,
            reach: Arc::new(reach),
        })
    }

    /// How this registration's statements reach its entity, refused for a
    /// type the registration was not made for.
    // [spec:pgorm:req:bindings.entities+6]
    pub(crate) fn reach<E: Entity>(&self) -> Result<Arc<dyn Reach<E>>, pgorm::Error> {
        self.reach
            .downcast_ref::<Arc<dyn Reach<E>>>()
            .cloned()
            .ok_or_else(|| {
                pgorm::Error::Custom("the ActiveModel belongs to another registration".to_owned())
            })
    }

    /// Attach a Rust regime-facts filler to this entity's registration.
    pub(crate) fn add_regime_filler(&self, filler: fn(&mut TableShape)) {
        let mut fillers = self
            .regime_fillers
            .write()
            .unwrap_or_else(PoisonError::into_inner);
        fillers.push(filler);
    }

    /// Apply all attached Rust regime-facts fillers to `shape`.
    pub(crate) fn apply_regime_fillers(&self, shape: &mut TableShape) {
        let fillers = self
            .regime_fillers
            .read()
            .unwrap_or_else(PoisonError::into_inner);
        for filler in fillers.iter() {
            filler(shape);
        }
    }

    /// Refuse a statement on the entity under `cx`, `None` for one given no
    /// context, unless it holds each scope the entity declares and, when the
    /// entity is gated, a processing activity serving at least one of its
    /// personal categories; otherwise the Rust [`Scoping`] it runs under.
    // [spec:pgorm:req:bindings.scopes-registered]
    // [spec:pgorm:req:bindings.personal-gates]
    pub fn scoping(
        &self,
        cx: Option<&crate::scope::Context<Value>>,
        dialect: Dialect,
    ) -> Result<Arc<Scoping>, Failure> {
        crate::scope::check(&self.name, &self.scoped, cx, dialect)?;
        if self.gated {
            match cx {
                None => return Err(crate::personal::gate_no_activity(&self.name, None, dialect)),
                Some(cx) if cx.activity().is_none() => {
                    return Err(crate::personal::gate_no_activity(
                        &self.name,
                        Some(cx.label()),
                        dialect,
                    ));
                }
                Some(cx) => {
                    if let (Some(gate), Some(activity)) = (&self.gate, cx.activity()) {
                        gate.check_serves(activity)
                            .map_err(|err| Failure::Construction(err.to_string()))?;
                    }
                }
            }
        }
        match cx {
            Some(cx) => {
                let scoping = Scoping::new(&self.scopes.get(), cx)?;
                for id in &self.scope_ids {
                    if pgorm::ScopeContext::held(&scoping, id.type_id()).is_none() {
                        return Err(crate::scope::unheld(
                            &self.name,
                            &self.scoped,
                            Some(cx.label()),
                            dialect,
                        ));
                    }
                }
                Ok(Arc::new(scoping))
            }
            None => Ok(Arc::new(Scoping::default())),
        }
    }

    /// Refuse an update of `active` by key when any non-primary-key column it
    /// marks `Set` is immutable (including scope columns), as Rust's
    /// `Update::one` refuses it (`Error::ImmutableColumn`), when built rather
    /// than when run.
    pub fn check_update_active(&self, active: &super::Active) -> Result<(), Failure> {
        for column in &self.columns {
            if column.primary_key || !column.immutable {
                continue;
            }
            if matches!(active.get(&column.name)?, pgorm::ActiveValue::Set(_)) {
                return Err(crate::scope::immutable(&self.table, &column.name));
            }
        }
        Ok(())
    }

    /// Refuse an update assignment naming `name` when the column is unknown or
    /// immutable (including scope columns), as Rust's `Update::many` refuses
    /// it (`Error::ImmutableColumn`), when built rather than when run.
    pub fn check_update_column(&self, name: &str) -> Result<(), Failure> {
        let column = self.column(name)?;
        if column.immutable {
            return Err(crate::scope::immutable(&self.table, &column.name));
        }
        Ok(())
    }

    /// Refuse an `ON CONFLICT .. DO UPDATE SET` assigning an immutable column
    /// (including scope columns) when the conflict clause is attached.
    pub fn check_upsert(
        &self,
        on_conflict: &pgorm::pgorm_query::OnConflict,
    ) -> Result<(), Failure> {
        for name in on_conflict.updated_columns() {
            let name = name.to_string();
            if self
                .columns
                .iter()
                .any(|column| column.name == name && column.immutable)
            {
                return Err(crate::scope::immutable(&self.table, &name));
            }
        }
        Ok(())
    }

    /// Refuse a whole-model read or write under `cx` when `cx` holds an
    /// activity and any personal column of this entity does not serve it.
    // [spec:pgorm:req:bindings.personal-gates]
    pub fn check_whole_model_purpose(
        &self,
        cx: Option<&crate::scope::Context<Value>>,
    ) -> Result<(), Failure> {
        if let (Some(gate), Some(activity)) = (&self.gate, cx.and_then(|c| c.activity())) {
            gate.check_whole_model(activity)
                .map_err(|err| Failure::Construction(err.to_string()))?;
        }
        Ok(())
    }

    /// Refuse a projected read, filter, ordering or write touching `columns`
    /// under `cx` when any named column is personal and does not serve `cx`'s
    /// activity.
    // [spec:pgorm:req:bindings.personal-gates]
    pub fn check_columns_purpose(
        &self,
        cx: Option<&crate::scope::Context<Value>>,
        columns: &[&str],
    ) -> Result<(), Failure> {
        if let (Some(gate), Some(activity)) = (&self.gate, cx.and_then(|c| c.activity())) {
            gate.check_columns(activity, columns)
                .map_err(|err| Failure::Construction(err.to_string()))?;
        }
        Ok(())
    }

    /// How a join along `def` is held to its joined table's scopes and gates
    /// under `cx`: under none, refused where the table is scoped or gated,
    /// and otherwise joined plainly (`None`); under a context, refused unless
    /// it holds each scope and (when gated) an activity, and otherwise the
    /// Rust [`Scoping`] `join_for` runs under.
    // [spec:pgorm:req:bindings.scopes-registered]
    // [spec:pgorm:req:bindings.personal-gates]
    pub fn join_scoping(
        &self,
        def: &RelationDef,
        cx: Option<&crate::scope::Context<Value>>,
        dialect: Dialect,
    ) -> Result<Option<Arc<Scoping>>, Failure> {
        let names = def
            .to_scopes
            .map(|scopes| scopes.names())
            .unwrap_or_default();
        let table = def.to_tbl.qualifier().to_string();
        let to_gated = def
            .to_scopes
            .map(|scopes| scopes.is_gated())
            .unwrap_or(false);
        match cx {
            None if names.is_empty() && !to_gated => Ok(None),
            None if !names.is_empty() => Err(crate::scope::unscoped_join(&table, names, dialect)),
            None => Err(crate::personal::ungated_join(&table, dialect)),
            Some(cx) => {
                crate::scope::check(&table, names, Some(cx), dialect)?;
                if to_gated && cx.activity().is_none() {
                    return Err(crate::personal::ungated_join(&table, dialect));
                }
                Ok(Some(Arc::new(Scoping::new(&self.scopes.get(), cx)?)))
            }
        }
    }

    /// The column whose SQL name is `name`, refused as one the registration
    /// lacks.
    pub fn column(&self, name: &str) -> Result<&ColumnInfo, Failure> {
        self.columns
            .iter()
            .find(|column| column.name == name)
            .ok_or_else(|| Failure::Construction(format!("{} has no column {name:?}", self.name)))
    }

    /// The registration as `describe()` gives it, its keys and closed
    /// choices spelled as `dialect` spells them.
    // [spec:pgorm:req:bindings.entities+6]
    pub fn describe(&self, dialect: Dialect) -> Json {
        object(
            dialect,
            [
                ("name", self.name.clone().into()),
                ("schema", self.schema.clone().into()),
                ("table", self.table.clone().into()),
                (
                    "columns",
                    self.columns
                        .iter()
                        .map(|column| column.describe(dialect))
                        .collect::<Vec<_>>()
                        .into(),
                ),
                ("primary_key", self.primary_key.clone().into()),
                ("primary_key_without_overlaps", self.without_overlaps.into()),
                (
                    "unique_keys",
                    self.unique_keys
                        .iter()
                        .map(|key| {
                            object(
                                dialect,
                                [
                                    ("name", key.name.into()),
                                    ("columns", key.columns.to_vec().into()),
                                    ("nulls_not_distinct", key.nulls_not_distinct.into()),
                                ],
                            )
                        })
                        .collect::<Vec<_>>()
                        .into(),
                ),
                (
                    "relations",
                    self.relations
                        .iter()
                        .map(|(name, def)| relation(dialect, name, def))
                        .collect::<Vec<_>>()
                        .into(),
                ),
                (
                    "rust",
                    object(
                        dialect,
                        [
                            ("entity", self.rust[0].into()),
                            ("model", self.rust[1].into()),
                            ("active_model", self.rust[2].into()),
                            ("column", self.rust[3].into()),
                        ],
                    ),
                ),
            ],
        )
    }
}

/// A relation as `describe()` reports it: the parts of a compiled
/// declaration that change what a join along it means, and what the server
/// holds its foreign key's rows to. `on_condition` is present or absent only:
/// it is a Rust closure over the two tables' aliases, which has no rendering
/// of its own until a join supplies them.
// [spec:pgorm:req:bindings.entities+6]
// [spec:pgorm:req:bindings.relation-conditions]
pub(crate) fn relation(dialect: Dialect, name: &str, def: &RelationDef) -> Json {
    let pairs = |pairs: Vec<(String, String)>| -> Json {
        pairs
            .into_iter()
            .map(|(from, to)| vec![from, to])
            .collect::<Vec<_>>()
            .into()
    };
    object(
        dialect,
        [
            ("name", name.into()),
            (
                "type",
                Json::String(dialect.option(match def.rel_type {
                    RelationType::HasOne => "has_one",
                    RelationType::HasMany => "has_many",
                })),
            ),
            ("from", table(dialect, &def.from_tbl)),
            ("to", table(dialect, &def.to_tbl)),
            (
                "columns",
                pairs(
                    def.columns
                        .iter()
                        .map(|(from, to)| (from.to_string(), to.to_string()))
                        .collect(),
                ),
            ),
            (
                "period",
                def.columns
                    .period()
                    .map(|(from, to)| vec![from.to_string(), to.to_string()])
                    .into(),
            ),
            (
                "condition_type",
                Json::String(dialect.option(match def.condition_type {
                    ConditionType::All => "all",
                    ConditionType::Any => "any",
                })),
            ),
            ("on_condition", def.on_condition.is_some().into()),
            (
                "enforcement",
                def.enforcement
                    .map(|enforcement| {
                        Json::String(dialect.option(match enforcement {
                            Enforcement::Enforced => "enforced",
                            Enforcement::NotEnforced => "not_enforced",
                        }))
                    })
                    .unwrap_or(Json::Null),
            ),
            (
                "deferrability",
                def.deferrability
                    .map(|deferrability| {
                        Json::String(dialect.option(match deferrability {
                            Deferrability::NotDeferrable => "not_deferrable",
                            Deferrability::DeferrableInitiallyImmediate => {
                                "deferrable_initially_immediate"
                            }
                            Deferrability::DeferrableInitiallyDeferred => {
                                "deferrable_initially_deferred"
                            }
                        }))
                    })
                    .unwrap_or(Json::Null),
            ),
        ],
    )
}

/// A relation's table as `{schema, table}`; a relation joins entities, whose
/// FROM item is always a named table.
fn table(dialect: Dialect, item: &FromItem) -> Json {
    match item {
        FromItem::Table(table) => object(
            dialect,
            [
                (
                    "schema",
                    table.name.schema().map(|schema| schema.to_string()).into(),
                ),
                ("table", table.name.table().to_string().into()),
            ],
        ),
        other => object(
            dialect,
            [
                ("schema", Json::Null),
                ("table", other.qualifier().to_string().into()),
            ],
        ),
    }
}

#[cfg(test)]
mod tests {
    use pgorm::pgorm_query::{Condition, IntoName, TableName};
    use pgorm::{ColumnPairs, alias};

    use super::*;

    fn def() -> RelationDef {
        RelationDef {
            rel_type: RelationType::HasOne,
            from_tbl: FromItem::from(TableName::Table(alias("note").into_name())),
            to_tbl: FromItem::from(TableName::Table(alias("account").into_name())),
            columns: ColumnPairs::new(alias("account_id"), alias("id")),
            is_owner: true,
            on_delete: None,
            on_update: None,
            on_condition: None,
            fk_name: None,
            enforcement: Some(Enforcement::NotEnforced),
            deferrability: None,
            condition_type: ConditionType::All,
            from_scopes: None,
            to_scopes: None,
        }
    }

    // [spec:pgorm:req:bindings.entities+6/test]
    // [spec:pgorm:req:bindings.relation-conditions/test]    a relation's join shape is reported,
    // its keys and choices spelled by each binding's rule
    #[test]
    fn join_condition_shape_is_reported_in_each_spelling() {
        let plain = relation(Dialect::Python, "Account", &def());
        assert_eq!(plain["condition_type"], "all");
        assert_eq!(plain["on_condition"], false);
        assert_eq!(plain["type"], "has_one");
        assert_eq!(plain["enforcement"], "not_enforced");
        let mut either = def();
        either.condition_type = ConditionType::Any;
        either.on_condition = Some(Box::new(|_, _| Condition::all()));
        let either = relation(Dialect::JavaScript, "Account", &either);
        assert_eq!(either["conditionType"], "any");
        assert_eq!(either["onCondition"], true);
        assert_eq!(either["type"], "hasOne");
        assert_eq!(either["enforcement"], "notEnforced");
        assert_eq!(either["columns"], plain["columns"]);
    }
}
