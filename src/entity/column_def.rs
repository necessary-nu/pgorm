//! Column-type introspection and [`ColumnDef`] construction.

use super::*;
use pgorm_query::{ColumnRef, Expression, GeneratedKind, IdentityGeneration, Mask, SelectExpr};

/// pgorm's utility methods that act on [ColumnType]
pub trait ColumnTypeExt {
    /// Instantiate a new [ColumnDef]
    fn def(self) -> ColumnDef;

    /// Get the name of the enum if this is a enum column
    fn get_enum_name(&self) -> Option<&Name>;
}

// [spec:pgorm:req:entity.traits.column-def+3]
impl ColumnTypeExt for ColumnType {
    fn def(self) -> ColumnDef {
        ColumnDef {
            col_type: self,
            null: false,
            unique: false,
            indexed: false,
            default: None,
            comment: None,
            immutable: false,
            mask: None,
            subject: None,
            data: None,
            retain_from: false,
        }
    }

    fn get_enum_name(&self) -> Option<&Name> {
        enum_name(self)
    }
}

impl ColumnTypeExt for ColumnDef {
    fn def(self) -> ColumnDef {
        self
    }

    fn get_enum_name(&self) -> Option<&Name> {
        enum_name(&self.col_type)
    }
}

fn enum_name(col_type: &ColumnType) -> Option<&Name> {
    match col_type {
        ColumnType::Enum { name, .. } => Some(name),
        ColumnType::Array(col_type) => enum_name(col_type),
        _ => None,
    }
}

/// A type's name and schema as the structured [`TypeName`] a cast renders.
fn qualified(name: &Name, schema: &Option<Name>) -> pgorm_query::TypeName {
    let type_name = pgorm_query::TypeName::new(Name::clone(name));
    match schema {
        Some(schema) => type_name.schema(Name::clone(schema)),
        None => type_name,
    }
}

/// The enum type a column stores, as the structured [`TypeName`] every cast
/// renders — schema qualification carried, the array flag set for a column
/// holding an array of the enum.
///
/// A domain over an enum is cast to by its own name, which is the type a
/// value written to its column becomes; over an enum array the domain is the
/// array type, so its name carries no `[]`. A comparison takes
/// [`compared_enum`] instead.
// [spec:pgorm:sem:entity.traits.column.enum-cast+19]
pub(crate) fn enum_type_name(col_type: &ColumnType) -> Option<pgorm_query::TypeName> {
    match col_type {
        ColumnType::Enum { name, schema, .. } => Some(qualified(name, schema)),
        ColumnType::Array(col_type) => Some(enum_type_name(col_type)?.array()),
        ColumnType::Domain { name, schema, base } => {
            enum_type_name(base).map(|_| qualified(name, schema))
        }
        _ => None,
    }
}

/// The enum a column typed with a domain over one compares as, through any
/// further domains between them.
///
/// PostgreSQL resolves no operator for a domain over an enum, not even
/// between two values of the domain (`42883`, *operator does not exist: d =
/// d*), so the column and every value compared with it are cast to the enum.
/// A domain over an array of an enum is `None`: array comparison resolves for
/// it, as it does for every other domain's base.
// [spec:pgorm:sem:entity.traits.column.enum-cast+19]
pub(crate) fn compared_enum(col_type: &ColumnType) -> Option<pgorm_query::TypeName> {
    let ColumnType::Domain { base, .. } = col_type else {
        return None;
    };
    match under_domains(base) {
        ColumnType::Enum { name, schema, .. } => Some(qualified(name, schema)),
        _ => None,
    }
}

/// A column as a comparison operand: cast to the enum when its domain is
/// over one ([`compared_enum`]), itself otherwise.
// [spec:pgorm:sem:entity.traits.column.enum-cast+19]
pub(crate) fn compared_column<C: Column>(col: &C, expr: Expr) -> Expr {
    match compared_enum(col.def().get_column_type()) {
        Some(enum_type) => Expr::expr(expr.cast_as_type(enum_type)),
        None => expr,
    }
}

/// Wrap a bound `SimpleExpr::Value` in [`Value::masked`] when the column
/// carries a mask and the value is non-NULL, so plain values bound through a
/// redacted, personal or classified column's predicates stay masked too.
pub(crate) fn mask_expr(mask: Option<Mask>, expr: Expr) -> Expr {
    let Some(mask) = mask else {
        return expr;
    };
    match SimpleExpr::from(expr) {
        SimpleExpr::Value(value) if !value.is_null() => Expr::val(Value::masked(mask, value)),
        other => Expr::expr(other),
    }
}

