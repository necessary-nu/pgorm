//! A call of one of the layer's functions: one statement that compares the
//! catalog's `layer` digest with the inventory's and calls the function
//! only where they agree, so a program and a database meaning different
//! declarations never claim to have exported or erased anything.
//!
//! ```text
//! SELECT l."digest", CASE WHEN l."digest" = $1 THEN "<layer>"."<function>"($2, ..) END
//!   FROM (SELECT (SELECT d."digest" FROM "<layer>"."layer" AS d) AS "digest") AS l
//! ```
//!
//! The function's arguments follow its signature: the subject's
//! identifier, each scope of the context in the order of their names and
//! `every` where the context holds any, then the key where one is given.

use pgorm_query::Value;

use super::super::super::{Erase, PersonalError};
use super::super::Inventory;
use super::super::calls::PseudonymKey;
use super::model::{Model, Scope as ModelScope, Table};
use super::scope::disposal_pseudonymised;
use super::sql::qualified;
use super::sweep::sweep_pseudonymised;
use crate::{DynScopeContext, Error, Held, ScopeError, TableColumn};

/// An extra argument bound to a layer function before the scope parameters.
#[derive(Debug)]
pub(in crate::personal::inventory) enum CallArg {
    Int(i32),
    Text(Option<String>),
    TextArray(Vec<String>),
}

/// A call's statement and the arguments it binds after the digest.
#[derive(Debug)]
pub(in crate::personal::inventory) struct Call {
    pub(in crate::personal::inventory) sql: String,
    pub(in crate::personal::inventory) id: Option<Value>,
    /// Extra arguments bound after `id` and before the context's scopes.
    pub(in crate::personal::inventory) leading: Vec<CallArg>,
    /// Each scope's value, `NULL` for one the call holds every value of.
    pub(in crate::personal::inventory) scopes: Vec<Value>,
    /// The scopes the call holds every value of, by their parameters'
    /// names: `None` where the layer takes no scope or the function takes no
    /// `every`.
    pub(in crate::personal::inventory) every: Option<Vec<String>>,
    /// Trailing optional arguments after `every`, such as `statement` and `by`.
    pub(in crate::personal::inventory) trailing: Vec<Value>,
    /// The pseudonymisation key as a redacted `bytea` [`Value`], printed
    /// `<redacted>`.
    // [spec:pgorm:req:personal.mask-values]
    pub(in crate::personal::inventory) key: Option<Value>,
}

impl<R, Cx> Inventory<R, Cx> {
    /// The call of `<verb>_<subject>` for the person `id` identifies under
    /// `cx`, with `leading` bound between `id` and the context's scopes,
    /// passing each scope of the inventory's context as `cx` holds it: its
    /// value, or `NULL` and its name in `every`.
    // [spec:pgorm:req:personal.calls-for]
    // [spec:pgorm:sem:personal.scoped-functions]
    pub(in crate::personal::inventory) fn call(
        &self,
        function: &str,
        id: Value,
        leading: Vec<CallArg>,
        cx: &dyn DynScopeContext,
        key: Option<&PseudonymKey>,
    ) -> Result<Call, Error> {
        self.call_with(function, id, leading, cx, Vec::new(), key)
    }

    /// The call of `function` for the person `id` identifies, binding
    /// `leading` arguments before the context's scopes and `trailing`
    /// arguments after `every`.
    // [spec:pgorm:req:personal.calls-for]
    // [spec:pgorm:sem:personal.scoped-functions]
    pub(in crate::personal::inventory) fn call_with(
        &self,
        function: &str,
        id: Value,
        leading: Vec<CallArg>,
        cx: &dyn DynScopeContext,
        trailing: Vec<Value>,
        key: Option<&PseudonymKey>,
    ) -> Result<Call, Error> {
        let model = Model::of(self);
        let mut scopes = Vec::with_capacity(model.scopes.len());
        let mut every = Vec::new();
        for scope in &model.scopes {
            bind_scope_arg(
                scope,
                cx,
                model.layer,
                function,
                None,
                &mut scopes,
                Some(&mut every),
            )?;
        }
        let mut arguments = 1 + leading.len() + scopes.len() + trailing.len();
        if !model.scopes.is_empty() {
            arguments += 1;
        }
        if key.is_some() {
            arguments += 1;
        }
        let placeholders: Vec<String> = (2..arguments + 2).map(|n| format!("${n}")).collect();
        let sql = format!(
            "SELECT l.\"digest\", CASE WHEN l.\"digest\" = $1 THEN {}({}) END FROM (SELECT (SELECT \
             d.\"digest\" FROM {} AS d) AS \"digest\") AS l",
            qualified(model.layer, function),
            placeholders.join(", "),
            qualified(model.layer, "layer"),
        );
        Ok(Call {
            sql,
            id: Some(id),
            leading,
            scopes,
            every: (!model.scopes.is_empty()).then_some(every),
            trailing,
            key: key.map(Value::from),
        })
    }

