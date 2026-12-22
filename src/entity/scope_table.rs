//! Table-level scope descriptors (`ScopeId`, `TableScope`, `ScopeValue`).

use std::{
    any::{Any, TypeId},
    fmt,
};

use pgorm_query::Value;

use super::scope::{Scope, scope_name};

/// A scope as data: its name, the last segment of its type's path, and its
/// type, by which a context holding it and a table scoped by it are matched.
// [spec:pgorm:def:personal.inventory]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ScopeId {
    name: &'static str,
    type_id: TypeId,
}

impl ScopeId {
    /// The scope `S`.
    pub fn of<S: Scope>() -> Self {
        Self {
            name: scope_name::<S>(),
            type_id: TypeId::of::<S>(),
        }
    }

    /// The name a refusal and the generated layer name it by.
    pub fn name(&self) -> &'static str {
        self.name
    }

    /// The scope's type, which identifies it where its name does not: two
    /// scopes of one name in two modules are two scopes.
    pub fn type_id(&self) -> TypeId {
        self.type_id
    }
}

/// Sentinel type for runtime-named scopes declared by a language binding.
#[derive(Clone, Debug)]
struct DynamicNamedScope;

impl Scope for DynamicNamedScope {}

/// How a table is scoped by one scope: a column holding the scope's value,
/// or a condition written by hand, a [`ScopeOn`](super::ScopeOn), which only
/// pgorm-query can hold a statement to.
// [spec:pgorm:def:personal.inventory]
#[derive(Clone)]
pub struct TableScope {
    scope: ScopeId,
    dynamic_name: Option<String>,
    column: Option<String>,
    value: Option<ScopeValue>,
}

/// How a column scope's value, as a context holds it, becomes the [`Value`]
/// its column holds: `None` where the value is not of the scope.
pub(crate) type ScopeValue = fn(&dyn Any) -> Option<Value>;

impl fmt::Debug for TableScope {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TableScope")
            .field("scope", &self.scope_name())
            .field("column", &self.column)
            .finish()
    }
}

impl PartialEq for TableScope {
    fn eq(&self, other: &Self) -> bool {
        self.scope == other.scope
            && self.dynamic_name == other.dynamic_name
            && self.column == other.column
    }
}

impl Eq for TableScope {}

impl TableScope {
    /// The table scoped by `S` through `column`, which holds its value.
    pub fn column<S: Scope + Into<Value>>(column: impl Into<String>) -> Self {
        Self {
            scope: ScopeId::of::<S>(),
            dynamic_name: None,
            column: Some(column.into()),
            value: Some(|held| held.downcast_ref::<S>().map(|value| value.clone().into())),
        }
    }

    /// The table scoped by a runtime-named scope (declared in a language
    /// binding) through `column`.
    #[doc(hidden)]
    pub fn named(name: impl Into<String>, column: impl Into<String>) -> Self {
        Self {
            scope: ScopeId::of::<DynamicNamedScope>(),
            dynamic_name: Some(name.into()),
            column: Some(column.into()),
            value: None,
        }
    }

    /// The table scoped by `S` through a condition written by hand.
    pub fn written<S: Scope>() -> Self {
        Self {
            scope: ScopeId::of::<S>(),
            dynamic_name: None,
            column: None,
            value: None,
        }
    }

    /// How a context's value of a column scope becomes the value its
    /// column holds, which an inventory's call and a `via` gate bind.
    // [spec:pgorm:req:personal.calls-for]
    pub(crate) fn value(&self) -> Option<ScopeValue> {
        self.value
    }

    /// The scope the table is held to.
    pub fn scope(&self) -> ScopeId {
        self.scope
    }

    /// The scope's name, whether statically typed or named at run time.
    #[doc(hidden)]
    pub fn scope_name(&self) -> &str {
        self.dynamic_name
            .as_deref()
            .unwrap_or_else(|| self.scope.name())
    }

    /// Whether this table scope was declared by name at run time.
    #[doc(hidden)]
    pub fn is_dynamic(&self) -> bool {
        self.dynamic_name.is_some()
    }

    /// The column holding the scope's value, `None` for a scope written by
    /// hand.
    pub fn column_name(&self) -> Option<&str> {
        self.column.as_deref()
    }
}