/// A value compared with a column: cast to the enum when the column's domain
/// is over one, so it meets the column cast the same way, and through the
/// column's [`save_as`](Column::save_as) otherwise.
// [spec:pgorm:sem:entity.traits.column.enum-cast+19]
pub(crate) fn compared_value<C: Column>(col: &C, val: Expr) -> SimpleExpr {
    let def = col.def();
    let val = mask_expr(def.mask(), val);
    compared_value_as(def.get_column_type(), val, |val| col.save_as(val))
}

/// [`compared_value`] for a column of `col_type` whose values `save` writes:
/// what a column described only at run time, a disjoint shape's, compares
/// by.
// [spec:pgorm:sem:entity.traits.column.enum-cast+19]
pub(crate) fn compared_value_as(
    col_type: &ColumnType,
    val: Expr,
    save: impl FnOnce(Expr) -> SimpleExpr,
) -> SimpleExpr {
    match compared_enum(col_type) {
        Some(enum_type) => val.cast_as_type(enum_type),
        None => save(val),
    }
}

/// The type [`compared_value`] casts a value compared with `col` to, where
/// what it writes is a cast of the value itself: an enum, `money`, a created
/// range's type, a domain, or the type a `save_as` attribute names. `None`
/// for a column whose values travel bare, and for a `save_with` function
/// writing a value as anything but a cast of it. A pipeline mints its
/// placeholders apart from the column each is compared with, so it writes
/// the cast itself, from this.
// [spec:pgorm:sem:entity.traits.column.enum-cast+19]
pub(crate) fn compared_value_cast<C: Column>(col: &C) -> Option<pgorm_query::TypeName> {
    cast_of(|operand| compared_value(col, operand))
}

/// [`compared_value_cast`] for a column of `col_type` no entity describes,
/// its values written by the type's own cast ([`save_cast`]): what a
/// pipeline column a program describes at run time compares by.
// [spec:pgorm:sem:entity.traits.column.enum-cast+19]
// [spec:pgorm:sem:pipeline.described+1]
pub(crate) fn compared_type_cast(col_type: &ColumnType) -> Option<pgorm_query::TypeName> {
    cast_of(|operand| compared_value_as(col_type, operand, |val| save_cast(col_type, val)))
}

/// The type `compare` casts its operand to, when what it writes is a cast of
/// the operand itself.
pub(crate) fn cast_of(compare: impl FnOnce(Expr) -> SimpleExpr) -> Option<pgorm_query::TypeName> {
    const OPERAND: &str = "pgorm_compared_operand";
    match compare(Expr::expr(SimpleExpr::Raw(OPERAND))) {
        SimpleExpr::AsEnum(type_name, operand) if matches!(*operand, SimpleExpr::Raw(OPERAND)) => {
            Some(*type_name)
        }
        _ => None,
    }
}

/// The write cast [`Column::save_enum_array_as`] gives an array of
/// values of a column of `col_type`: cast to the array of the column's
/// `money` or enum, a created range's array through
/// [`Expression::as_range`], and anything else as it is.
// [spec:pgorm:sem:entity.traits.column.enum-cast+19]
// [spec:pgorm:def:sql.value.created-range+11]
// [spec:pgorm:req:sql.ast.cast-shape+3]
pub(crate) fn save_array_cast(col_type: &ColumnType, val: Expr) -> SimpleExpr {
    if let Some(money) = money_type_name(col_type) {
        return val.cast_as_type(money.array());
    }
    if let Some(created) = created_range_type_name(col_type) {
        return val.as_range(created.array());
    }
    match enum_type_name(col_type) {
        Some(type_name) => val.cast_as_type(type_name.array()),
        None => val.into(),
    }
}

/// The array counterpart of [`compared_value`], for the one-array operand of
/// `= ANY` and `<> ALL`: the enum's array, or the column's
/// [`save_array_as`](Column::save_array_as).
// [spec:pgorm:sem:entity.traits.column.enum-cast+19]
pub(crate) fn compared_array<C: Column>(col: &C, val: Expr) -> SimpleExpr {
    let def = col.def();
    let val = mask_expr(def.mask(), val);
    match compared_enum(def.get_column_type()) {
        Some(enum_type) => val.cast_as_type(enum_type.array()),
        None => col.save_array_as(val),
    }
}

