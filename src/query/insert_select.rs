use crate::personal::NoActivity;
use crate::{ActiveModel, Column, Entity, Insert, Iterable, Statement};
use pgorm_query::{ConflictSelect, InsertStatement, Query};

/// An [`Insert`] carrying PostgreSQL 19's `ON CONFLICT .. DO SELECT`.
///
/// Built by [`Insert::on_conflict_do_select`]. Because PostgreSQL requires a
/// `RETURNING` clause whenever `DO SELECT` is used (`42601`), this builder
/// exposes only the `exec_returning_*` terminals (no `exec` without
/// `RETURNING`). On a scoped insert, the context's scope predicate is ANDed
/// into `DO SELECT`'s `WHERE` clause so a conflict cannot return a row outside
/// the caller's scope.
pub struct InsertSelect<A, R, Act: ?Sized = NoActivity>
where
    A: ActiveModel,
{
    pub(crate) insert_struct: Insert<A, R, Act>,
}

impl<A, R, Act: ?Sized> std::fmt::Debug for InsertSelect<A, R, Act>
where
    A: ActiveModel,
{
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("InsertSelect")
            .field("insert_struct", &self.insert_struct)
            .finish()
    }
}

impl<A, R, Act: ?Sized> Insert<A, R, Act>
where
    A: ActiveModel,
{
    /// Handle conflicts with PostgreSQL 19's `ON CONFLICT .. DO SELECT`,
    /// returning the existing conflicting row alongside any newly inserted
    /// rows.
    ///
    /// Returns an [`InsertSelect`] whose execution terminals all emit
    /// `RETURNING` (`exec_returning_pk`, `exec_returning_model`,
    /// `exec_returning_pks`, `exec_returning_models`). On a scoped insert, the
    /// context's scope predicate is ANDed into `DO SELECT`'s `WHERE` clause so
    /// conflicting rows outside the caller's scope are never returned.
    pub fn on_conflict_do_select(mut self, select: ConflictSelect) -> InsertSelect<A, R, Act> {
        let select = match &self.scope_filter {
            Some(scope) => select.cond_where(scope.clone()),
            None => select,
        };
        let returning = Query::returning().exprs(
            <A::Entity as Entity>::Column::iter().map(|c| c.select_as(c.into_returning_expr())),
        );
        self.query.on_conflict_do_select(select, returning);
        InsertSelect {
            insert_struct: self,
        }
    }
}

impl<A, R, Act: ?Sized> Statement for InsertSelect<A, R, Act>
where
    A: ActiveModel,
{
    type QueryStatement = InsertStatement;

    fn query(&mut self) -> &mut InsertStatement {
        &mut self.insert_struct.query
    }

    fn as_query(&self) -> &InsertStatement {
        &self.insert_struct.query
    }

    fn into_query(self) -> InsertStatement {
        self.insert_struct.query
    }
}
