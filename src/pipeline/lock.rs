//! Row-level locking on [`Pipeline`](super::Pipeline): `FOR UPDATE`,
//! `FOR NO KEY UPDATE`, `FOR SHARE`, and `FOR KEY SHARE`, with optional
//! `NOWAIT` or `SKIP LOCKED`, enforced at compile time via
//! [`Unlocked`](crate::Unlocked) / [`Locked`](crate::Locked).

use std::marker::PhantomData;

use pgorm_query::Values;

use crate::{
    FromQueryResult, Locked, Reads, SelectGetableTuple, SelectModel, SelectorRaw, TryGetableMany,
    Unlocked, Writes, database::Kinded,
};

use super::builder::Pipeline;

/// Row-level lock strength for [`Pipeline::lock_with`].
// [spec:pgorm:req:pipeline-ext.row-locks]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum LockStrength {
    /// `FOR UPDATE`
    Update,
    /// `FOR NO KEY UPDATE`
    NoKeyUpdate,
    /// `FOR SHARE`
    Share,
    /// `FOR KEY SHARE`
    KeyShare,
}

impl LockStrength {
    pub(super) const fn sql(self) -> &'static str {
        match self {
            Self::Update => "FOR UPDATE",
            Self::NoKeyUpdate => "FOR NO KEY UPDATE",
            Self::Share => "FOR SHARE",
            Self::KeyShare => "FOR KEY SHARE",
        }
    }
}

/// Lock wait behavior for [`Pipeline::lock_with`].
// [spec:pgorm:req:pipeline-ext.row-locks]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum LockWait {
    /// Wait until conflicting row locks release (PostgreSQL default).
    #[default]
    Wait,
    /// Fail immediately with SQLSTATE `55P03` (`NOWAIT`).
    NoWait,
    /// Skip already-locked rows (`SKIP LOCKED`).
    SkipLocked,
}

impl LockWait {
    pub(super) const fn sql(self) -> &'static str {
        match self {
            Self::Wait => "",
            Self::NoWait => " NOWAIT",
            Self::SkipLocked => " SKIP LOCKED",
        }
    }
}

mod sealed {
    pub trait Sealed {}
    impl Sealed for crate::Unlocked {}
    impl Sealed for crate::Locked {}
}

/// Maps a pipeline's lock type-state (`Unlocked` vs `Locked`) to the
/// [`SelectorRaw`] SQL kind (`Reads` vs `Writes`).
// [spec:pgorm:req:pipeline-ext.row-locks]
pub trait PipelineLock: sealed::Sealed {
    /// `Reads` for [`Unlocked`], `Writes` for [`Locked`].
    type LockSqlKind;

    #[doc(hidden)]
    fn model_selector<M: FromQueryResult>(
        sql: String,
        values: Values,
    ) -> SelectorRaw<SelectModel<M>, Self::LockSqlKind>;

    #[doc(hidden)]
    fn tuple_selector<T: TryGetableMany>(
        sql: String,
        values: Values,
    ) -> SelectorRaw<SelectGetableTuple<T>, Self::LockSqlKind>;
}

impl PipelineLock for Unlocked {
    type LockSqlKind = Reads;

    fn model_selector<M: FromQueryResult>(
        sql: String,
        values: Values,
    ) -> SelectorRaw<SelectModel<M>, Reads> {
        SelectorRaw::<SelectModel<M>>::from_statement(&Kinded::read(sql.as_str()), values)
    }

    fn tuple_selector<T: TryGetableMany>(
        sql: String,
        values: Values,
    ) -> SelectorRaw<SelectGetableTuple<T>, Reads> {
        SelectorRaw::<SelectGetableTuple<T>>::into_tuple(&Kinded::read(sql.as_str()), values)
    }
}

impl PipelineLock for Locked {
    type LockSqlKind = Writes;

    fn model_selector<M: FromQueryResult>(
        sql: String,
        values: Values,
    ) -> SelectorRaw<SelectModel<M>, Writes> {
        SelectorRaw::<SelectModel<M>>::from_statement(&sql, values)
    }

    fn tuple_selector<T: TryGetableMany>(
        sql: String,
        values: Values,
    ) -> SelectorRaw<SelectGetableTuple<T>, Writes> {
        SelectorRaw::<SelectGetableTuple<T>>::into_tuple(&sql, values)
    }
}

impl<L> Pipeline<L> {
    /// Acquire `FOR SHARE` row locks on the selected rows, transitioning to
    /// `Pipeline<Locked>`, which requires `&impl ConnectionMut` at execution.
    // [spec:pgorm:req:pipeline-ext.row-locks]
    pub fn lock_shared(self) -> Pipeline<Locked> {
        self.lock_with(LockStrength::Share, LockWait::Wait)
    }

    /// Acquire `FOR UPDATE` row locks on the selected rows, transitioning to
    /// `Pipeline<Locked>`, which requires `&impl ConnectionMut` at execution.
    ///
    /// A locked pipeline cannot execute on a read-only connection:
    ///
    /// ```compile_fail
    /// use pgorm::{ReadOnlyConnection, pipeline::Pipeline, tests_cfg::cake};
    ///
    /// async fn cannot_lock_on_ro(db: &ReadOnlyConnection) {
    ///     let _ = Pipeline::from(cake::Entity)
    ///         .lock_exclusive()
    ///         .all::<cake::Model, _>(db)
    ///         .await;
    /// }
    /// ```
    // [spec:pgorm:req:pipeline-ext.row-locks]
    pub fn lock_exclusive(self) -> Pipeline<Locked> {
        self.lock_with(LockStrength::Update, LockWait::Wait)
    }

    /// Acquire PostgreSQL row locks with explicit [`LockStrength`] and
    /// [`LockWait`] behavior (`NOWAIT`, `SKIP LOCKED`, or default wait).
    // [spec:pgorm:req:pipeline-ext.row-locks]
    pub fn lock_with(self, strength: LockStrength, wait: LockWait) -> Pipeline<Locked> {
        Pipeline {
            bindings: self.bindings,
            stages: self.stages,
            values: self.values,
            reshaped: self.reshaped,
            deduped: self.deduped,
            columns: self.columns,
            starred: self.starred,
            bare_star_key: self.bare_star_key,
            ranged: self.ranged,
            settled: self.settled,
            ordering: self.ordering,
            combined: self.combined,
            read: self.read,
            refused: self.refused,
            purpose: self.purpose,
            has_distinct_on: self.has_distinct_on,
            distinct_on_owed: self.distinct_on_owed,
            has_loop_stage: self.has_loop_stage,
            deferred_error: self.deferred_error,
            subqueries: self.subqueries,
            lock: Some((strength, wait)),
            lock_forbidden: self.lock_forbidden,
            _lock: PhantomData,
        }
    }
}
