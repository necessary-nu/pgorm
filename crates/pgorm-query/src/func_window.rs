//! PostgreSQL 19's five value-extracting window functions (`lag`, `lead`,
//! `first_value`, `last_value`, `nth_value`), which alone accept
//! `IGNORE NULLS` and `RESPECT NULLS` before `OVER`.

use crate::{Func, Name, SimpleExpr, ValueWindowFunc};

impl Func {
    /// `lag(expr)`, a value-extracting window function accepting
    /// [`ignore_nulls`](ValueWindowFunc::ignore_nulls) and
    /// [`respect_nulls`](ValueWindowFunc::respect_nulls).
    pub fn lag<T>(expr: T) -> ValueWindowFunc
    where
        T: Into<SimpleExpr>,
    {
        ValueWindowFunc::new(Self::named(Name::runtime("lag")).arg(expr))
    }

    /// `lag(expr, offset)`.
    pub fn lag_with_offset<T, O>(expr: T, offset: O) -> ValueWindowFunc
    where
        T: Into<SimpleExpr>,
        O: Into<SimpleExpr>,
    {
        ValueWindowFunc::new(Self::named(Name::runtime("lag")).args([expr.into(), offset.into()]))
    }

    /// `lag(expr, offset, default)`.
    pub fn lag_with_default<T, O, D>(expr: T, offset: O, default: D) -> ValueWindowFunc
    where
        T: Into<SimpleExpr>,
        O: Into<SimpleExpr>,
        D: Into<SimpleExpr>,
    {
        ValueWindowFunc::new(Self::named(Name::runtime("lag")).args([
            expr.into(),
            offset.into(),
            default.into(),
        ]))
    }

    /// `lead(expr)`, a value-extracting window function accepting
    /// [`ignore_nulls`](ValueWindowFunc::ignore_nulls) and
    /// [`respect_nulls`](ValueWindowFunc::respect_nulls).
    pub fn lead<T>(expr: T) -> ValueWindowFunc
    where
        T: Into<SimpleExpr>,
    {
        ValueWindowFunc::new(Self::named(Name::runtime("lead")).arg(expr))
    }

    /// `lead(expr, offset)`.
    pub fn lead_with_offset<T, O>(expr: T, offset: O) -> ValueWindowFunc
    where
        T: Into<SimpleExpr>,
        O: Into<SimpleExpr>,
    {
        ValueWindowFunc::new(Self::named(Name::runtime("lead")).args([expr.into(), offset.into()]))
    }

    /// `lead(expr, offset, default)`.
    pub fn lead_with_default<T, O, D>(expr: T, offset: O, default: D) -> ValueWindowFunc
    where
        T: Into<SimpleExpr>,
        O: Into<SimpleExpr>,
        D: Into<SimpleExpr>,
    {
        ValueWindowFunc::new(Self::named(Name::runtime("lead")).args([
            expr.into(),
            offset.into(),
            default.into(),
        ]))
    }

    /// `first_value(expr)`, a value-extracting window function accepting
    /// [`ignore_nulls`](ValueWindowFunc::ignore_nulls) and
    /// [`respect_nulls`](ValueWindowFunc::respect_nulls).
    pub fn first_value<T>(expr: T) -> ValueWindowFunc
    where
        T: Into<SimpleExpr>,
    {
        ValueWindowFunc::new(Self::named(Name::runtime("first_value")).arg(expr))
    }

    /// `last_value(expr)`, a value-extracting window function accepting
    /// [`ignore_nulls`](ValueWindowFunc::ignore_nulls) and
    /// [`respect_nulls`](ValueWindowFunc::respect_nulls).
    pub fn last_value<T>(expr: T) -> ValueWindowFunc
    where
        T: Into<SimpleExpr>,
    {
        ValueWindowFunc::new(Self::named(Name::runtime("last_value")).arg(expr))
    }

    /// `nth_value(expr, n)`, a value-extracting window function accepting
    /// [`ignore_nulls`](ValueWindowFunc::ignore_nulls) and
    /// [`respect_nulls`](ValueWindowFunc::respect_nulls).
    pub fn nth_value<T, N>(expr: T, n: N) -> ValueWindowFunc
    where
        T: Into<SimpleExpr>,
        N: Into<SimpleExpr>,
    {
        ValueWindowFunc::new(Self::named(Name::runtime("nth_value")).args([expr.into(), n.into()]))
    }
}
