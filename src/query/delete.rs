use crate::entity::entity_table;
use crate::entity::{hold_statement, hold_statement_as, scope_condition};
use crate::personal::{NoActivity, gate::PurposeCheck};
use crate::{
    ActiveModel, ActiveValue, Column, Entity, Error, IntoActiveModel, Iterable, NoContext,
    PrimaryKeyToColumn, QueryFilter, ScopeContext, ScopeError, ScopedIn, Statement,
    UnscopedFromItem,
};
use core::marker::PhantomData;
use pgorm_query::{DeleteStatement, IntoName, Name};

/// Defines the structure for a delete operation
#[derive(Clone, Debug)]
pub struct Delete;

/// Perform a delete operation on a model
// [spec:pgorm:sem:delete-returning.rust]
pub struct DeleteOne<A, Act: ?Sized = NoActivity>
where
    A: ActiveModel,
{
    pub(crate) query: DeleteStatement,
    pub(crate) model: A,
    /// Purpose-limitation checks collected from the entity under its activity.
    pub(crate) purpose: PurposeCheck,
    pub(crate) activity: PhantomData<fn(&Act)>,
}

impl<A, Act: ?Sized> Clone for DeleteOne<A, Act>
where
    A: ActiveModel + Clone,
{
    fn clone(&self) -> Self {
        Self {
            query: self.query.clone(),
            model: self.model.clone(),
            purpose: self.purpose.clone(),
            activity: PhantomData,
        }
    }
}

impl<A, Act: ?Sized> std::fmt::Debug for DeleteOne<A, Act>
where
    A: ActiveModel + std::fmt::Debug,
{
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DeleteOne")
            .field("query", &self.query)
            .field("model", &self.model)
            .field("purpose", &self.purpose)
            .finish()
    }
}

/// Perform a delete operation on multiple models
// [spec:pgorm:sem:delete-returning.rust]
pub struct DeleteMany<E, Act: ?Sized = NoActivity>
where
    E: Entity,
{
    pub(crate) query: DeleteStatement,
    pub(crate) entity: PhantomData<fn(&Act) -> E>,
    /// What a context that does not hold a scope of `E` was refused with,
    /// held until the statement would run.
    pub(crate) refused: Option<ScopeError>,
    /// Purpose-limitation checks collected from every entity under an activity.
    pub(crate) purpose: PurposeCheck,
}

impl<E: Entity, Act: ?Sized> Clone for DeleteMany<E, Act> {
    fn clone(&self) -> Self {
        Self {
            query: self.query.clone(),
            entity: PhantomData,
            refused: self.refused.clone(),
            purpose: self.purpose.clone(),
        }
    }
}

impl<E: Entity, Act: ?Sized> std::fmt::Debug for DeleteMany<E, Act> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DeleteMany")
            .field("query", &self.query)
            .field("refused", &self.refused)
            .field("purpose", &self.purpose)
            .finish()
    }
}

