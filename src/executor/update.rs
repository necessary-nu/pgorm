use crate::personal::PurposeAllowed;
use crate::{
    ActiveModel, Column, ConnectionMut, Entity, IntoActiveModel, Iterable, QueryFilter,
    SelectModel, SelectorRaw, UpdateMany, UpdateOne, error::*,
};
use pgorm_driver::types::ToSql;
use pgorm_query::{Query, UpdateStatement};

use super::ValueHolder;

// [spec:pgorm:req:read-only.writes]    every update terminal takes a connection that may write
impl<A, Act: ?Sized> UpdateOne<A, Act>
where
    A: ActiveModel,
{
    /// Execute the update and return the updated row as a model.
    ///
    /// `UpdateOne` has no bare `exec`: updating a single model by primary key
    /// always reads the row back. Use [`Update::many`](crate::Update::many)
    /// filtered to the key when a rows-affected count is all that is wanted.
    ///
    /// Nothing to set is not an error here: this terminal promises the model,
    /// the statement names one row by its primary key, and so the model can
    /// still be read under the statement's own `WHERE`. The many-row terminals
    /// have no such row to fall back to and report
    /// [`Error::NothingToSet`](crate::Error::NothingToSet) instead.
    // [spec:pgorm:sem:exec.crud.update+8]
    // [spec:pgorm:req:exec.crud.exec-vocabulary+2]
    // [spec:pgorm:req:personal.purpose]
    pub async fn exec_returning_model<C>(
        mut self,
        db: &C,
    ) -> Result<<A::Entity as Entity>::Model, Error>
    where
        <A::Entity as Entity>::Model: IntoActiveModel<A>,
        A::Entity: PurposeAllowed<Act>,
        C: ConnectionMut,
    {
        self.refusal()?;
        type Entity<A> = <A as ActiveModel>::Entity;
        type Model<A> = <Entity<A> as crate::Entity>::Model;
        type Column<A> = <Entity<A> as crate::Entity>::Column;

        if self.query.get_values().is_empty() {
            return find_unchanged_model::<A, C>(self.entity, &self.query, db).await;
        }

        let returning = Query::returning()
            .exprs(Column::<A>::iter().map(|c| c.select_as(c.into_returning_expr())));
        self.query.returning(returning);

        let (stmt, values) = self.query.build();

        let found: Model<A> = SelectorRaw::<SelectModel<Model<A>>>::from_statement(&stmt, values)
            .with_masked_columns(crate::redacted::masked_columns::<Entity<A>>())
            .one(db)
            .await?;

        Ok(found)
    }
}

impl<E, Act: ?Sized> UpdateMany<E, Act>
where
    E: Entity,
{
    /// Execute the update and report how many rows it changed.
    ///
    /// No `RETURNING` clause is emitted. See [`Self::exec_returning_models`] for
    /// the updated rows.
    ///
    /// An update naming no column to set is [`Error::NothingToSet`], not
    /// `Ok(0)`: a zero count is the answer to "how many rows did the `WHERE`
    /// match", and an update that was never sent has no such answer. The case
    /// is easy to reach —
    /// [`UpdateMany::set`](crate::UpdateMany::set) skips `Unchanged` and
    /// `NotSet` fields, so a model read back from the database and handed
    /// straight to `set` contributes nothing.
    // [spec:pgorm:sem:exec.crud.update+8]
    // [spec:pgorm:req:exec.crud.exec-vocabulary+2]
    #[doc(alias = "UpdateResult")]
    pub async fn exec<C>(self, db: &C) -> Result<u64, Error>
    where
        C: ConnectionMut,
    {
        self.refusal()?;
        if self.query.get_values().is_empty() {
            return Err(Error::NothingToSet);
        }
        let (stmt, values) = self.query.build();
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

    /// Execute the update and return every updated row as a model.
    ///
    /// An update naming no column to set is [`Error::NothingToSet`], on the
    /// same terms as [`Self::exec`]: the two terminals of one builder answer
    /// that input identically, so which terminal you reach for cannot change
    /// whether the statement was sent.
    // [spec:pgorm:sem:exec.crud.update+8]
    // [spec:pgorm:req:exec.crud.exec-vocabulary+2]
    // [spec:pgorm:req:personal.purpose]
    #[doc(alias = "exec_with_returning")]
    pub async fn exec_returning_models<C>(mut self, db: &C) -> Result<Vec<E::Model>, Error>
    where
        E: PurposeAllowed<Act>,
        C: ConnectionMut,
    {
        self.refusal()?;
        if self.query.get_values().is_empty() {
            return Err(Error::NothingToSet);
        }

        let returning = Query::returning()
            .exprs(E::Column::iter().map(|c| c.select_as(c.into_returning_expr())));

        self.query.returning(returning);

        let (stmt, values) = self.query.build();

        let models: Vec<E::Model> =
            SelectorRaw::<SelectModel<E::Model>>::from_statement(&stmt, values)
                .with_masked_columns(crate::redacted::masked_columns::<E>())
                .all(db)
                .await?;

        Ok(models)
    }
}

// [spec:pgorm:sem:exec.crud.update+8]
pub(super) async fn find_unchanged_model<A, C>(
    entity: A::Entity,
    query: &UpdateStatement,
    db: &C,
) -> Result<<A::Entity as Entity>::Model, Error>
where
    A: ActiveModel,
    C: ConnectionMut,
{
    let condition = query
        .where_condition()
        .cloned()
        .ok_or(Error::PrimaryKeyNotSet)?;

    crate::Select::<A::Entity>::read(&entity)
        .filter(condition)
        .one(db)
        .await
}
