//! A declared model's foreign keys, as pgorm's `TableShape` writes them.

use pgorm::{
    ColumnPairs, RelationDef, TableShape,
    pgorm_query::{ForeignKeyAction, Name, TableName},
};

use crate::{Dialect, Failure};

/// One `belongs_to` relation of a declared model, as a binding read it: the
/// columns it pairs at each end, the table it reaches, its actions and its
/// constraint's name.
#[derive(Debug)]
pub struct BelongsTo {
    /// The model's own columns the key holds, in order.
    pub from: Vec<String>,
    /// The columns of `target` they reference, in the same order.
    pub to: Vec<String>,
    /// The table the key references.
    pub target: TableName,
    /// The key's `ON DELETE` action, or none for PostgreSQL's default.
    pub on_delete: Option<ForeignKeyAction>,
    /// The key's `ON UPDATE` action, or none for PostgreSQL's default.
    pub on_update: Option<ForeignKeyAction>,
    /// The constraint's name, or none for the one pgorm gives it.
    pub fk_name: Option<String>,
}

/// `shape` with `relation`'s foreign key, labelled in what pgorm refuses by
/// the table it reaches and the columns it pairs there.
// [spec:pgorm:req:bindings.schema-from-model]
pub fn with_relation(shape: TableShape, relation: BelongsTo) -> Result<TableShape, Failure> {
    let (Some(first_from), Some(first_to)) = (relation.from.first(), relation.to.first()) else {
        return Err(Failure::Construction(
            "a relation pairs at least one column".to_owned(),
        ));
    };
    let mut pairs = ColumnPairs::new(Name::runtime(first_from), Name::runtime(first_to));
    for (from, to) in relation.from.iter().zip(&relation.to).skip(1) {
        pairs.push(Name::runtime(from), Name::runtime(to));
    }
    let label = format!(
        "{}({})",
        relation.target.table().to_string(),
        relation.from.join(", ")
    );
    let mut def = RelationDef::belongs_to(shape.table().clone(), relation.target, pairs);
    def.on_delete = relation.on_delete;
    def.on_update = relation.on_update;
    def.fk_name = relation.fk_name;
    shape
        .with_relation(label, def)
        .map_err(|error| Failure::Construction(error.to_string()))
}

/// Canonical SQL aliases (`r0`, `r1`, ...) for all `hop_count` hops of a
/// `Linked` chain, delegated directly to [`pgorm::LinkedAlias::hop`].
// [spec:pgorm:req:n-plus-one.batch-primitives.bindings]
pub fn linked_hop_aliases(hop_count: usize) -> Result<Vec<String>, Failure> {
    if hop_count == 0 {
        return Err(Failure::Construction(
            "a linked chain must contain at least one relation".to_owned(),
        ));
    }
    Ok((0..hop_count)
        .map(|index| pgorm::LinkedAlias::hop(index).to_string())
        .collect())
}

/// Validate the attribute name used by `attach(...)` when copying loaded
/// relations onto shallow-copied parent records.
// [spec:pgorm:req:n-plus-one.batch-primitives.bindings]
pub fn validate_attach_attribute(name: &str) -> Result<&str, Failure> {
    if name.is_empty() || name.contains('\0') {
        return Err(Failure::Construction(
            "attach attribute name must be a non-empty string without NUL bytes".to_owned(),
        ));
    }
    Ok(name)
}

/// Validate `limit_per_parent` and `offset_per_parent` bounds and conflict
/// rules for batched loaders across Python and JavaScript.
// [spec:pgorm:req:n-plus-one.per-parent-limit.bindings]
pub fn validate_per_parent_slice(
    limit_per_parent: Option<i64>,
    offset_per_parent: Option<i64>,
    has_whole_batch_slice: bool,
    is_to_many: bool,
    dialect: Dialect,
) -> Result<(Option<u64>, Option<u64>), Failure> {
    let limit_name = dialect.option("limit_per_parent");
    let offset_name = dialect.option("offset_per_parent");
    let limit = match limit_per_parent {
        None => None,
        Some(v) if v < 0 => {
            return Err(Failure::Construction(format!(
                "{limit_name} must be a non-negative integer, got {v}"
            )));
        }
        #[allow(clippy::cast_sign_loss)]
        Some(v) => Some(v as u64),
    };
    let offset = match offset_per_parent {
        None => None,
        Some(v) if v < 0 => {
            return Err(Failure::Construction(format!(
                "{offset_name} must be a non-negative integer, got {v}"
            )));
        }
        #[allow(clippy::cast_sign_loss)]
        Some(v) => Some(v as u64),
    };
    if limit.is_none() && offset.is_none() {
        return Ok((None, None));
    }
    if !is_to_many {
        return Err(Failure::Construction(format!(
            "{limit_name} and {offset_name} apply only to to-many or linked loaders"
        )));
    }
    if has_whole_batch_slice {
        return Err(Failure::Construction(format!(
            "cannot combine whole-batch limit/offset on query with {limit_name} or {offset_name}"
        )));
    }
    Ok((limit, offset))
}