/// A subquery a column's membership is tested against, in the form the
/// comparison takes it.
// [spec:pgorm:sem:entity.traits.column.enum-cast+19]
pub(crate) enum ComparedSubquery {
    /// Compared row by row, `IN (..)` / `NOT IN (..)`: as written, or with its
    /// one projected expression cast to the enum in place.
    Rows(Box<SelectStatement>),
    /// Compared as one array value, `= ANY(..)` / `<> ALL(..)`: the
    /// subquery's `ARRAY(..)` cast to the enum's array.
    Array(SimpleExpr),
}

/// A subquery a column's membership is tested against: when the column's
/// domain is over an enum, its one projected expression cast to the enum,
/// under the alias it had.
///
/// The cast is needed even where the subquery projects a column of the same
/// domain, as the column cast to the enum and the domain resolve no operator
/// either (`42883`, *operator does not exist: e = d*). A projection the cast
/// cannot reach in place — `*`, whose cast is not SQL, or a window function's,
/// which pgorm-query pairs with its `OVER` — is collected into an array
/// instead, and the array cast. The server still refuses that subquery if it
/// yields more than one column (`42601`), as it refuses it under `IN`, so a
/// wide `*` is never narrowed to its first column. Several projected
/// expressions are left as written: the membership is of one column, so the
/// server refuses them (`42601`, *subquery has too many columns*) whatever
/// their types.
// [spec:pgorm:sem:entity.traits.column.enum-cast+19]
pub(crate) fn compared_subquery<C: Column>(
    col: &C,
    mut query: SelectStatement,
) -> ComparedSubquery {
    let Some(enum_type) = compared_enum(col.def().get_column_type()) else {
        return ComparedSubquery::Rows(Box::new(query));
    };
    let [projected] = query.selects() else {
        return ComparedSubquery::Rows(Box::new(query));
    };
    let plain = projected.window().is_none()
        && !matches!(
            projected.expr(),
            SimpleExpr::Column(ColumnRef::Asterisk | ColumnRef::TableAsterisk(_))
        );
    if !plain {
        let array = Expr::expr(Expr::array(query)).cast_as_type(enum_type.array());
        return ComparedSubquery::Array(array);
    }
    let cast = projected.expr().clone().cast_as_type(enum_type);
    let projected = match &projected.alias {
        Some(alias) => SelectExpr::new_as(cast, Name::clone(alias)),
        None => SelectExpr::new(cast),
    };
    query.clear_selects();
    query.expr(projected);
    ComparedSubquery::Rows(Box::new(query))
}

/// Whether a column holds an array, under any domains it is typed with: what
/// decides whether an enum column is read as `text` or `text[]`.
// [spec:pgorm:sem:entity.traits.column.enum-cast+19]
pub(crate) fn holds_array(col_type: &ColumnType) -> bool {
    match col_type {
        ColumnType::Array(_) => true,
        ColumnType::Domain { base, .. } => holds_array(base),
        _ => false,
    }
}

/// The type a column's values are, under any domains it is typed with.
pub(crate) fn under_domains(col_type: &ColumnType) -> &ColumnType {
    match col_type {
        ColumnType::Domain { base, .. } => under_domains(base),
        _ => col_type,
    }
}

/// The range or multirange type a schema created that a column stores, as
/// the [`TypeName`] a value written to it is cast to: a domain over one is
/// cast to by the domain's name, which reads the same text, and an array of
/// either to its array, which reads an array of the texts.
// [spec:pgorm:def:sql.value.created-range+11]
pub(crate) fn created_range_type_name(col_type: &ColumnType) -> Option<pgorm_query::TypeName> {
    match col_type {
        ColumnType::CreatedRange { name, schema, .. }
        | ColumnType::CreatedMultirange { name, schema, .. } => Some(qualified(name, schema)),
        ColumnType::Array(member) => created_range_type_name(member).map(|name| name.array()),
        ColumnType::Domain { name, schema, base } => {
            created_range_type_name(base).map(|_| qualified(name, schema))
        }
        _ => None,
    }
}

