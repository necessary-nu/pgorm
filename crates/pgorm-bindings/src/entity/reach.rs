//! How a registration reaches its entity's statements: through the `_in`
//! forms of the instance it registered, or, for an entity registered by its
//! type, through the `_for` forms under a [`Scoping`], so a scoped entity's
//! statements carry its scopes as Rust's do.

use std::{fmt, sync::Arc};

use futures_util::future::BoxFuture;
use pgorm::personal::{DynamicActivity, NoActivity};
use pgorm::{
    ActiveModel, ActiveModelBehavior, Entity, Error, Insert, IntoActiveModel, NoContext, ScopedIn,
    Update, UpdateMany, pipeline,
};

use super::{
    Assignment, EntityInfo, Insertion, Insertions, Select, VersionWrite, Versions, Write,
    active::{concrete, model_of},
    adapter::{SelectAdapter, column},
};
use crate::{Database, Failure, scope::Scoping};

/// What an ActiveModel's write gave: the model written, or a delete's count.
pub(crate) enum Wrote<M> {
    /// The model an insert or update wrote.
    Model(M),
    /// How many rows a delete removed.
    Count(u64),
}

/// The statements of one registration's entity `E`, each built as the
/// registration reaches it.
// [spec:pgorm:req:bindings.scopes-registered]
// [spec:pgorm:req:bindings.personal-gates]
pub(crate) trait Reach<E: Entity>: fmt::Debug + Send + Sync + 'static {
    /// The entity value whose names the registration's schema reads.
    fn entity(&self) -> E;
    fn select(&self, cx: &Scoping, info: &Arc<EntityInfo>) -> Select;
    fn write_insert<'a>(
        &'a self,
        cx: &'a Scoping,
        db: Database<'a>,
        insertion: Insertion,
        info: &'a Arc<EntityInfo>,
    ) -> BoxFuture<'a, Result<Insertions, Error>>;
    fn write_versions<'a>(
        &'a self,
        cx: &'a Scoping,
        db: Database<'a>,
        write: VersionWrite,
        info: &'a Arc<EntityInfo>,
    ) -> BoxFuture<'a, Result<Vec<Versions>, Error>>;
    /// The pipeline reading the entity's rows: `Pipeline::from_for`, its
    /// scopes and gates a filter stage, or the instance's table.
    fn pipeline(&self, cx: &Scoping) -> pipeline::Pipeline;
    fn join_pipeline(
        &self,
        pipeline: crate::pipeline::BoundPipeline,
        cx: &Scoping,
        side: pipeline::JoinSide,
        plan: &crate::pipeline::Plan,
    ) -> Result<crate::pipeline::BoundPipeline, Failure>;
    /// The entity as another pipeline's source: the instance's table, or a
    /// scoped/gated entity's pipeline embedded, as Rust joins one.
    fn source(&self, cx: &Scoping) -> pipeline::Source;
    /// The ActiveModel's write `write` names through its hooks:
    /// `insert_for`, `update_for` and `delete_for`, or their `_in` forms.
    fn write<'a>(
        &'a self,
        cx: &'a Scoping,
        db: Database<'a>,
        write: Write,
        active: E::ActiveModel,
    ) -> BoxFuture<'a, Result<Wrote<E::Model>, Error>>;
    /// The scope (and gate) `WHERE` condition `cx` puts on `E`'s rows, or
    /// `None` for an unscoped instance or lifted scopes.
    fn scope_condition(&self, cx: &Scoping) -> Option<pgorm::pgorm_query::Condition>;
}

fn change_versions<E>(change: pgorm::Change<E::Model>, info: &Arc<EntityInfo>) -> Versions
where
    E: Entity + Send + Sync + 'static,
    E::Model: IntoActiveModel<E::ActiveModel> + Sync + 'static,
    E::ActiveModel: Send + Sync + 'static,
{
    Versions {
        old: Some(model_of::<E>(change.old, info)),
        new: model_of::<E>(change.new, info),
    }
}

fn upserted_versions<E>(upserted: pgorm::Upserted<E::Model>, info: &Arc<EntityInfo>) -> Versions
where
    E: Entity + Send + Sync + 'static,
    E::Model: IntoActiveModel<E::ActiveModel> + Sync + 'static,
    E::ActiveModel: Send + Sync + 'static,
{
    match upserted {
        pgorm::Upserted::Inserted(model) => Versions {
            old: None,
            new: model_of::<E>(model, info),
        },
        pgorm::Upserted::Updated(change) => change_versions::<E>(change, info),
    }
}

