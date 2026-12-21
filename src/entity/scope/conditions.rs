//! Scope condition and insert-fill builders used by `#[derive(Entity)]`.

use std::fmt;
use std::marker::PhantomData;

use pgorm_query::{Condition, Expr, Expression, Name};

use super::{DynScopeContext, Held, Scope, ScopeError, ScopeOn, held_by};
use crate::entity::column_def::{compared_column, compared_value};
use crate::{ActiveModel, ActiveValue, Column, Entity, StaticName, Value};

/// The condition a context's scopes put on a row of `E` read under one name,
/// gathered one scope at a time: what the `Entity` derive's condition writes.
#[doc(hidden)]
pub struct ScopeConditions<'a, E> {
    cx: &'a dyn DynScopeContext,
    table: Name,
    condition: Option<Condition>,
    entity: PhantomData<fn() -> E>,
}

impl<E> fmt::Debug for ScopeConditions<'_, E> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ScopeConditions")
            .field("condition", &self.condition)
            .finish_non_exhaustive()
    }
}

// [spec:pgorm:sem:scope.read]
impl<'a, E: Entity> ScopeConditions<'a, E> {
    /// No condition yet, for rows read under `table`.
    pub fn new(cx: &'a dyn DynScopeContext, table: Name) -> Self {
        Self {
            cx,
            table,
            condition: None,
            entity: PhantomData,
        }
    }

    fn and(mut self, condition: Condition) -> Self {
        self.condition = Some(match self.condition.take() {
            Some(all) => all.add(condition),
            None => Condition::all().add(condition),
        });
        self
    }

    /// `column = value` for the value of `S` the context holds, compared
    /// under the column's casts as [`Column::eq`] compares it.
    pub fn column<S, C>(self, scope: &'static str, column: C) -> Result<Self, ScopeError>
    where
        S: Scope + Into<Value>,
        C: Column,
    {
        match held_by::<S, E>(self.cx, scope)? {
            Held::One(value) => {
                let qualified = compared_column(&column, Expr::col((self.table.clone(), column)));
                let compared = compared_value(&column, Expr::val(value.clone().into()));
                Ok(self.and(Condition::all().add(qualified.eq(compared))))
            }
            Held::Every => Ok(self),
        }
    }

    /// The condition [`ScopeOn::condition`] writes for the value of `S` the
    /// context holds.
    pub fn written<S: ScopeOn<E>>(self, scope: &'static str) -> Result<Self, ScopeError> {
        match held_by::<S, E>(self.cx, scope)? {
            Held::One(value) => {
                let condition = value.condition(self.table.clone());
                Ok(self.and(condition))
            }
            Held::Every => Ok(self),
        }
    }

    /// The condition gathered, `None` where every scope is lifted.
    pub fn finish(self) -> Option<Condition> {
        self.condition
    }
}

/// A row an insert under a context writes, its scope columns filled one scope
/// at a time: what the `Entity` derive's fill writes.
#[doc(hidden)]
pub struct ScopeFill<'a, E: Entity> {
    cx: &'a dyn DynScopeContext,
    row: &'a mut E::ActiveModel,
}

impl<E: Entity> fmt::Debug for ScopeFill<'_, E> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ScopeFill")
            .field("row", &self.row)
            .finish_non_exhaustive()
    }
}

// [spec:pgorm:sem:scope.insert]
impl<'a, E: Entity> ScopeFill<'a, E> {
    /// Nothing filled yet.
    pub fn new(cx: &'a dyn DynScopeContext, row: &'a mut E::ActiveModel) -> Self {
        Self { cx, row }
    }

    /// Set `column` to the value of `S` the context holds where the row
    /// leaves it unset, and refuse a row setting it to another; under every
    /// value of `S`, refuse a row leaving it unset.
    pub fn column<S>(self, scope: &'static str, column: E::Column) -> Result<Self, ScopeError>
    where
        S: Scope + Into<Value>,
    {
        let table = || E::default().table_name().to_owned();
        let name = || column.as_str().to_owned();
        let current = self
            .row
            .get(column)
            .map_err(|error| ScopeError::Refused(error.to_string()))?;
        match (held_by::<S, E>(self.cx, scope)?, current) {
            (Held::One(value), ActiveValue::NotSet) => {
                self.row
                    .set(column, value.clone().into())
                    .map_err(|error| ScopeError::Refused(error.to_string()))?;
            }
            (Held::One(value), ActiveValue::Set(set) | ActiveValue::Unchanged(set)) => {
                if set != value.clone().into() {
                    return Err(ScopeError::Conflict {
                        table: table(),
                        column: name(),
                        scope,
                    });
                }
            }
            (Held::Every, ActiveValue::NotSet) => {
                return Err(ScopeError::Unset {
                    table: table(),
                    column: name(),
                    scope,
                });
            }
            (Held::Every, ActiveValue::Set(_) | ActiveValue::Unchanged(_)) => {}
        }
        Ok(self)
    }

    /// Fill the row through [`ScopeOn::insert`] for the value of `S` the
    /// context holds; under every value of `S`, leave it as it is.
    pub fn written<S: ScopeOn<E>>(self, scope: &'static str) -> Result<Self, ScopeError> {
        match held_by::<S, E>(self.cx, scope)? {
            Held::One(value) => value.insert(self.row)?,
            Held::Every => {}
        }
        Ok(self)
    }
}