/// The `money` type a column stores, as the [`TypeName`] a value written to
/// it is cast to: the array flag set for a column holding an array of it, and
/// a domain over either cast to by its own name, so its constraints apply.
///
/// On the wire a `money` is an `int8` count of the currency's minor units,
/// whose scale only the server's `lc_monetary` knows, and which `Decimal`
/// does not read. Its column is therefore read cast to `numeric`
/// ([`money_carrier`]), and a value written to it is cast to the column's
/// type from the type its placeholder is pinned to, `numeric` for a
/// `Decimal` (`sql.render.cast-param-type`), PostgreSQL converting at that
/// scale both ways. A value left `numeric` would assign but not compare
/// (`42883`, *operator does not exist: money = numeric*).
// [spec:pgorm:sem:entity.traits.column.enum-cast+19]
pub(crate) fn money_type_name(col_type: &ColumnType) -> Option<pgorm_query::TypeName> {
    match col_type {
        ColumnType::Money => Some(pgorm_query::TypeName::new(Name::runtime("money"))),
        ColumnType::Array(col_type) => Some(money_type_name(col_type)?.array()),
        ColumnType::Domain { name, schema, base } => {
            money_type_name(base).map(|_| qualified(name, schema))
        }
        _ => None,
    }
}

/// The `numeric` a `money` column is read as ([`money_type_name`]), or
/// `numeric[]` for an array of them.
// [spec:pgorm:sem:entity.traits.column.enum-cast+19]
pub(crate) fn money_carrier(array: bool) -> pgorm_query::TypeName {
    let numeric = pgorm_query::TypeName::new(Name::runtime("numeric"));
    match array {
        true => numeric.array(),
        false => numeric,
    }
}

/// What fills a column an insert leaves out: a `DEFAULT` expression, the
/// sequence of an identity column, or the expression of a generated one.
///
/// The three share one slot because PostgreSQL holds them to one: a column
/// declaring any two is refused (`42601`, "both default and identity
/// specified", "both default and generation expression specified", "both
/// identity and generation expression specified"), so a definition carrying
/// two has no table to describe.
// [spec:pgorm:req:entity.traits.column-def+3]
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum ColumnDefault {
    /// `DEFAULT <expr>`.
    Expr(SimpleExpr),
    /// `GENERATED { ALWAYS | BY DEFAULT } AS IDENTITY`.
    Identity(IdentityGeneration),
    /// `GENERATED ALWAYS AS (<expr>) { STORED | VIRTUAL }`.
    Generated(SimpleExpr, GeneratedKind),
}

// [spec:pgorm:req:entity.traits.column-def+3]
impl ColumnDef {
    /// Marks the column as `UNIQUE`
    pub fn unique(mut self) -> Self {
        self.unique = true;
        self
    }
    /// Set column comment
    pub fn comment(mut self, v: &str) -> Self {
        self.comment = Some(v.into());
        self
    }

    /// Mark the column as nullable
    pub fn null(self) -> Self {
        self.nullable()
    }

    /// Mark the column as nullable
    pub fn nullable(mut self) -> Self {
        self.null = true;
        self
    }

    /// Set the `indexed` field  to `true`
    pub fn indexed(mut self) -> Self {
        self.indexed = true;
        self
    }

    /// Set the default value, replacing an identity or a generation expression
    pub fn default_value<T>(mut self, value: T) -> Self
    where
        T: Into<Value>,
    {
        self.default = Some(ColumnDefault::Expr(value.into().into()));
        self
    }

    /// Set the default value or expression of a column, replacing an identity
    /// or a generation expression
    pub fn default<T>(mut self, default: T) -> Self
    where
        T: Into<SimpleExpr>,
    {
        self.default = Some(ColumnDefault::Expr(default.into()));
        self
    }

    /// Generate the column's values `ALWAYS` — `GENERATED ALWAYS AS
    /// IDENTITY` — replacing a default or a generation expression.
    ///
    /// An insert that leaves the column out takes the sequence's next value,
    /// and one that names it is refused (`428C9`), as is an update that sets
    /// it. This is how a generated column inside a composite primary key is
    /// declared — `id` in `(tenant_id, id)` — since the serial family
    /// [`auto_increment`](crate::PrimaryKey::auto_increment) draws from
    /// belongs to a one-column key alone.
    pub fn identity(mut self) -> Self {
        self.default = Some(ColumnDefault::Identity(IdentityGeneration::Always));
        self
    }

    /// Generate the column's values `BY DEFAULT` — `GENERATED BY DEFAULT AS
    /// IDENTITY` — replacing a default or a generation expression: an insert
    /// that leaves the column out takes the sequence's next value, and one that
    /// names it keeps the value it names.
    pub fn identity_by_default(mut self) -> Self {
        self.default = Some(ColumnDefault::Identity(IdentityGeneration::ByDefault));
        self
    }

