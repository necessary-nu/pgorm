//! How an expression is written as an operand of a comparison: a column
//! whose domain is over an enum cast to the enum, and a literal or bound value
//! compared with an entity column cast as that column's `Column` casts a
//! compared value.

use std::borrow::Cow;

use pgorm_query::TypeName;

use super::adapter::{self, BinOp, Piece, PlExpr, UnOp};
use super::expr::{Expr, branded};
use super::sources::{pinned_cast, typed_cast};

/// What an expression is as the value side of a comparison, which decides
/// whether a column's `values_as` cast applies to it.
// [spec:pgorm:sem:entity.traits.column.enum-cast+19]
#[derive(Debug, Clone)]
pub(super) enum Operand {
    /// An expression the pipeline writes as it is: a column, a name, an
    /// operator's result, `null`.
    Written,
    /// A Rust literal, inlined, which a cast reads as the literal it is.
    Literal,
    /// A bound placeholder, with the type its value binds as where one is
    /// named (`Value::source_type_name`): the server infers a cast operand's
    /// type from the cast's target, so the placeholder is pinned to its own,
    /// as `sql.render.cast-param-type` pins a statement's.
    Bound(Option<Cow<'static, str>>),
    /// A bound built-in range or multirange, or an array of either, with the
    /// type it binds as. Cast to a column's type it goes through its text,
    /// the one form every range type and its array read: PostgreSQL has no
    /// cast from a built-in range, nor its array, to a range type a schema
    /// created (`42846`), so `Expression::as_range` writes the value as its text,
    /// and the pipeline, which mints the placeholder before the comparison
    /// that casts it, has the server write it.
    // [spec:pgorm:def:sql.value.created-range+11]
    BoundRange(Cow<'static, str>),
}

pub(super) fn operand<'brand>(node: PlExpr, operand: Operand) -> Expr<'brand> {
    Expr {
        operand,
        ..branded(node)
    }
}

impl Expr<'_> {
    /// The node an operand of a comparison or an extremum is written as: cast
    /// to the enum when it is a column whose domain is over one, PostgreSQL
    /// resolving no operator or aggregate for the domain itself.
    // [spec:pgorm:sem:entity.traits.column.enum-cast+19]
    pub(super) fn compared(self) -> PlExpr {
        match &self.compares_as {
            Some(enum_type) => typed_cast(self.node, enum_type),
            None => self.node,
        }
    }

    /// The node this is written as when compared with a column whose values
    /// are cast to `values_as`: a literal or a bound placeholder cast to it,
    /// as the column's `Column` writes a compared value, and anything
    /// else as [`compared`](Self::compared) writes it.
    // [spec:pgorm:sem:entity.traits.column.enum-cast+19]
    pub(super) fn compared_with(self, values_as: Option<&TypeName>) -> PlExpr {
        match (self.operand, values_as) {
            (Operand::Literal, Some(cast)) => typed_cast(self.node, cast),
            (Operand::Bound(pin), Some(cast)) => pinned_cast(self.node, pin.as_deref(), cast),
            (Operand::BoundRange(pin), Some(cast)) => {
                pinned_cast(self.node, Some(&format!("{pin}::text")), cast)
            }
            (operand, _) => Expr { operand, ..self }.compared(),
        }
    }
}

/// A binary operator's application. Each side that is a column whose domain
/// is over an enum is cast to the enum ([`Expr::compared`]): the comparisons
/// and `coalesce` need it, and no other operator applies to an enum at all. A
/// comparison or `coalesce` also casts a literal or bound value on either
/// side as the entity column on the other casts a value compared with it
/// ([`Expr::compared_with`]); arithmetic and logic keep their operands as they
/// are, `money * 2` being an operator of its own that `money * money` is not.
// [spec:pgorm:sem:entity.traits.column.enum-cast+19]
pub(super) fn bin<'brand>(lhs: Expr<'brand>, op: BinOp, rhs: Expr<'brand>) -> Expr<'brand> {
    let mut subqueries = lhs.subqueries.clone();
    subqueries.extend(rhs.subqueries.iter().cloned());
    let (lhs_values, rhs_values) = match op {
        BinOp::Eq
        | BinOp::Ne
        | BinOp::Gt
        | BinOp::Gte
        | BinOp::Lt
        | BinOp::Lte
        | BinOp::Coalesce => (lhs.values_as.clone(), rhs.values_as.clone()),
        _ => (None, None),
    };
    let mut out = branded(adapter::binary(
        lhs.compared_with(rhs_values.as_ref()),
        op,
        rhs.compared_with(lhs_values.as_ref()),
    ));
    out.subqueries = subqueries;
    out
}

/// Build `(lhs = ANY(rhs))` or `(lhs <> ALL(rhs))` with enum/domain array casts
/// when `lhs` carries `compares_as` / `values_as`.
// [spec:pgorm:req:pipeline-ext.eq-any]
pub(super) fn quantified_array_cmp<'brand>(
    lhs: Expr<'brand>,
    rhs: Expr<'brand>,
    op: &str,
) -> Expr<'brand> {
    let mut subqueries = lhs.subqueries.clone();
    subqueries.extend(rhs.subqueries.iter().cloned());
    let values_as = lhs.values_as.clone();
    let lhs_node = lhs.compared();
    let rhs_node = match (&rhs.operand, values_as) {
        (Operand::Bound(pin), Some(cast)) => {
            let pin = pin.as_deref().map(|p| format!("::{p}")).unwrap_or_default();
            adapter::assembled(
                vec![
                    Piece::Text("CAST(".to_owned()),
                    Piece::Node(rhs.node),
                    Piece::Text(format!("{pin} AS {}[])", cast.to_sql_string())),
                ],
                None,
            )
        }
        (Operand::BoundRange(pin), Some(cast)) => adapter::assembled(
            vec![
                Piece::Text("CAST(".to_owned()),
                Piece::Node(rhs.node),
                Piece::Text(format!("::{pin}::text AS {}[])", cast.to_sql_string())),
            ],
            None,
        ),
        _ => rhs.node,
    };
    let mut out = branded(adapter::assembled(
        vec![
            Piece::Text("(".to_owned()),
            Piece::Node(lhs_node),
            Piece::Text(op.to_owned()),
            Piece::Node(rhs_node),
            Piece::Text("))".to_owned()),
        ],
        None,
    ));
    out.subqueries = subqueries;
    out
}