// [spec:pgorm:sem:query.build.delete+5]
impl Delete {
    /// Delete one Model or ActiveModel
    ///
    /// Fails with [`Error::PrimaryKeyNotSet`] when a primary-key column of
    /// `model` is [`ActiveValue::NotSet`], since there would be nothing to
    /// narrow the statement to a single row.
    ///
    /// Model
    /// ```
    /// use pgorm::{entity::*, query::*, tests_cfg::cake};
    ///
    /// assert_eq!(
    ///     Delete::one(cake::Model {
    ///         id: 1,
    ///         name: "Apple Pie".to_owned(),
    ///     })
    ///     .expect("the primary key is set")
    ///     .as_query()
    ///     .to_string(),
    ///     r#"DELETE FROM "cake" WHERE "cake"."id" = 1"#,
    /// );
    /// ```
    /// ActiveModel
    /// ```
    /// use pgorm::{entity::*, query::*, tests_cfg::cake};
    ///
    /// assert_eq!(
    ///     Delete::one(cake::ActiveModel {
    ///         id: set(1),
    ///         name: set("Apple Pie"),
    ///     })
    ///     .expect("the primary key is set")
    ///     .as_query()
    ///     .to_string(),
    ///     r#"DELETE FROM "cake" WHERE "cake"."id" = 1"#,
    /// );
    /// ```
    ///
    /// ```
    /// use pgorm::{entity::*, error::Error, query::*, tests_cfg::cake};
    ///
    /// assert_eq!(
    ///     Delete::one(cake::ActiveModel {
    ///         id: ActiveValue::not_set(),
    ///         name: set("Apple Pie"),
    ///     })
    ///     .unwrap_err(),
    ///     Error::PrimaryKeyNotSet,
    /// );
    /// ```
    pub fn one<E, A, M>(model: M) -> Result<DeleteOne<A>, Error>
    where
        E: Entity + ScopedIn<NoContext>,
        A: ActiveModel<Entity = E>,
        M: IntoActiveModel<A>,
    {
        Self::one_in(E::default(), model)
    }

    /// [`one`](Delete::one) under the context `cx`: the row is found by its
    /// key and `cx`'s scopes side by side, so a key of a row outside them
    /// deletes nothing.
    // [spec:pgorm:sem:query.build.delete+5]
    // [spec:pgorm:sem:scope.write]
    // [spec:pgorm:req:personal.gated]
    // [spec:pgorm:req:personal.purpose]
    // [spec:pgorm:sem:delete-returning.rust]
    pub fn one_for<Cx, E, A, M>(cx: &Cx, model: M) -> Result<DeleteOne<A, Cx::Activity>, Error>
    where
        Cx: ScopeContext,
        E: Entity + ScopedIn<Cx>,
        A: ActiveModel<Entity = E>,
        M: IntoActiveModel<A>,
    {
        let mut one = Self::one_unscoped::<E, A, M, Cx::Activity>(E::default(), model)?;
        one.purpose.record_entity::<E>(cx, None);
        if let Some(condition) = scope_condition::<E>(cx)? {
            one.query.cond_where(condition);
        }
        Ok(one)
    }

    /// [`one`](Delete::one) from the table `entity` names: the instance's
    /// schema and table rather than [`Default`]'s, for an entity whose names
    /// are computed at run time.
    ///
    /// ```
    /// use pgorm::{entity::*, query::*, tests_cfg::tenant_cake};
    ///
    /// let acme = tenant_cake::Entity { tenant: "acme" };
    /// assert_eq!(
    ///     Delete::one_in(
    ///         acme,
    ///         tenant_cake::ActiveModel {
    ///             id: set(1),
    ///             ..Default::default()
    ///         },
    ///     )
    ///     .expect("the primary key is set")
    ///     .as_query()
    ///     .to_string(),
    ///     r#"DELETE FROM "acme"."cake" WHERE "cake"."id" = 1"#,
    /// );
    /// ```
    // [spec:pgorm:sem:query.build.delete+5]
    pub fn one_in<E, A, M>(entity: E, model: M) -> Result<DeleteOne<A>, Error>
    where
        E: Entity + ScopedIn<NoContext>,
        A: ActiveModel<Entity = E>,
        M: IntoActiveModel<A>,
    {
        Self::one_unscoped(entity, model)
    }

    /// The delete of `model`'s row of the table `entity` names, by its key
    /// alone.
    // [spec:pgorm:sem:query.build.delete+5]
    fn one_unscoped<E, A, M, Act: ?Sized>(entity: E, model: M) -> Result<DeleteOne<A, Act>, Error>
    where
        E: Entity,
        A: ActiveModel<Entity = E>,
        M: IntoActiveModel<A>,
    {
        let myself = DeleteOne {
            query: DeleteStatement::new()
                .from_table(entity_table(&entity))
                .to_owned(),
            model: model.into_active_model(),
            purpose: PurposeCheck::none(),
            activity: PhantomData,
        };
        myself.prepare_filters()
    }