    /// Compute the column from the others in its row —
    /// `GENERATED ALWAYS AS (<expr>) { STORED | VIRTUAL }` — replacing a
    /// default or an identity.
    ///
    /// A generated column is read like any other and written by nobody: an
    /// insert or update that supplies a value for it is refused (`428C9`), as
    /// one naming a `GENERATED ALWAYS` identity column is, so a model writes
    /// it by leaving it `NotSet`. A [`Virtual`](GeneratedKind::Virtual) one
    /// cannot be `unique` or `indexed`, which PostgreSQL refuses (`0A000`) when
    /// the schema is created.
    pub fn generated<T>(mut self, expr: T, kind: GeneratedKind) -> Self
    where
        T: Into<SimpleExpr>,
    {
        self.default = Some(ColumnDefault::Generated(expr.into(), kind));
        self
    }

    /// Mark the column immutable: written when its row is inserted and
    /// never changed after, so an update setting it is refused as
    /// [`Error::ImmutableColumn`](crate::Error::ImmutableColumn) before
    /// anything is sent, and an upsert's `DO UPDATE SET` naming it is too.
    /// The `Entity` derive's `#[pgorm(immutable)]` writes it, and every scope
    /// column is one, since a row cannot leave its scope. The schema is the
    /// same either way: what holds a statement pgorm does not build to it is
    /// the application's, a trigger for one.
    // [spec:pgorm:def:entity.immutable]
    pub fn immutable(mut self) -> Self {
        self.immutable = true;
        self
    }

    /// Whether the column is immutable: see [`immutable`](Self::immutable).
    // [spec:pgorm:def:entity.immutable]
    pub fn is_immutable(&self) -> bool {
        self.immutable
    }

    /// Mark the column as holding redacted secret values.
    ///
    /// Set automatically by `#[derive(Entity)]` for `Redacted<T>` and
    /// `Option<Redacted<T>>` fields. Plain values bound through this column's
    /// predicates (`eq`, `is_in`, `between`, `like`, etc.) are wrapped in
    /// `Value::Redacted`, and PostgreSQL errors touching the table scrub this
    /// column's values and drop row-echoing `DETAIL` lines.
    pub fn redacted(self) -> Self {
        self.with_mask(Mask::Redacted)
    }

    /// Mark the column with a [`Mask`] label (`<redacted>`, `<personal>`, or
    /// `<classified>`). When combined with an existing mask, the stricter mask
    /// wins (`Redacted` > `Classified` > `Personal`).
    pub fn with_mask(mut self, mask: Mask) -> Self {
        self.mask = Some(match self.mask {
            Some(existing) => existing.stricter(mask),
            None => mask,
        });
        self
    }

    /// Used by `#[derive(Entity)]` to mark `Redacted<T>` fields automatically.
    #[doc(hidden)]
    pub fn __redacted_if(self, yes: bool) -> Self {
        if yes { self.redacted() } else { self }
    }

    /// Whether the column is marked redacted (`Mask::Redacted`).
    pub fn is_redacted(&self) -> bool {
        self.mask == Some(Mask::Redacted)
    }

    /// The [`Mask`] on this column, if any.
    pub fn mask(&self) -> Option<Mask> {
        self.mask
    }

    /// Get [ColumnType] as reference
    pub fn get_column_type(&self) -> &ColumnType {
        &self.col_type
    }

    /// Returns true if the column is nullable
    pub fn is_null(&self) -> bool {
        self.null
    }
}