impl<'brand, R: Into<Expr<'brand>>> std::ops::Add<R> for Expr<'brand> {
    type Output = Expr<'brand>;
    fn add(self, rhs: R) -> Expr<'brand> {
        bin(self, BinOp::Add, rhs.into())
    }
}

impl<'brand, R: Into<Expr<'brand>>> std::ops::Sub<R> for Expr<'brand> {
    type Output = Expr<'brand>;
    fn sub(self, rhs: R) -> Expr<'brand> {
        bin(self, BinOp::Sub, rhs.into())
    }
}

impl<'brand, R: Into<Expr<'brand>>> std::ops::Mul<R> for Expr<'brand> {
    type Output = Expr<'brand>;
    fn mul(self, rhs: R) -> Expr<'brand> {
        bin(self, BinOp::Mul, rhs.into())
    }
}

impl<'brand, R: Into<Expr<'brand>>> std::ops::Div<R> for Expr<'brand> {
    type Output = Expr<'brand>;
    fn div(self, rhs: R) -> Expr<'brand> {
        bin(self, BinOp::DivFloat, rhs.into())
    }
}

impl<'brand, R: Into<Expr<'brand>>> std::ops::Rem<R> for Expr<'brand> {
    type Output = Expr<'brand>;
    fn rem(self, rhs: R) -> Expr<'brand> {
        bin(self, BinOp::Mod, rhs.into())
    }
}

impl<'brand> std::ops::Neg for Expr<'brand> {
    type Output = Expr<'brand>;
    fn neg(self) -> Expr<'brand> {
        let subqueries = self.subqueries;
        let mut out = branded(adapter::unary(UnOp::Neg, self.node));
        out.subqueries = subqueries;
        out
    }
}

impl<'brand> std::ops::Not for Expr<'brand> {
    type Output = Expr<'brand>;
    fn not(self) -> Expr<'brand> {
        let subqueries = self.subqueries;
        let mut out = branded(adapter::unary(UnOp::Not, self.node));
        out.subqueries = subqueries;
        out
    }
}
