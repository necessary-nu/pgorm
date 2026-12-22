//! The reads a registered `Select<E>` and `SelectGraph<E, S>` have beside
//! `all` and `one_opt`: their pages, pgorm's erased paginator; their keyset
//! cursor, pgorm's erased cursor; and their rows decoded by the read's own
//! selector as each arrives.

use std::sync::Arc;

use pgorm::{
    Entity, ErasedCursor, ErasedPages, Error, IntoActiveModel, PagedRead, QueryResult,
    pgorm_query::Name, select_cursor,
};

use super::{
    EntityInfo, Model,
    active::model_of,
    adapter::{SelectAdapter, column},
};
use crate::{Failure, Metrics};

/// A row of a registered read: each source's model, `None` for an absent
/// optional slot.
pub type Row = Vec<Option<Model>>;

/// The decode of one row of a registered read's result into its sources'
/// models, as its selector's `from_raw_query_result` reads it.
pub type Decode = Arc<dyn Fn(QueryResult) -> Result<Row, Error> + Send + Sync>;

/// A registered read's pages: pgorm's erased paginator, and the entities its
/// rows' sources decode as.
#[derive(Debug)]
pub struct Pages {
    /// pgorm's paginator over the read, its type erased.
    pub pages: Box<dyn ErasedPages<Row, Metrics>>,
    /// The entities each row's sources decode as, in source order.
    pub sources: Vec<Arc<EntityInfo>>,
}

/// A column a cursor's boundary value converts through: its entity, and its
/// name there.
#[derive(Clone, Debug)]
pub struct KeyColumn {
    /// The entity the column belongs to.
    pub entity: Arc<EntityInfo>,
    /// The column's name in that entity's table.
    pub column: String,
}

/// A registered read's keyset cursor: pgorm's erased cursor, its order
/// columns, the whole key a `_with` boundary names, and the entities its
/// rows' sources decode as.
#[derive(Debug)]
pub struct Keyset {
    /// pgorm's keyset cursor over the read, its type erased.
    pub cursor: Arc<dyn ErasedCursor<Row, Metrics>>,
    /// The columns the cursor orders by, whose values a boundary gives.
    pub order: Vec<KeyColumn>,
    /// The whole key a `_with` boundary names: the order columns, and the
    /// tiebreak a graph completes them with.
    pub key: Vec<KeyColumn>,
    /// The entities each row's sources decode as, in source order.
    pub sources: Vec<Arc<EntityInfo>>,
}

/// The `Select`'s pages, each item its entity's model, through pgorm's erased
/// paginator.
pub(super) fn pages<E, Act>(select: &SelectAdapter<E, Act>) -> Arc<Pages>
where
    Act: ?Sized + Send + Sync + 'static,
    E: Entity + pgorm::personal::PurposeAllowed<Act> + Send + Sync + 'static,
    E::Model: IntoActiveModel<E::ActiveModel> + Sync + 'static,
    E::ActiveModel: Send + Sync + 'static,
{
    let info = select.info.clone();
    Arc::new(Pages {
        pages: Box::new(PagedRead::new(select.query.clone(), move |value| {
            vec![Some(model_of::<E>(value, &info))]
        })),
        sources: vec![select.info.clone()],
    })
}

/// `Select::cursor_by` over `columns`, pgorm's `select_cursor`: a plain read
/// has no tiebreak, so its whole key is its order columns.
// [spec:pgorm:req:bindings.entity-reads+5]
pub(super) fn cursor<E, Act>(
    select: &SelectAdapter<E, Act>,
    columns: &[String],
) -> Result<Arc<Keyset>, Failure>
where
    Act: ?Sized + Send + Sync + 'static,
    E: Entity + pgorm::personal::PurposeAllowed<Act> + Send + Sync + 'static,
    E::Model: IntoActiveModel<E::ActiveModel> + Sync + 'static,
    E::ActiveModel: Send + Sync + 'static,
{
    let names = columns
        .iter()
        .map(|name| column::<E>(&select.info, name).map(|_| Name::runtime(name)))
        .collect::<Result<Vec<_>, _>>()?;
    let info = select.info.clone();
    let cursor = select_cursor(select.query.clone(), names, move |value| {
        vec![Some(model_of::<E>(value, &info))]
    })
    .map_err(|arity| Failure::Construction(arity.to_string()))?;
    let order: Vec<_> = columns
        .iter()
        .map(|name| KeyColumn {
            entity: select.info.clone(),
            column: name.clone(),
        })
        .collect();
    Ok(Arc::new(Keyset {
        cursor,
        key: order.clone(),
        order,
        sources: vec![select.info.clone()],
    }))
}