pub(crate) fn cast_enum_as<F>(expr: Expr, col_type: &ColumnType, f: F) -> SimpleExpr
where
    F: Fn(Expr, pgorm_query::TypeName, &ColumnType) -> SimpleExpr,
{
    match col_type {
        #[cfg(all(feature = "with-json", feature = "postgres-array"))]
        ColumnType::Json | ColumnType::JsonBinary => {
            use pgorm_query::ArrayType;
            use serde_json::Value as Json;

            #[allow(clippy::boxed_local)]
            fn unbox<T>(boxed: Box<T>) -> T {
                *boxed
            }

            let expr = expr.into();
            match expr {
                SimpleExpr::Value(Value::Array(ArrayType::Json, Some(json_vec))) => {
                    // flatten Array(Vec<Json>) into Json
                    let json_vec: Vec<Json> = json_vec
                        .into_iter()
                        .filter_map(|val| match val.into_unmasked() {
                            Value::Json(Some(json)) => Some(unbox(json)),
                            _ => None,
                        })
                        .collect();
                    SimpleExpr::Value(Value::Json(Some(Box::new(json_vec.into()))))
                }
                SimpleExpr::Value(Value::Array(ArrayType::Json, None)) => {
                    SimpleExpr::Value(Value::Json(None))
                }
                SimpleExpr::Value(Value::Redacted(mask, inner)) => match *inner {
                    Value::Array(ArrayType::Json, Some(json_vec)) => {
                        let json_vec: Vec<Json> = json_vec
                            .into_iter()
                            .filter_map(|val| match val.into_unmasked() {
                                Value::Json(Some(json)) => Some(unbox(json)),
                                _ => None,
                            })
                            .collect();
                        SimpleExpr::Value(Value::masked(
                            mask,
                            Value::Json(Some(Box::new(json_vec.into()))),
                        ))
                    }
                    Value::Array(ArrayType::Json, None) => SimpleExpr::Value(Value::Json(None)),
                    other => SimpleExpr::Value(Value::Redacted(mask, Box::new(other))),
                },
                _ => expr,
            }
        }
        _ => match enum_type_name(col_type) {
            Some(type_name) => f(expr, type_name, col_type),
            None => expr.into(),
        },
    }
}

#[cfg(test)]
mod tests {
    use crate::{Column, Entity};
    use pgorm_query::Expression;

