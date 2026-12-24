use crate::{
    Condition, ConflictAction, ConflictArbiter, IntoCondition, LockType, OnConflict, SimpleExpr,
};

use super::on_conflict::merge;

/// A `DO SELECT` clause under construction, holding the arbiter it answers for,
/// an optional row lock strength, and an optional filter.
///
/// PostgreSQL 19 requires a `RETURNING` clause whenever an insert uses
/// `ON CONFLICT .. DO SELECT` (`42601`). `ConflictSelect` therefore does not
/// convert into [`OnConflict`] for
/// [`InsertStatement::on_conflict`](crate::InsertStatement::on_conflict):
/// attach it with
/// [`InsertStatement::on_conflict_do_select`](crate::InsertStatement::on_conflict_do_select),
/// which takes the [`ReturningClause`](crate::ReturningClause) alongside it so
/// an insert with `DO SELECT` and no `RETURNING` cannot be constructed:
///
/// ```compile_fail,E0277
/// use pgorm_query::{tests_cfg::*, *};
///
/// Query::insert()
///     .into_table(Glyph::Table)
///     .columns([Glyph::Aspect])
///     .values_panic([1.into()])
///     .on_conflict(OnConflict::column(Glyph::Id).do_select());
/// ```
///
/// Nor can an arbiter-less `DO NOTHING` become a `DO SELECT`:
///
/// ```compile_fail,E0599
/// use pgorm_query::*;
///
/// OnConflict::do_nothing().do_select();
/// ```
///
/// ```
/// use pgorm_query::{tests_cfg::*, *};
///
/// let query = Query::insert()
///     .into_table(Glyph::Table)
///     .columns([Glyph::Aspect, Glyph::Image])
///     .values_panic([2.into(), "a".into()])
///     .on_conflict_do_select(
///         OnConflict::column(Glyph::Id)
///             .do_select()
///             .for_update()
///             .and_where(Expr::col((Glyph::Table, Glyph::Aspect)).gt(0)),
///         Query::returning().all(),
///     )
///     .to_owned();
///
/// assert_eq!(
///     query.to_string(),
///     [
///         r#"INSERT INTO "glyph" ("aspect", "image") VALUES (2, 'a')"#,
///         r#"ON CONFLICT ("id") DO SELECT FOR UPDATE WHERE "glyph"."aspect" > 0"#,
///         r#"RETURNING *"#,
///     ]
///     .join(" ")
/// );
/// ```
#[derive(Debug, Clone, PartialEq)]
pub struct ConflictSelect {
    pub(crate) arbiter: ConflictArbiter,
    pub(crate) lock: Option<LockType>,
    pub(crate) filter: Option<Condition>,
}

impl ConflictSelect {
    pub(crate) fn new(arbiter: ConflictArbiter) -> Self {
        Self {
            arbiter,
            lock: None,
            filter: None,
        }
    }

    /// Set the optional row-level lock strength (`FOR UPDATE`,
    /// `FOR NO KEY UPDATE`, `FOR SHARE`, or `FOR KEY SHARE`).
    ///
    /// PostgreSQL 19 admits no `NOWAIT` or `SKIP LOCKED` here, so this takes
    /// [`LockType`] alone.
    #[must_use]
    pub fn lock(mut self, lock: LockType) -> Self {
        self.lock = Some(lock);
        self
    }

    /// Lock matching conflicting rows with `FOR UPDATE`.
    #[must_use]
    pub fn for_update(self) -> Self {
        self.lock(LockType::Update)
    }

    /// Lock matching conflicting rows with `FOR NO KEY UPDATE`.
    #[must_use]
    pub fn for_no_key_update(self) -> Self {
        self.lock(LockType::NoKeyUpdate)
    }

    /// Lock matching conflicting rows with `FOR SHARE`.
    #[must_use]
    pub fn for_share(self) -> Self {
        self.lock(LockType::Share)
    }

    /// Lock matching conflicting rows with `FOR KEY SHARE`.
    #[must_use]
    pub fn for_key_share(self) -> Self {
        self.lock(LockType::KeyShare)
    }

    /// Restrict which conflicting rows `DO SELECT` returns. The predicate may
    /// read both the target table and `EXCLUDED`.
    #[must_use]
    pub fn and_where(self, other: SimpleExpr) -> Self {
        self.cond_where(other)
    }

    /// Restrict which conflicting rows `DO SELECT` returns when a predicate is
    /// present.
    #[must_use]
    pub fn and_where_option(self, other: Option<SimpleExpr>) -> Self {
        match other {
            Some(other) => self.cond_where(other),
            None => self,
        }
    }

    /// Restrict which conflicting rows `DO SELECT` returns by a condition.
    #[must_use]
    pub fn cond_where<C>(mut self, condition: C) -> Self
    where
        C: IntoCondition,
    {
        self.filter = merge(self.filter, condition.into_condition());
        self
    }

    /// The arbiter this `DO SELECT` answers for.
    pub fn arbiter(&self) -> &ConflictArbiter {
        &self.arbiter
    }

    /// The configured lock strength, if any.
    pub fn lock_type(&self) -> Option<LockType> {
        self.lock
    }

    /// The `WHERE` predicate restricting which conflicting rows are returned,
    /// if any.
    pub fn filter(&self) -> Option<&Condition> {
        self.filter.as_ref()
    }

    pub(crate) fn into_on_conflict(self) -> OnConflict {
        OnConflict::Targeted {
            arbiter: self.arbiter,
            action: ConflictAction::Select {
                lock: self.lock,
                filter: self.filter,
            },
        }
    }
}
