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

use super::super::super::Erase;
use super::super::Inventory;
use super::model::{Model, Table};
use super::sql::qualified;
use crate::{Error, Held, ScopeContext, ScopeError, TableColumn};

/// A call's statement and the arguments it binds after the digest.
pub(in crate::personal::inventory) struct Call<'k> {
    pub(in crate::personal::inventory) sql: String,
    pub(in crate::personal::inventory) id: Value,
    /// Required arguments before the scopes, such as `activity` for a choice.
    pub(in crate::personal::inventory) leading: Vec<Value>,
    /// Each scope's value, `NULL` for one the call holds every value of.
    pub(in crate::personal::inventory) scopes: Vec<Value>,
    /// The scopes the call holds every value of, by their parameters'
    /// names: `None` where the layer takes no scope.
    pub(in crate::personal::inventory) every: Option<Vec<String>>,
    /// Trailing optional arguments after `every`, such as `statement` and `by`.
    pub(in crate::personal::inventory) trailing: Vec<Value>,
    pub(in crate::personal::inventory) key: Option<&'k [u8]>,
}

impl<R, Cx> Inventory<R, Cx> {
    /// The call of `<verb>_<subject>` for the person `id` identifies under
    /// `cx`, which passes each scope of the inventory's context as `cx`
    /// holds it: its value, or `NULL` and its name in `every`.
    // [spec:pgorm:req:personal.calls-for]
    // [spec:pgorm:sem:personal.scoped-functions]
    pub(in crate::personal::inventory) fn call<'k>(
        &self,
        function: &str,
        id: Value,
        cx: &dyn ScopeContext,
        key: Option<&'k [u8]>,
    ) -> Result<Call<'k>, Error> {
        self.call_with(function, id, Vec::new(), cx, Vec::new(), key)
    }

    /// The call of `function` for the person `id` identifies, binding
    /// `leading` arguments before the context's scopes and `trailing`
    /// arguments after `every`.
    // [spec:pgorm:req:personal.calls-for]
    // [spec:pgorm:sem:personal.scoped-functions]
    pub(in crate::personal::inventory) fn call_with<'k>(
        &self,
        function: &str,
        id: Value,
        leading: Vec<Value>,
        cx: &dyn ScopeContext,
        trailing: Vec<Value>,
        key: Option<&'k [u8]>,
    ) -> Result<Call<'k>, Error> {
        let model = Model::of(self);
        let mut scopes = Vec::with_capacity(model.scopes.len());
        let mut every = Vec::new();
        for scope in &model.scopes {
            match cx.held(scope.id.type_id()) {
                Some(Held::Every) => {
                    scopes.push(Value::String(None));
                    every.push(scope.parameter.clone());
                }
                Some(Held::One(held)) => {
                    let value = scope.value.and_then(|value| value(held));
                    let Some(value) = value else {
                        return Err(ScopeError::Refused(format!(
                            "the inventory's context holds `{}`, which scopes none of its tables, \
                             so `{function}` cannot be given a value of it: give the call every \
                             value of it, `Every<{}>`",
                            scope.name, scope.name
                        ))
                        .into());
                    };
                    scopes.push(value);
                }
                None => {
                    return Err(ScopeError::NotHeld {
                        table: format!("{}.{function}", model.layer),
                        scope: scope.name,
                    }
                    .into());
                }
            }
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
            id,
            leading,
            scopes,
            every: (!model.scopes.is_empty()).then_some(every),
            trailing,
            key,
        })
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
