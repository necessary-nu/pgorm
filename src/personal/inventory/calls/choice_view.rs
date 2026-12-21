//! Choice-view methods recording `statement` and `by` alongside subject choices
//! and restrictions.

use super::super::Regimes;
use super::super::choices::ChoiceReport;
use super::{ChoiceView, Identifies, IdentifiesActivity};
use crate::{ConnectionMut, CoveredBy, Error, HoldsNoScope, NoContext, ScopeContext};

impl<R: Regimes, Cx: ScopeContext> ChoiceView<'_, R, Cx> {
    /// [`Inventory::opt_out`](super::super::Inventory::opt_out) recording the
    /// view's `statement` and `by`.
    // [spec:pgorm:req:personal.choices]
    // [spec:pgorm:req:personal.calls-for]
    pub async fn opt_out<C, S, A>(
        &self,
        conn: &C,
        subject: &S,
        activity: A,
    ) -> Result<ChoiceReport, Error>
    where
        C: ConnectionMut,
        S: Identifies + ?Sized,
        A: IdentifiesActivity,
        Cx: HoldsNoScope,
    {
        self.inventory
            .record_choice(
                conn,
                &NoContext,
                subject,
                activity.activity(),
                "opt_out",
                self.statement,
                self.by,
            )
            .await
    }

    /// [`Inventory::opt_in`](super::super::Inventory::opt_in) recording the
    /// view's `statement` and `by`.
    // [spec:pgorm:req:personal.choices]
    // [spec:pgorm:req:personal.calls-for]
    pub async fn opt_in<C, S, A>(
        &self,
        conn: &C,
        subject: &S,
        activity: A,
    ) -> Result<ChoiceReport, Error>
    where
        C: ConnectionMut,
        S: Identifies + ?Sized,
        A: IdentifiesActivity,
        Cx: HoldsNoScope,
    {
        self.inventory
            .record_choice(
                conn,
                &NoContext,
                subject,
                activity.activity(),
                "opt_in",
                self.statement,
                self.by,
            )
            .await
    }

    /// [`Inventory::opt_out_for`](super::super::Inventory::opt_out_for)
    /// recording the view's `statement` and `by`.
    // [spec:pgorm:req:personal.choices]
    // [spec:pgorm:req:personal.calls-for]
    pub async fn opt_out_for<C, X, S, A>(
        &self,
        conn: &C,
        cx: &X,
        subject: &S,
        activity: A,
    ) -> Result<ChoiceReport, Error>
    where
        C: ConnectionMut,
        X: ScopeContext,
        S: Identifies + ?Sized,
        A: IdentifiesActivity,
        Cx: CoveredBy<X>,
    {
        self.inventory
            .record_choice(
                conn,
                cx,
                subject,
                activity.activity(),
                "opt_out",
                self.statement,
                self.by,
            )
            .await
    }

    /// [`Inventory::opt_in_for`](super::super::Inventory::opt_in_for)
    /// recording the view's `statement` and `by`.
    // [spec:pgorm:req:personal.choices]
    // [spec:pgorm:req:personal.calls-for]
    pub async fn opt_in_for<C, X, S, A>(
        &self,
        conn: &C,
        cx: &X,
        subject: &S,
        activity: A,
    ) -> Result<ChoiceReport, Error>
    where
        C: ConnectionMut,
        X: ScopeContext,
        S: Identifies + ?Sized,
        A: IdentifiesActivity,
        Cx: CoveredBy<X>,
    {
        self.inventory
            .record_choice(
                conn,
                cx,
                subject,
                activity.activity(),
                "opt_in",
                self.statement,
                self.by,
            )
            .await
    }

    /// [`Inventory::restrict`](super::super::Inventory::restrict) recording
    /// the view's `statement` and `by`.
    // [spec:pgorm:req:personal.restriction]
    // [spec:pgorm:req:personal.calls-for]
    pub async fn restrict<C, S>(&self, conn: &C, subject: &S) -> Result<ChoiceReport, Error>
    where
        C: ConnectionMut,
        S: Identifies + ?Sized,
        Cx: HoldsNoScope,
    {
        self.inventory
            .record_restriction(
                conn,
                &NoContext,
                subject,
                "restrict",
                self.statement,
                self.by,
            )
            .await
    }

    /// [`Inventory::unrestrict`](super::super::Inventory::unrestrict)
    /// recording the view's `statement` and `by`.
    // [spec:pgorm:req:personal.restriction]
    // [spec:pgorm:req:personal.calls-for]
    pub async fn unrestrict<C, S>(&self, conn: &C, subject: &S) -> Result<ChoiceReport, Error>
    where
        C: ConnectionMut,
        S: Identifies + ?Sized,
        Cx: HoldsNoScope,
    {
        self.inventory
            .record_restriction(
                conn,
                &NoContext,
                subject,
                "unrestrict",
                self.statement,
                self.by,
            )
            .await
    }

    /// [`Inventory::restrict_for`](super::super::Inventory::restrict_for)
    /// recording the view's `statement` and `by`.
    // [spec:pgorm:req:personal.restriction]
    // [spec:pgorm:req:personal.calls-for]
    pub async fn restrict_for<C, X, S>(
        &self,
        conn: &C,
        cx: &X,
        subject: &S,
    ) -> Result<ChoiceReport, Error>
    where
        C: ConnectionMut,
        X: ScopeContext,
        S: Identifies + ?Sized,
        Cx: CoveredBy<X>,
    {
        self.inventory
            .record_restriction(conn, cx, subject, "restrict", self.statement, self.by)
            .await
    }

    /// [`Inventory::unrestrict_for`](super::super::Inventory::unrestrict_for)
    /// recording the view's `statement` and `by`.
    // [spec:pgorm:req:personal.restriction]
    // [spec:pgorm:req:personal.calls-for]
    pub async fn unrestrict_for<C, X, S>(
        &self,
        conn: &C,
        cx: &X,
        subject: &S,
    ) -> Result<ChoiceReport, Error>
    where
        C: ConnectionMut,
        X: ScopeContext,
        S: Identifies + ?Sized,
        Cx: CoveredBy<X>,
    {
        self.inventory
            .record_restriction(conn, cx, subject, "unrestrict", self.statement, self.by)
            .await
    }
}