    /// The call of `export_scope` or `dispose_scope` under `cx`, refusing an
    /// inventory with no scopes and any context holding a scope under
    /// [`Every`](crate::Every), before anything is sent.
    // [spec:pgorm:req:personal.offboarding]
    pub(in crate::personal::inventory) fn scope_call(
        &self,
        function: &'static str,
        cx: &dyn DynScopeContext,
        key: Option<&PseudonymKey>,
    ) -> Result<Call, Error> {
        let model = Model::of(self);
        if model.scopes.is_empty() {
            return Err(PersonalError::Unscoped { call: function }.into());
        }
        let mut scopes = Vec::with_capacity(model.scopes.len());
        for scope in &model.scopes {
            bind_scope_arg(
                scope,
                cx,
                model.layer,
                function,
                Some(function),
                &mut scopes,
                None,
            )?;
        }
        let mut arguments = scopes.len();
        if key.is_some() {
            arguments += 1;
        }
        let placeholders: Vec<String> = (2..arguments + 2).map(|n| format!("${n}")).collect();
        let sql = format!(
            "SELECT l.\"digest\", CASE WHEN l.\"digest\" = $1 THEN {}({}) END FROM (SELECT (SELECT \
             d.\"digest\" FROM {} AS d) AS \"digest\") AS l",
            qualified(model.layer, function),
            placeholders.join(", "),
            qualified(model.layer, "layer"),
        );
        Ok(Call {
            sql,
            id: None,
            leading: Vec::new(),
            scopes,
            every: None,
            trailing: Vec::new(),
            key: key.map(Value::from),
        })
    }

    /// Refuse a scope disposal given no key when a scoped table that can
    /// keep held rows also holds a pseudonymised category.
    // [spec:pgorm:req:personal.offboarding]
    pub(in crate::personal::inventory) fn refuse_unkeyed_disposal(&self) -> Result<(), Error> {
        let categories = disposal_pseudonymised(&Model::of(self));
        match categories.is_empty() {
            true => Ok(()),
            false => Err(PersonalError::KeyRequired {
                call: "dispose_scope",
                subject: None,
                categories,
            }
            .into()),
        }
    }

    /// The call of `<layer>.sweep` for `batch` rows per table and category:
    /// when `cx` is `None` (plain [`Inventory::sweep`]), passes `every` of
    /// every scope the inventory holds; when `cx` is `Some(cx)`
    /// ([`Inventory::sweep_for`]), passes `cx`'s scope values and `every`
    /// scopes. Refuses `batch == 0` or `batch > i32::MAX` before anything
    /// is sent.
    // [spec:pgorm:sem:personal.sweep]
    pub(in crate::personal::inventory) fn sweep_call(
        &self,
        batch: u32,
        cx: Option<&dyn DynScopeContext>,
        key: Option<&PseudonymKey>,
    ) -> Result<Call, Error> {
        let batch_i32 = i32::try_from(batch)
            .ok()
            .filter(|&n| n > 0)
            .ok_or(PersonalError::InvalidBatch { batch })?;
        let model = Model::of(self);
        let mut scopes = Vec::with_capacity(model.scopes.len());
        let mut every = Vec::new();
        match cx {
            None => {
                for scope in &model.scopes {
                    scopes.push(Value::String(None));
                    every.push(scope.parameter.clone());
                }
            }
            Some(cx) => {
                for scope in &model.scopes {
                    bind_scope_arg(
                        scope,
                        cx,
                        model.layer,
                        "sweep",
                        None,
                        &mut scopes,
                        Some(&mut every),
                    )?;
                }
            }
        }
        let mut arguments = 1 + scopes.len();
        if !model.scopes.is_empty() {
            arguments += 1;
        }
        if key.is_some() {
            arguments += 1;
        }
        let placeholders: Vec<String> = (2..arguments + 2).map(|n| format!("${n}")).collect();
        let sql = format!(
            "SELECT l.\"digest\", CASE WHEN l.\"digest\" = $1 THEN {}({}) END FROM (SELECT (SELECT \
             d.\"digest\" FROM {} AS d) AS \"digest\") AS l",
            qualified(model.layer, "sweep"),
            placeholders.join(", "),
            qualified(model.layer, "layer"),
        );
        Ok(Call {
            sql,
            id: None,
            leading: vec![CallArg::Int(batch_i32)],
            scopes,
            every: (!model.scopes.is_empty()).then_some(every),
            trailing: Vec::new(),
            key: key.map(Value::from),
        })
    }