    /// Delete many ActiveModel
    ///
    /// ```
    /// use pgorm::{entity::*, query::*, tests_cfg::fruit};
    ///
    /// assert_eq!(
    ///     Delete::many(fruit::Entity)
    ///         .filter(fruit::Column::Name.contains("Apple"))
    ///         .as_query()
    ///         .to_string(),
    ///     r#"DELETE FROM "fruit" WHERE "fruit"."name" LIKE '%Apple%'"#,
    /// );
    /// ```
    #[doc(alias = "delete_many")]
    pub fn many<E>(entity: E) -> DeleteMany<E>
    where
        E: Entity + ScopedIn<NoContext>,
    {
        Self::many_unscoped(&entity)
    }

    /// [`many`](Delete::many) under the context `cx`: `cx`'s scopes are
    /// ANDed into the `WHERE`, so only rows they hold are deleted.
    // [spec:pgorm:sem:query.build.delete+5]
    // [spec:pgorm:sem:scope.write]
    // [spec:pgorm:req:personal.gated]
    // [spec:pgorm:req:personal.purpose]
    // [spec:pgorm:sem:delete-returning.rust]
    pub fn many_for<Cx, E>(cx: &Cx, entity: E) -> DeleteMany<E, Cx::Activity>
    where
        Cx: ScopeContext,
        E: Entity + ScopedIn<Cx>,
    {
        let mut many = Self::many_unscoped::<E, Cx::Activity>(&entity);
        hold_statement::<E>(cx, &mut many.query, &mut many.refused, &mut many.purpose);
        many
    }

    fn many_unscoped<E, Act: ?Sized>(entity: &E) -> DeleteMany<E, Act>
    where
        E: Entity,
    {
        DeleteMany {
            query: DeleteStatement::new()
                .from_table(entity_table(entity))
                .to_owned(),
            entity: PhantomData,
            refused: None,
            purpose: PurposeCheck::none(),
        }
    }
}

// [spec:pgorm:sem:query.build.delete+5]
impl<A, Act: ?Sized> DeleteOne<A, Act>
where
    A: ActiveModel,
{
    fn prepare_filters(mut self) -> Result<Self, Error> {
        for key in <A::Entity as Entity>::PrimaryKey::iter() {
            let col = key.into_column();
            match self.model.get(col)? {
                ActiveValue::Set(value) | ActiveValue::Unchanged(value) => {
                    self = self.filter(col.eq(value));
                }
                ActiveValue::NotSet => return Err(Error::PrimaryKeyNotSet),
            }
        }
        Ok(self)
    }

    // [spec:pgorm:req:personal.purpose]
    pub(crate) fn refusal(&self) -> Result<(), Error> {
        if !self.purpose.is_empty() {
            let (stmt, _) = self.query.build();
            self.purpose.check_sql(&stmt).map_err(Error::Scope)?;
        }
        Ok(())
    }
}

impl<A, Act: ?Sized> QueryFilter for DeleteOne<A, Act>
where
    A: ActiveModel,
{
    type QueryStatement = DeleteStatement;

    fn query(&mut self) -> &mut DeleteStatement {
        &mut self.query
    }
}

impl<E, Act: ?Sized> QueryFilter for DeleteMany<E, Act>
where
    E: Entity,
{
    type QueryStatement = DeleteStatement;

    fn query(&mut self) -> &mut DeleteStatement {
        &mut self.query
    }
}

impl<A, Act: ?Sized> Statement for DeleteOne<A, Act>
where
    A: ActiveModel,
{
    type QueryStatement = DeleteStatement;

    fn query(&mut self) -> &mut DeleteStatement {
        &mut self.query
    }

    fn as_query(&self) -> &DeleteStatement {
        &self.query
    }

    fn into_query(self) -> DeleteStatement {
        self.query
    }
}

