use crate::personal::PurposeAllowed;
use crate::{
    ActiveModel, Column, ConnectionMut, DeleteMany, DeleteOne, Entity, Iterable, SelectModel,
    SelectorRaw, error::*,
};
use pgorm_driver::types::ToSql;
use pgorm_query::{DeleteStatement, Query};

use super::ValueHolder;

// [spec:pgorm:req:read-only.writes]    every delete terminal takes a connection that may write
impl<A, Act: ?Sized> DeleteOne<A, Act>
where
    A: ActiveModel,
{
    /// Execute the delete and report how many rows it removed.
    // [spec:pgorm:sem:exec.crud.delete+1]
    // [spec:pgorm:req:exec.crud.exec-vocabulary+2]
    #[doc(alias = "DeleteResult")]
    pub async fn exec<C>(self, db: &C) -> Result<u64, Error>
    where
        C: ConnectionMut,
    {
        self.refusal()?;
        exec_delete::<A::Entity, _>(self.query, db).await
    }

    /// Execute the delete and return the deleted row as a model, failing with
    /// [`Error::RecordNotFound`] when no row matched.
    // [spec:pgorm:sem:delete-returning.rust]
    // [spec:pgorm:req:personal.purpose]
    pub async fn exec_returning_model<C>(
        mut self,
        db: &C,
    ) -> Result<<A::Entity as Entity>::Model, Error>
    where
        A::Entity: PurposeAllowed<Act>,
        C: ConnectionMut,
    {
        type E<A> = <A as ActiveModel>::Entity;
        type M<A> = <E<A> as Entity>::Model;
        type Col<A> = <E<A> as Entity>::Column;

        let returning = Query::returning()
            .exprs(Col::<A>::iter().map(|c| c.select_as(c.into_returning_expr())));
        self.query.returning(returning);
        self.refusal()?;

        let (stmt, values) = self.query.build();
        SelectorRaw::<SelectModel<M<A>>>::from_statement(&stmt, values)
            .with_masked_columns(crate::redacted::masked_columns::<E<A>>())
            .one(db)
            .await
    }

    /// Execute the delete and return the deleted row as a model, or `None`
    /// when no row matched.
    // [spec:pgorm:sem:delete-returning.rust]
    // [spec:pgorm:req:personal.purpose]
    pub async fn exec_returning_opt<C>(
        mut self,
        db: &C,
    ) -> Result<Option<<A::Entity as Entity>::Model>, Error>
    where
        A::Entity: PurposeAllowed<Act>,
        C: ConnectionMut,
    {
        type E<A> = <A as ActiveModel>::Entity;
        type M<A> = <E<A> as Entity>::Model;
        type Col<A> = <E<A> as Entity>::Column;

        let returning = Query::returning()
            .exprs(Col::<A>::iter().map(|c| c.select_as(c.into_returning_expr())));
        self.query.returning(returning);
        self.refusal()?;

        let (stmt, values) = self.query.build();
        SelectorRaw::<SelectModel<M<A>>>::from_statement(&stmt, values)
            .with_masked_columns(crate::redacted::masked_columns::<E<A>>())
            .one_opt(db)
            .await
    }
}

impl<E, Act: ?Sized> DeleteMany<E, Act>
where
    E: Entity,
{
    /// Execute the delete and report how many rows it removed.
    // [spec:pgorm:sem:exec.crud.delete+1]
    // [spec:pgorm:req:exec.crud.exec-vocabulary+2]
    #[doc(alias = "DeleteResult")]
    pub async fn exec<C>(self, db: &C) -> Result<u64, Error>
    where
        C: ConnectionMut,
    {
        self.refusal()?;
        exec_delete::<E, _>(self.query, db).await
    }

    /// Execute the delete and return every deleted row as a model.
    // [spec:pgorm:sem:delete-returning.rust]
    // [spec:pgorm:req:personal.purpose]
    #[doc(alias = "exec_with_returning")]
    pub async fn exec_returning_models<C>(mut self, db: &C) -> Result<Vec<E::Model>, Error>
    where
        E: PurposeAllowed<Act>,
        C: ConnectionMut,
    {
        let returning = Query::returning()
            .exprs(E::Column::iter().map(|c| c.select_as(c.into_returning_expr())));
        self.query.returning(returning);
        self.refusal()?;

        let (stmt, values) = self.query.build();
        SelectorRaw::<SelectModel<E::Model>>::from_statement(&stmt, values)
            .with_masked_columns(crate::redacted::masked_columns::<E>())
            .all(db)
            .await
    }
}

// [spec:pgorm:sem:exec.crud.delete+1]
async fn exec_delete<E, C>(query: DeleteStatement, db: &C) -> Result<u64, Error>
where
    E: Entity,
    C: ConnectionMut,
{
    let (stmt, values) = query.build();
    let values = values.into_iter().map(ValueHolder).collect::<Vec<_>>();
    let masked = crate::redacted::masked_columns::<E>();
    #[cfg(feature = "turso")]
    let text = &crate::database::ValueSql::new(&stmt, &values);
    #[cfg(not(feature = "turso"))]
    let text = stmt.as_str();
    let stmt = crate::database::ScrubbedSql::new(text, &values, &masked);
    let values = values
        .iter()
        .map(|x| x as _)
        .collect::<Vec<&(dyn ToSql + Sync)>>();

    db.execute(&stmt, &values).await
}