    /// Refuse a sweep given no key when any timed category (personal or
    /// classified) in the inventory pseudonymises.
    // [spec:pgorm:sem:personal.sweep]
    pub(in crate::personal::inventory) fn refuse_unkeyed_sweep(&self) -> Result<(), Error> {
        let categories = sweep_pseudonymised(&Model::of(self));
        match categories.is_empty() {
            true => Ok(()),
            false => Err(PersonalError::KeyRequired {
                call: "sweep",
                subject: None,
                categories,
            }
            .into()),
        }
    }

    /// The categories of `subject`'s fields that pseudonymise, by name,
    /// each once: an erasure of the subject is given the key where any is.
    // [spec:pgorm:req:personal.erase]
    pub(in crate::personal::inventory) fn pseudonymised(&self, subject: &str) -> Vec<String> {
        let model = Model::of(self);
        let mut names: Vec<String> = model
            .subjects
            .iter()
            .filter(|of| of.def.name() == subject)
            .flat_map(|of| &of.tables)
            .flat_map(|table| &table.fields)
            .filter(|field| matches!(field.category.erase(), Erase::Pseudonymise))
            .map(|field| field.category.name().to_owned())
            .collect();
        names.sort_unstable();
        names.dedup();
        names
    }

    /// The field the column `column` of `schema.table` is read into, its
    /// column's name where the inventory names none: what an export and an
    /// erasure report name a field by beside its column.
    // [spec:pgorm:req:personal.export]
    pub(in crate::personal::inventory) fn field_name(
        &self,
        schema: &str,
        table: &str,
        column: &str,
    ) -> String {
        self.tables
            .iter()
            .find(|shape| {
                let named = Table::of(shape);
                named.schema == schema && named.name == table
            })
            .and_then(|shape| {
                shape
                    .columns
                    .iter()
                    .find(|candidate| candidate.name.to_string() == column)
            })
            .and_then(TableColumn::personal_field)
            .unwrap_or_else(|| column.to_owned())
    }
}

/// Bind one scope argument for `call_with`, `scope_call`, or `sweep_call`,
/// supporting both statically typed Rust scopes and dynamic named scopes.
fn bind_scope_arg(
    scope: &ModelScope,
    cx: &dyn DynScopeContext,
    layer: &str,
    function: &str,
    forbid_every_call: Option<&'static str>,
    scopes: &mut Vec<Value>,
    mut every: Option<&mut Vec<String>>,
) -> Result<(), Error> {
    if let Some(id) = scope.id {
        match cx.dyn_held(id.type_id()) {
            Some(Held::Every) => {
                if let Some(call) = forbid_every_call {
                    return Err(PersonalError::EveryScope {
                        call,
                        scope: id.name(),
                    }
                    .into());
                }
                scopes.push(Value::String(None));
                if let Some(list) = every.as_mut() {
                    list.push(scope.parameter.clone());
                }
                return Ok(());
            }
            Some(Held::One(held)) => {
                let value = scope.value.and_then(|convert| convert(held));
                let Some(value) = value else {
                    let hint = match forbid_every_call.is_none() {
                        true => {
                            format!(": give the call every value of it, `Every<{}>`", scope.name)
                        }
                        false => String::new(),
                    };
                    return Err(ScopeError::Refused(format!(
                        "the inventory's context holds `{}`, which scopes none of its tables, \
                         so `{function}` cannot be given a value of it{hint}",
                        scope.name
                    ))
                    .into());
                };
                scopes.push(value);
                return Ok(());
            }
            None => {}
        }
    }
    if let Some(held) = cx.dyn_held_named(&scope.name) {
        match held {
            Held::Every => {
                if let Some(call) = forbid_every_call {
                    return Err(ScopeError::Refused(format!(
                        "`{call}` acts on one customer's scope, and the context holds `{}` \
                         under `Every`: give it one value of `{}` instead",
                        scope.name, scope.name
                    ))
                    .into());
                }
                scopes.push(Value::String(None));
                if let Some(list) = every.as_mut() {
                    list.push(scope.parameter.clone());
                }
                return Ok(());
            }
            Held::One(val) => {
                scopes.push(val.clone());
                return Ok(());
            }
        }
    }
    match scope.id {
        Some(id) => Err(ScopeError::NotHeld {
            table: format!("{layer}.{function}"),
            scope: id.name(),
        }
        .into()),
        None => Err(ScopeError::Refused(format!(
            "`{layer}.{function}` is scoped by `{}`, which the context does not hold",
            scope.name
        ))
        .into()),
    }
}