impl<E, Act: ?Sized> Statement for DeleteMany<E, Act>
where
    E: Entity,
{
    type QueryStatement = DeleteStatement;

    fn query(&mut self) -> &mut DeleteStatement {
        &mut self.query
    }

    fn as_query(&self) -> &DeleteStatement {
        &self.query
    }

    fn into_query(self) -> DeleteStatement {
        self.query
    }
}

// [spec:pgorm:sem:query.build.delete+5]
impl<E, Act: ?Sized> DeleteMany<E, Act>
where
    E: Entity,
{
    /// What every execution path asks before sending anything: a context
    /// refused for its scopes or gate, and any personal column outside the
    /// activity's categories.
    // [spec:pgorm:req:scope.refusals+1]
    // [spec:pgorm:req:personal.purpose]
    pub(crate) fn refusal(&self) -> Result<(), Error> {
        if let Some(refused) = &self.refused {
            return Err(Error::Scope(refused.clone()));
        }
        if !self.purpose.is_empty() {
            let (stmt, _) = self.query.build();
            self.purpose.check_sql(&stmt).map_err(Error::Scope)?;
        }
        Ok(())
    }

    /// Add a relation to the statement's `USING` clause, so the `QueryFilter`
    /// predicates can read another table's columns.
    ///
    /// `USING` is DELETE's spelling of UPDATE's `FROM`: the join condition
    /// goes in the filter, and calling it repeatedly accumulates a
    /// comma-separated relation list.
    ///
    /// ```
    /// use pgorm::{entity::*, query::*, tests_cfg::{cake, fruit}};
    ///
    /// assert_eq!(
    ///     Delete::many(fruit::Entity)
    ///         .using(cake::Entity)
    ///         .filter(fruit::Column::CakeId.eq_col(cake::Column::Id))
    ///         .filter(cake::Column::Name.eq("Apple Pie"))
    ///         .as_query()
    ///         .to_string(),
    ///     [
    ///         r#"DELETE FROM "fruit" USING "cake""#,
    ///         r#"WHERE "fruit"."cake_id" = "cake"."id" AND "cake"."name" = 'Apple Pie'"#,
    ///     ]
    ///     .join(" "),
    /// );
    /// ```
    ///
    /// A scoped entity is added by [`using_for`](Self::using_for), so naming
    /// one here does not compile.
    // [spec:pgorm:sem:scope.from-using]
    pub fn using<R>(mut self, tbl_ref: R) -> Self
    where
        R: UnscopedFromItem,
    {
        self.query.using(tbl_ref);
        self
    }

    /// [`using`](Self::using) of the entity `entity` under the context `cx`:
    /// its table is added to the `USING` list, under its `Default` name as the
    /// `_for` statement forms read theirs, and `cx`'s scopes on its rows are
    /// ANDed into the `WHERE`, so the delete reads no row of it outside them.
    ///
    /// ```
    /// use pgorm::{entity::*, query::*};
    /// use pgorm::tests_cfg::scoped::{company, note, CompanyAdmin, CompanyId, Member, UserId};
    ///
    /// let admin = CompanyAdmin { company: CompanyId(7), users: Every::new() };
    /// let member = Member { company: CompanyId(7), user: UserId(3) };
    /// assert_eq!(
    ///     Delete::many_for(&admin, note::Entity)
    ///         .using_for(&member, company::Entity)
    ///         .filter(note::Column::CompanyId.eq_col(company::Column::Id))
    ///         .as_query()
    ///         .to_string(),
    ///     [
    ///         r#"DELETE FROM "note" USING "company""#,
    ///         r#"WHERE "note"."company_id" = 7 AND "company"."id" = 7"#,
    ///         r#"AND "note"."company_id" = "company"."id""#,
    ///     ]
    ///     .join(" "),
    /// );
    /// ```
    // [spec:pgorm:sem:scope.from-using]
    // [spec:pgorm:req:personal.gated]
    // [spec:pgorm:req:personal.purpose]
    pub fn using_for<Cx, R>(mut self, cx: &Cx, entity: R) -> Self
    where
        Cx: ScopeContext,
        R: ScopedIn<Cx>,
    {
        self.query.using(entity_table(&entity));
        hold_statement::<R>(cx, &mut self.query, &mut self.refused, &mut self.purpose);
        self
    }

    /// [`using`](Self::using) under the alias `alias`: adds `tbl_ref` to the
    /// `USING` list aliased as `alias`. A scoped entity is added by
    /// [`using_as_for`](Self::using_as_for), so naming one here does not
    /// compile.
    // [spec:pgorm:sem:scope.from-using]
    pub fn using_as<R, A>(mut self, tbl_ref: R, alias: A) -> Self
    where
        R: UnscopedFromItem,
        A: IntoName,
    {
        self.query.using(tbl_ref.into_from_item().alias(alias));
        self
    }

    /// [`using_for`](Self::using_for) under the alias `alias`: adds `entity`'s
    /// table to the `USING` list aliased as `alias`, and ANDs `cx`'s scopes on
    /// its rows, qualified by `alias`, into the `WHERE`.
    ///
    /// ```
    /// use pgorm::{entity::*, query::*, pgorm_query::{Expr, Expression, alias}};
    /// use pgorm::tests_cfg::scoped::{company, note, CompanyAdmin, CompanyId, Member, UserId};
    ///
    /// let admin = CompanyAdmin { company: CompanyId(7), users: Every::new() };
    /// let member = Member { company: CompanyId(7), user: UserId(3) };
    /// assert_eq!(
    ///     Delete::many_for(&admin, note::Entity)
    ///         .using_as_for(&member, company::Entity, alias("c"))
    ///         .filter(Expr::col((note::Entity, note::Column::CompanyId)).equals((alias("c"), company::Column::Id)))
    ///         .as_query()
    ///         .to_string(),
    ///     [
    ///         r#"DELETE FROM "note" USING "company" AS "c""#,
    ///         r#"WHERE "note"."company_id" = 7 AND "c"."id" = 7"#,
    ///         r#"AND "note"."company_id" = "c"."id""#,
    ///     ]
    ///     .join(" "),
    /// );
    /// ```
    // [spec:pgorm:sem:scope.from-using]
    // [spec:pgorm:req:personal.gated]
    // [spec:pgorm:req:personal.purpose]
    pub fn using_as_for<Cx, R, A>(mut self, cx: &Cx, entity: R, alias: A) -> Self
    where
        Cx: ScopeContext,
        R: ScopedIn<Cx>,
        A: IntoName,
    {
        let alias = alias.into_name();
        self.query
            .using(entity_table(&entity).alias(Name::clone(&alias)));
        hold_statement_as::<R>(
            cx,
            alias,
            &mut self.query,
            &mut self.refused,
            &mut self.purpose,
        );
        self
    }
}

#[cfg(test)]
mod tests {
    use crate::tests_cfg::{cake, fruit};
    use crate::{entity::*, query::*};

    #[test]
    fn delete_1() {
        assert_eq!(
            Delete::one(cake::Model {
                id: 1,
                name: "Apple Pie".to_owned(),
            })
            .expect("the primary key is set")
            .as_query()
            .to_string(),
            r#"DELETE FROM "cake" WHERE "cake"."id" = 1"#,
        );
        assert_eq!(
            Delete::one(cake::ActiveModel {
                id: set(1),
                name: set("Apple Pie"),
            })
            .expect("the primary key is set")
            .as_query()
            .to_string(),
            r#"DELETE FROM "cake" WHERE "cake"."id" = 1"#,
        );
    }

    #[test]
    fn delete_2() {
        assert_eq!(
            Delete::many(fruit::Entity)
                .filter(fruit::Column::Name.contains("Cheese"))
                .as_query()
                .to_string(),
            r#"DELETE FROM "fruit" WHERE "fruit"."name" LIKE '%Cheese%'"#,
        );
    }
}