async fn apply_assignments<E, Act>(
    mut update: UpdateMany<E, Act>,
    assignments: Vec<(String, Assignment)>,
    filter: pgorm::pgorm_query::Condition,
    db: &Database<'_>,
    info: &Arc<EntityInfo>,
) -> Result<Vec<Versions>, Error>
where
    Act: ?Sized + Send + Sync + 'static,
    E: Entity + pgorm::personal::PurposeAllowed<Act> + Send + Sync + 'static,
    E::Model: IntoActiveModel<E::ActiveModel> + Sync + 'static,
    E::ActiveModel: Send + Sync + 'static,
{
    use pgorm::{Column, QueryFilter, pgorm_query::Expr};
    for (name, assignment) in assignments {
        let col = column::<E>(info, &name)
            .map_err(|failure| Error::Custom(failure.message().to_owned()))?;
        let expression = match assignment {
            Assignment::Value(value) => col.save_as(Expr::val(value)),
            Assignment::Expr(expression) => expression,
        };
        update = update.col_expr(col, expression);
    }
    let changes = update.filter(filter).exec_returning_changes(db).await?;
    Ok(changes
        .into_iter()
        .map(|change| change_versions::<E>(change, info))
        .collect())
}

/// An instance whose names may be computed at run time, reached through the
/// `_in` forms, which take no context: an unscoped, ungated entity's alone.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Instance<E>(pub(crate) E);

impl<E> Reach<E> for Instance<E>
where
    E: Entity + ScopedIn<NoContext> + Send + Sync + 'static,
    E::Model: IntoActiveModel<E::ActiveModel> + Sync,
    E::ActiveModel: Send + Sync,
{
    fn entity(&self) -> E {
        self.0
    }

    fn select(&self, cx: &Scoping, info: &Arc<EntityInfo>) -> Select {
        let mut query = E::find_in(self.0);
        if cx.activity_def().is_some()
            && let Some(gate) = &info.gate
            && let Ok(Some(cond)) = gate.gate_condition(cx, pgorm::pgorm_query::Name::new(self.0))
        {
            query = pgorm::QueryFilter::filter(query, cond);
        }
        Arc::new(SelectAdapter::<E, NoActivity> {
            query,
            info: info.clone(),
        })
    }

    fn write_insert<'a>(
        &'a self,
        _: &'a Scoping,
        db: Database<'a>,
        insertion: Insertion,
        info: &'a Arc<EntityInfo>,
    ) -> BoxFuture<'a, Result<Insertions, Error>> {
        let entity = self.0;
        Box::pin(async move {
            crate::insert::<E, _, _, _, NoActivity>(
                |model| Insert::one_in(entity, model),
                |models| Insert::many_in(entity, models),
                &db,
                insertion.try_map(concrete::<E>)?,
                |model| model_of::<E>(model, info),
                |row| upserted_versions::<E>(row, info),
            )
            .await
        })
    }

    fn write_versions<'a>(
        &'a self,
        _: &'a Scoping,
        db: Database<'a>,
        write: VersionWrite,
        info: &'a Arc<EntityInfo>,
    ) -> BoxFuture<'a, Result<Vec<Versions>, Error>> {
        let entity = self.0;
        Box::pin(async move {
            match write {
                VersionWrite::Change(active) => {
                    let change = Update::one_in(entity, concrete::<E>(&active)?)?
                        .exec_returning_change(&db)
                        .await?;
                    Ok(vec![change_versions::<E>(change, info)])
                }
                VersionWrite::Changes(assignments, filter) => {
                    apply_assignments::<E, NoActivity>(
                        Update::many(entity),
                        assignments,
                        filter,
                        &db,
                        info,
                    )
                    .await
                }
            }
        })
    }

    fn pipeline(&self, _: &Scoping) -> pipeline::Pipeline {
        pipeline::Pipeline::from(self.0)
    }

    fn join_pipeline(
        &self,
        pipeline: crate::pipeline::BoundPipeline,
        _: &Scoping,
        side: pipeline::JoinSide,
        plan: &crate::pipeline::Plan,
    ) -> Result<crate::pipeline::BoundPipeline, Failure> {
        let mut failed = false;
        let entity = self.0;
        let joined = match pipeline {
            crate::pipeline::BoundPipeline::Unlocked(p) => {
                crate::pipeline::BoundPipeline::Unlocked(
                    p.join_with(side, entity, |binder| plan.lower_one(binder, &mut failed)),
                )
            }
            crate::pipeline::BoundPipeline::Locked(p) => crate::pipeline::BoundPipeline::Locked(
                p.join_with(side, entity, |binder| plan.lower_one(binder, &mut failed)),
            ),
        };
        if failed {
            return Err(Failure::Internal(
                "a pipeline join condition could not be lowered".to_owned(),
            ));
        }
        Ok(joined)
    }

    fn source(&self, _: &Scoping) -> pipeline::Source {
        pipeline::IntoSource::into_source(self.0)
    }

    fn write<'a>(
        &'a self,
        _: &'a Scoping,
        db: Database<'a>,
        write: Write,
        active: E::ActiveModel,
    ) -> BoxFuture<'a, Result<Wrote<E::Model>, Error>> {
        let entity = self.0;
        Box::pin(async move {
            Ok(match write {
                Write::Insert => Wrote::Model(active.insert_in(entity, &db).await?),
                Write::Update => Wrote::Model(active.update_in(entity, &db).await?),
                Write::Delete => Wrote::Count(active.delete_in(entity, &db).await?),
            })
        })
    }

    fn scope_condition(&self, _: &Scoping) -> Option<pgorm::pgorm_query::Condition> {
        None
    }
}