/// Validate a declarative `include(..., strategy=...)` execution strategy name
/// across Python and JavaScript (`"batched"` or `"lateral_json"`).
// [spec:pgorm:req:n-plus-one.tree.bindings]
pub fn parse_tree_strategy(strategy: &str, dialect: Dialect) -> Result<&'static str, Failure> {
    match strategy {
        "batched" => Ok("batched"),
        "lateral_json" => Ok("lateral_json"),
        other => Err(Failure::Construction(format!(
            "{} must be \"batched\" or \"lateral_json\", got {other:?}",
            dialect.option("strategy")
        ))),
    }
}

/// Validate that every projected column in a `lateral_json` eager-load branch
/// has a lossless JSONB round-trip and is not masked/restricted personal data.
///
/// Each entry is `(field_name, kind_name, is_masked_or_personal)`.
// [spec:pgorm:req:n-plus-one.tree.bindings]
pub fn validate_lateral_json_columns(columns: &[(String, String, bool)]) -> Result<(), Failure> {
    const LOSSLESS: &[&str] = &[
        "bool",
        "i8",
        "i16",
        "i32",
        "i64",
        "u32",
        "f32",
        "f64",
        "text",
        "varchar",
        "decimal",
        "uuid",
        "json",
        "date",
        "time",
        "datetime",
        "datetime_utc",
        "timestamptz",
        "ipnetwork",
        "interval",
    ];
    for (field, kind, masked) in columns {
        if *masked {
            return Err(Failure::Construction(format!(
                "lateral_json refuses masked, redacted, or personal-data column {field:?}: use the default \"batched\" strategy instead"
            )));
        }
        let base = kind.strip_suffix("[]").unwrap_or(kind.as_str());
        if !LOSSLESS.contains(&base) {
            return Err(Failure::Construction(format!(
                "lateral_json refuses column {field:?} of kind {kind:?} because JSONB cannot represent it losslessly: use the default \"batched\" strategy instead"
            )));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn linked_alias_and_attach_attr_validation() {
        assert_eq!(
            linked_hop_aliases(3),
            Ok(vec!["r0".to_owned(), "r1".to_owned(), "r2".to_owned()])
        );
        assert!(matches!(
            linked_hop_aliases(0),
            Err(Failure::Construction(_))
        ));
        assert_eq!(validate_attach_attribute("posts"), Ok("posts"));
        assert!(matches!(
            validate_attach_attribute(""),
            Err(Failure::Construction(_))
        ));
        assert!(matches!(
            validate_attach_attribute("bad\0name"),
            Err(Failure::Construction(_))
        ));
    }

    #[test]
    fn per_parent_slice_validation() {
        assert_eq!(
            validate_per_parent_slice(Some(0), Some(2), false, true, Dialect::Python),
            Ok((Some(0), Some(2)))
        );
        assert!(matches!(
            validate_per_parent_slice(Some(-1), None, false, true, Dialect::JavaScript),
            Err(Failure::Construction(msg)) if msg.contains("limitPerParent")
        ));
        assert!(matches!(
            validate_per_parent_slice(None, Some(-5), false, true, Dialect::Python),
            Err(Failure::Construction(msg)) if msg.contains("offset_per_parent")
        ));
        assert!(matches!(
            validate_per_parent_slice(Some(2), None, true, true, Dialect::Python),
            Err(Failure::Construction(_))
        ));
        assert!(matches!(
            validate_per_parent_slice(Some(2), None, false, false, Dialect::JavaScript),
            Err(Failure::Construction(_))
        ));
    }

    #[test]
    fn tree_strategy_and_lateral_json_validation() {
        assert_eq!(
            parse_tree_strategy("batched", Dialect::Python),
            Ok("batched")
        );
        assert_eq!(
            parse_tree_strategy("lateral_json", Dialect::JavaScript),
            Ok("lateral_json")
        );
        assert!(matches!(
            parse_tree_strategy("join", Dialect::Python),
            Err(Failure::Construction(_))
        ));

        assert!(
            validate_lateral_json_columns(&[
                ("id".to_owned(), "i32".to_owned(), false),
                ("title".to_owned(), "text".to_owned(), false),
            ])
            .is_ok()
        );
        assert!(matches!(
            validate_lateral_json_columns(&[("blob".to_owned(), "bytes".to_owned(), false)]),
            Err(Failure::Construction(_))
        ));
        assert!(matches!(
            validate_lateral_json_columns(&[("email".to_owned(), "text".to_owned(), true)]),
            Err(Failure::Construction(_))
        ));
    }
}
