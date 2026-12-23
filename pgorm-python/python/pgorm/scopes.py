"""Scopes, the dialect of Rust's ``Scope``, ``Every`` and ``ScopeContext``:
the program's own types a scoped table's statements are held to, and the
contexts a statement is built under.

A scope is a subclass of ``Scope``, ``class CompanyId(Scope[int])``, named by
its class as Rust names one by its type; an instance holds one value of it
and is a context holding itself. ``Every(UserId)`` holds every value of a
scope, lifted on purpose. A subclass of ``ScopeContext``, a dataclass as a
rule, is a context holding each of its fields, each a scope value or an
``Every``. What a context holds a statement to is pgorm-bindings' to decide;
this module reads a context into the items it decides it from."""

from __future__ import annotations

from collections.abc import Callable, Mapping
import dataclasses
from typing import Any

from . import _native as p
from .personal_decl import Activity


# [spec:pgorm:req:python.scopes]
class Scope[T]:
    """A scope of the program's own, made by subclassing: an instance holds
    one value, ``CompanyId(7)``, and a statement under it is held to the
    rows of that value. A column holds a scope where it is declared
    ``scope=CompanyId``; its kind converts the value, as it converts a
    value written to it."""

    __slots__ = ("value",)
    value: T

    def __init__(self, value: T) -> None:
        if type(self) is Scope:
            raise TypeError("a scope is the program's own subclass: class CompanyId(Scope[int])")
        object.__setattr__(self, "value", value)

    def __setattr__(self, name: str, value: object) -> None:
        raise AttributeError("a scope value cannot be changed")

    def __eq__(self, other: object) -> bool:
        return isinstance(other, Scope) and type(other) is type(self) and other.value == self.value

    def __hash__(self) -> int:
        return hash((type(self), self.value))

    def __repr__(self) -> str:
        return f"{type(self).__name__}({self.value!r})"


def scope_name(scope: object) -> str:
    """The name of the scope ``scope`` is, refused unless it is one."""
    if not isinstance(scope, type) or not issubclass(scope, Scope) or scope is Scope:
        raise TypeError("a scope is a subclass of Scope: class CompanyId(Scope[int])")
    return scope.__name__


# [spec:pgorm:req:python.scopes]
class Every[S: Scope[Any]]:
    """Every value of the scope ``S``, lifted on purpose: a statement under it
    is held to no value of ``S``, and an insert takes the scope's column
    from its row, which must set it."""

    __slots__ = ("scope",)
    scope: type[S]

    def __init__(self, scope: type[S]) -> None:
        scope_name(scope)
        object.__setattr__(self, "scope", scope)

    def __setattr__(self, name: str, value: object) -> None:
        raise AttributeError("an Every cannot be changed")

    def __eq__(self, other: object) -> bool:
        return isinstance(other, Every) and other.scope is self.scope

    def __hash__(self) -> int:
        return hash((Every, self.scope))

    def __repr__(self) -> str:
        return f"Every({self.scope.__name__})"


# [spec:pgorm:req:python.scopes]
class ScopeContext:
    """The base of a context of several scopes, as Rust's
    ``#[derive(ScopeContext)]`` makes a struct one: each field of a subclass,
    a dataclass as a rule, is a scope value or an ``Every``, and a context
    holds each scope once."""

    __slots__ = ()


type Context = Scope[Any] | Every[Any] | ScopeContext | Activity


def _collect_items(
    values: list[object], owner: str
) -> tuple[list[tuple[str, object, bool]], list[p._ActivityDef]]:
    held_scopes: list[tuple[str, object, bool]] = []
    activities: list[p._ActivityDef] = []
    for value in values:
        if isinstance(value, Scope):
            held_scopes.append((type(value).__name__, value.value, False))
        elif isinstance(value, Every):
            held_scopes.append((value.scope.__name__, None, True))
        elif isinstance(value, Activity):
            activities.append(value._native)
        else:
            raise TypeError(
                f"{owner}'s field is a scope value, an Every or an Activity, "
                f"not {type(value).__name__}"
            )
    return held_scopes, activities


def _extract_context(
    cx: object,
) -> tuple[str, list[tuple[str, object, bool]], list[p._ActivityDef]]:
    if isinstance(cx, Activity):
        return cx.name, [], [cx._native]
    if isinstance(cx, (Scope, Every)):
        label = type(cx).__name__ if isinstance(cx, Scope) else repr(cx)
        scopes, activities = _collect_items([cx], label)
        return label, scopes, activities
    if isinstance(cx, ScopeContext):
        label = type(cx).__name__
        if dataclasses.is_dataclass(cx):
            values = [getattr(cx, field.name) for field in dataclasses.fields(cx)]
        else:
            values = list(vars(cx).values())
        scopes, activities = _collect_items(values, label)
        return label, scopes, activities
    raise TypeError("a context is a scope value, an Every, an Activity or a ScopeContext")


def held(cx: object) -> p._ScopeContext:
    """``cx`` as the native context a statement is built under: what it holds
    of each scope, its optional processing activity, and its class's name,
    which a refusal names it by."""
    label, scopes, activities = _extract_context(cx)
    return p._ScopeContext(label, scopes, activities)


def held_converted(
    cx: object,
    converters: Mapping[str, Callable[[Any], p.Value]],
) -> p._ScopeContext:
    """``cx`` validated as a context, with each scope value named in
    ``converters`` converted to a ``p.Value`` (omitting extra scopes not
    declared by the target)."""
    label, scopes, activities = _extract_context(cx)
    # Validate duplicates and activities on the full context first.
    p._ScopeContext(label, scopes, activities)
    converted: list[tuple[str, object, bool]] = []
    for name, value, every in scopes:
        if every:
            converted.append((name, None, True))
        elif name in converters:
            converted.append((name, converters[name](value), False))
    return p._ScopeContext(label, converted, activities)