    // [spec:pgorm:sem:entity.traits.column.enum-cast+19/test]    every
    // value-position operand passes through `save_as` — between, if_null and
    // the array membership forms included — for the derive-generated override
    // and the enum default alike
    // [spec:pgorm:sem:entity.traits.column.enum-cast+19/test]    a
    // schema-qualified enum type reaches every rendering qualified: the value
    // cast, the array cast, the CREATE TABLE column type and CREATE TYPE
    #[test]
    #[cfg(feature = "macros")]
    fn schema_qualified_enum_renders_qualified_everywhere() {
        use crate::{QueryFilter, Schema, Statement};

        mod housed {
            use crate as pgorm;
            use crate::entity::prelude::*;

            #[derive(Clone, Debug, PartialEq, Eq, Entity)]
            #[pgorm(table_name = "housed")]
            pub struct Model {
                #[pgorm(primary_key, auto_increment = false)]
                pub id: i32,
                #[pgorm(column_type = ColumnType::Enum {
                    name: Name::runtime("status"),
                    schema: Some(Name::runtime("custom")),
                    variants: vec![Name::runtime("open")],
                })]
                pub status: String,
            }

            #[derive(Copy, Clone, Debug, Relation)]
            pub enum Relation {}
        }

        assert_eq!(
            housed::Entity::find()
                .filter(housed::Column::Status.eq("open"))
                .as_query()
                .to_string(),
            [
                r#"SELECT "housed"."id", CAST("housed"."status" AS text)"#,
                r#"FROM "housed" WHERE "housed"."status" = CAST('open' AS custom.status)"#,
            ]
            .join(" ")
        );
        assert_eq!(
            housed::Entity::find()
                .filter(housed::Column::Status.eq_any(["open".to_owned()]))
                .as_query()
                .to_string()
                .split_once("WHERE ")
                .expect("a WHERE clause")
                .1,
            r#""housed"."status" = ANY(CAST(ARRAY ['open'] AS custom.status[]))"#
        );

        let schema = Schema::new();
        assert_eq!(
            schema
                .create_enum_from_entity(housed::Entity)
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>(),
            [r#"CREATE TYPE "custom"."status" AS ENUM ('open')"#]
        );
        assert!(
            schema
                .create_table_from_entity(housed::Entity)
                .expect("the entity's table is generated")
                .to_string()
                .contains(r#""status" custom.status NOT NULL"#),
            "the column type renders qualified: {}",
            schema
                .create_table_from_entity(housed::Entity)
                .expect("the entity's table is generated")
        );
    }

    /// A table whose `mood` column's domain is over an enum through a further
    /// domain.
    #[cfg(feature = "macros")]
    mod moody {
        use crate as pgorm;
        use crate::entity::prelude::*;

        /// `custom.mood`, under `app.temper`, under `app.calm_temper`.
        fn calm_temper() -> ColumnType {
            let domain = |name: &str, base: ColumnType| ColumnType::Domain {
                name: Name::runtime(name),
                schema: Some(Name::runtime("app")),
                base: Arc::new(base),
            };
            domain(
                "calm_temper",
                domain(
                    "temper",
                    ColumnType::Enum {
                        name: Name::runtime("mood"),
                        schema: Some(Name::runtime("custom")),
                        variants: vec![Name::runtime("calm"), Name::runtime("busy")],
                    },
                ),
            )
        }

        #[derive(Clone, Debug, PartialEq, Eq, Entity)]
        #[pgorm(table_name = "moody")]
        pub struct Model {
            #[pgorm(primary_key, auto_increment = false)]
            pub id: i32,
            #[pgorm(column_type = calm_temper())]
            pub mood: String,
        }

        #[derive(Copy, Clone, Debug, Relation)]
        pub enum Relation {}
    }

    // [spec:pgorm:sem:entity.traits.column.enum-cast+19/test]    a column whose
    // domain is over an enum compares as the enum: every predicate form casts
    // the column and its value operands to the enum, an array operand to its
    // array, while a value written to the column is still cast to the domain
    #[test]
    #[cfg(feature = "macros")]
    fn domain_enum_column_compares_as_enum() {
        use crate::{QueryFilter, Statement};
        use pgorm_query::{BinOper, Expr, Query};

        use moody::Column::{Id, Mood};
        let condition = |filter: pgorm_query::SimpleExpr| {
            moody::Entity::find()
                .filter(filter)
                .as_query()
                .to_string()
                .split_once("WHERE ")
                .expect("a WHERE clause")
                .1
                .to_owned()
        };
        let column = r#"CAST("moody"."mood" AS custom.mood)"#;
        let calm = "CAST('calm' AS custom.mood)";
        let busy = "CAST('busy' AS custom.mood)";
        assert_eq!(condition(Mood.eq("calm")), format!("{column} = {calm}"));
        assert_eq!(condition(Mood.lte("busy")), format!("{column} <= {busy}"));
        assert_eq!(
            condition(Mood.between("calm", "busy")),
            format!("{column} BETWEEN {calm} AND {busy}")
        );
        assert_eq!(
            condition(Mood.not_between_symmetric("busy", "calm")),
            format!("{column} NOT BETWEEN SYMMETRIC {busy} AND {calm}")
        );
        assert_eq!(
            condition(Mood.is_distinct_from("calm")),
            format!("{column} IS DISTINCT FROM {calm}")
        );
        assert_eq!(
            condition(Mood.is_not_in(["calm", "busy"])),
            format!("{column} NOT IN ({calm}, {busy})")
        );
        assert_eq!(
            condition(Mood.eq_any(["calm".to_owned()])),
            format!("{column} = ANY(CAST(ARRAY ['calm'] AS custom.mood[]))")
        );
        assert_eq!(
            condition(Mood.ne_all(["calm".to_owned()])),
            format!("{column} <> ALL(CAST(ARRAY ['calm'] AS custom.mood[]))")
        );
        assert_eq!(
            condition(Mood.compare_any(BinOper::GreaterThan, vec!["calm".to_owned()])),
            format!("{column} > ANY(CAST(ARRAY ['calm'] AS custom.mood[]))")
        );
        assert_eq!(
            condition(Expr::expr(Mood.if_null("calm")).is_not_null()),
            format!("COALESCE({column}, {calm}) IS NOT NULL")
        );
        assert_eq!(condition(Mood.eq_col(Mood)), format!("{column} = {column}"));
        assert_eq!(
            condition(Mood.ne_col(Id)),
            format!(r#"{column} <> "moody"."id""#)
        );
        assert_eq!(
            condition(Mood.eq_expr(Expr::val("calm"))),
            format!("{column} = 'calm'")
        );
        assert_eq!(
            Query::insert()
                .into_table(moody::Entity)
                .columns([Mood])
                .values_panic([Mood.save_as(Expr::val("calm"))])
                .to_string(),
            r#"INSERT INTO "moody" ("mood") VALUES (CAST('calm' AS app.calm_temper))"#
        );
    }

    // [spec:pgorm:sem:entity.traits.column.enum-cast+19/test]    a column whose
    // domain is over an enum is compared as the enum in subquery membership,
    // the subquery's one plain projection cast with it, a `*`, a table's `*` or
    // a windowed projection compared through the subquery's array cast to the
    // enum's, several projections left as written, aggregated as the enum by
    // max and min but not by count,
    // and cast on its side of a relation's join, reversal included, while a
    // pair of plain columns joins bare
    // [spec:pgorm:sem:query.build.join+5/test]    each side of a pair whose
    // column's domain is over an enum is cast, and its record follows rev()
    #[test]
    #[cfg(feature = "macros")]
    fn domain_enum_subqueries_joins_and_extrema_cast() {
        use crate::{JoinType, QueryFilter, QuerySelect, RelationDef, Statement};
        use pgorm_query::{Asterisk, Expr, Func, Name, Query, WindowStatement, alias};

        use moody::Column::{Id, Mood};
        let condition = |filter: pgorm_query::SimpleExpr| {
            moody::Entity::find()
                .filter(filter)
                .as_query()
                .to_string()
                .split_once("WHERE ")
                .expect("a WHERE clause")
                .1
                .to_owned()
        };
        let column = r#"CAST("moody"."mood" AS custom.mood)"#;
        let moods = || Query::select().column(Mood).from(moody::Entity).to_owned();
        assert_eq!(
            condition(Mood.in_subquery(moods())),
            format!(r#"{column} IN (SELECT CAST("mood" AS custom.mood) FROM "moody")"#)
        );
        assert_eq!(
            condition(
                Mood.not_in_subquery(
                    Query::select()
                        .expr_as(Expr::col(Mood), alias("m"))
                        .from(moody::Entity)
                        .to_owned()
                )
            ),
            format!(r#"{column} NOT IN (SELECT CAST("mood" AS custom.mood) AS "m" FROM "moody")"#)
        );
        let array = |subquery: &str| format!("CAST(ARRAY({subquery}) AS custom.mood[])");
        assert_eq!(
            condition(
                Mood.in_subquery(
                    Query::select()
                        .column(Asterisk)
                        .from(moody::Entity)
                        .to_owned()
                )
            ),
            format!("{column} = ANY({})", array(r#"SELECT * FROM "moody""#))
        );
        assert_eq!(
            condition(
                Mood.not_in_subquery(
                    Query::select()
                        .column((moody::Entity, Asterisk))
                        .from(moody::Entity)
                        .to_owned()
                )
            ),
            format!(
                "{column} <> ALL({})",
                array(r#"SELECT "moody".* FROM "moody""#)
            )
        );
        assert_eq!(
            condition(
                Mood.in_subquery(
                    Query::select()
                        .expr_window_as(
                            Func::named(Name::runtime("lag")).arg(Expr::col(Mood)),
                            WindowStatement::partition_by(Id),
                            alias("previous"),
                        )
                        .from(moody::Entity)
                        .to_owned()
                )
            ),
            format!(
                "{column} = ANY({})",
                array(
                    r#"SELECT lag("mood") OVER ( PARTITION BY "id" ) AS "previous" FROM "moody""#
                )
            )
        );
        assert_eq!(
            condition(
                Mood.in_subquery(
                    Query::select()
                        .columns([Id, Mood])
                        .from(moody::Entity)
                        .to_owned()
                )
            ),
            format!(r#"{column} IN (SELECT "id", "mood" FROM "moody")"#)
        );
        assert_eq!(
            condition(Id.in_subquery(Query::select().column(Id).from(moody::Entity).to_owned())),
            r#""moody"."id" IN (SELECT "id" FROM "moody")"#
        );

        let extrema = moody::Entity::find()
            .select_only()
            .expr(Mood.max())
            .expr(Mood.min())
            .expr(Mood.count())
            .as_query()
            .to_string();
        assert_eq!(
            extrema,
            format!(r#"SELECT MAX({column}), MIN({column}), COUNT("moody"."mood") FROM "moody""#)
        );

        let joined = |rel: RelationDef| {
            moody::Entity::find()
                .select_only()
                .column(Id)
                .join_as(JoinType::InnerJoin, rel, alias("other"))
                .as_query()
                .to_string()
                .split_once(" ON ")
                .expect("an ON clause")
                .1
                .to_owned()
        };
        let other = r#"CAST("other"."mood" AS custom.mood)"#;
        let both: RelationDef = moody::Entity::belongs_to(moody::Entity)
            .columns(Mood, Mood)
            .and_columns(Id, Id)
            .into();
        assert_eq!(
            joined(both),
            format!(r#"{column} = {other} AND "moody"."id" = "other"."id""#)
        );
        let crossed = || -> RelationDef {
            moody::Entity::belongs_to(moody::Entity)
                .columns(Mood, Id)
                .into()
        };
        assert_eq!(joined(crossed()), format!(r#"{column} = "other"."id""#));
        assert_eq!(
            joined(crossed().rev()),
            format!(r#""moody"."id" = {other}"#)
        );
    }
}