/// An entity registered by its type, its `Default` names read, reached
/// through the `_for` forms under the context its statement was given,
/// which holds no scope and no activity for a statement given none.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Typed;

impl<E> Reach<E> for Typed
where
    E: Entity + ScopedIn<Scoping> + Send + Sync + 'static,
    E::Model: IntoActiveModel<E::ActiveModel> + Sync,
    E::ActiveModel: ActiveModelBehavior + Send + Sync,
{
    fn entity(&self) -> E {
        E::default()
    }

    fn select(&self, cx: &Scoping, info: &Arc<EntityInfo>) -> Select {
        Arc::new(SelectAdapter::<E, DynamicActivity> {
            query: E::find_for(cx),
            info: info.clone(),
        })
    }

    fn write_insert<'a>(
        &'a self,
        cx: &'a Scoping,
        db: Database<'a>,
        insertion: Insertion,
        info: &'a Arc<EntityInfo>,
    ) -> BoxFuture<'a, Result<Insertions, Error>> {
        Box::pin(async move {
            crate::insert::<E, _, _, _, DynamicActivity>(
                |model| Insert::one_for(cx, model),
                |models| Insert::many_for(cx, models),
                &db,
                insertion.try_map(concrete::<E>)?,
                |model| model_of::<E>(model, info),
                |row| upserted_versions::<E>(row, info),
            )
            .await
        })
    }

    fn write_versions<'a>(
        &'a self,
        cx: &'a Scoping,
        db: Database<'a>,
        write: VersionWrite,
        info: &'a Arc<EntityInfo>,
    ) -> BoxFuture<'a, Result<Vec<Versions>, Error>> {
        Box::pin(async move {
            match write {
                VersionWrite::Change(active) => {
                    let change = Update::one_for(cx, concrete::<E>(&active)?)?
                        .exec_returning_change(&db)
                        .await?;
                    Ok(vec![change_versions::<E>(change, info)])
                }
                VersionWrite::Changes(assignments, filter) => {
                    apply_assignments::<E, DynamicActivity>(
                        Update::many_for(cx, E::default()),
                        assignments,
                        filter,
                        &db,
                        info,
                    )
                    .await
                }
            }
        })
    }

    fn pipeline(&self, cx: &Scoping) -> pipeline::Pipeline {
        pipeline::Pipeline::from_for(cx, E::default())
    }

    fn join_pipeline(
        &self,
        pipeline: crate::pipeline::BoundPipeline,
        cx: &Scoping,
        side: pipeline::JoinSide,
        plan: &crate::pipeline::Plan,
    ) -> Result<crate::pipeline::BoundPipeline, Failure> {
        let mut failed = false;
        let joined = match pipeline {
            crate::pipeline::BoundPipeline::Unlocked(p) => {
                crate::pipeline::BoundPipeline::Unlocked(p.join_for_with(
                    cx,
                    side,
                    E::default(),
                    |binder| plan.lower_one(binder, &mut failed),
                ))
            }
            crate::pipeline::BoundPipeline::Locked(p) => crate::pipeline::BoundPipeline::Locked(
                p.join_for_with(cx, side, E::default(), |binder| {
                    plan.lower_one(binder, &mut failed)
                }),
            ),
        };
        if failed {
            return Err(Failure::Internal(
                "a pipeline join condition could not be lowered".to_owned(),
            ));
        }
        Ok(joined)
    }

    fn source(&self, cx: &Scoping) -> pipeline::Source {
        pipeline::IntoSource::into_source(Reach::<E>::pipeline(self, cx))
    }

    fn write<'a>(
        &'a self,
        cx: &'a Scoping,
        db: Database<'a>,
        write: Write,
        active: E::ActiveModel,
    ) -> BoxFuture<'a, Result<Wrote<E::Model>, Error>> {
        Box::pin(async move {
            Ok(match write {
                Write::Insert => Wrote::Model(active.insert_for(cx, &db).await?),
                Write::Update => Wrote::Model(active.update_for(cx, &db).await?),
                Write::Delete => Wrote::Count(active.delete_for(cx, &db).await?),
            })
        })
    }

    fn scope_condition(&self, cx: &Scoping) -> Option<pgorm::pgorm_query::Condition> {
        let update = Update::many_for(cx, E::default());
        pgorm::Statement::as_query(&update)
            .where_condition()
            .cloned()
    }
}
