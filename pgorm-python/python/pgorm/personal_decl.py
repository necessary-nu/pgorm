"""Top-level personal and classified data declarations (`pgorm.Subject`,
`pgorm.Classification`, `pgorm.Recipient`, `pgorm.Activity`, `pgorm.Hold`,
`pgorm.PersonalData`, `pgorm.ClassifiedData`, link helpers, and closed choices).
"""

from __future__ import annotations

import enum
import json
import uuid
from collections.abc import Mapping, Sequence
from dataclasses import dataclass
from typing import TYPE_CHECKING, Any, ClassVar, get_args, get_origin

from . import _native as p

if TYPE_CHECKING:
    from . import app as _app
    from . import ccpa as _ccpa
    from . import gdpr as _gdpr
    from .models.model import Model, ModelLike

_SUBJECT_TYPE_KINDS: dict[type[Any], str] = {
    int: "i64",
    uuid.UUID: "uuid",
    str: "text",
    bytes: "bytes",
}


def _subject_type_arg(cls: type[Any]) -> type[Any] | None:
    for base in getattr(cls, "__orig_bases__", ()):
        origin = get_origin(base)
        if origin is Subject or (
            isinstance(origin, type) and issubclass(origin, Subject)
        ):
            args = get_args(base)
            if len(args) == 1 and isinstance(args[0], type):
                return args[0]
    return None


# [spec:pgorm:req:python.personal-data]
# [spec:pgorm:req:bindings.personal-data]
class Subject[T]:
    """A data subject declared by subclassing: ``class EducatorId(Subject[UUID],
    name="educator", label="Educators"): pass``.

    An instance ``EducatorId(id)`` is frozen and equal to another of the same
    class and value.
    """

    __slots__ = ("value",)
    value: T
    _subject_def: ClassVar[p._SubjectDef]
    _subject_kind: ClassVar[str]

    def __init_subclass__(
        cls,
        *,
        name: str | None = None,
        label: str | None = None,
        layer: str | None = None,
        kind: str | None = None,
        **kwargs: Any,
    ) -> None:
        super().__init_subclass__(**kwargs)
        if name is not None and type(name) is not str:
            raise TypeError("a subject's name is a str")
        if label is not None and type(label) is not str:
            raise TypeError("a subject's label is a str")
        if layer is not None and type(layer) is not str:
            raise TypeError("a subject's layer is a str")
        resolved_name = p._renamed(cls.__name__, "snake_case") if name is None else name
        if kind is not None:
            if type(kind) is not str:
                raise TypeError("a subject's kind is a str")
            resolved_kind = kind
        else:
            py_type = _subject_type_arg(cls)
            if py_type is None:
                raise p.ConstructionError(
                    f"the subject `{cls.__name__}` must specify its identifier type, "
                    f"e.g. `class {cls.__name__}(pgorm.Subject[int]): ...`"
                )
            mapped = _SUBJECT_TYPE_KINDS.get(py_type)
            if mapped is None:
                raise p.ConstructionError(
                    f"unsupported subject identifier type `{py_type.__name__}` on `{cls.__name__}`: "
                    "expected int, UUID, str, or bytes (or pass kind=...)"
                )
            resolved_kind = mapped
        cls._subject_def = p._SubjectDef(
            resolved_name, resolved_kind, label=label, layer=layer
        )
        cls._subject_kind = resolved_kind

    def __init__(self, value: T) -> None:
        if type(self) is Subject:
            raise TypeError(
                "a subject is the program's own subclass: class CustomerId(Subject[int])"
            )
        object.__setattr__(self, "value", value)

    def __setattr__(self, name: str, value: object) -> None:
        raise AttributeError("a subject value cannot be changed")

    def __eq__(self, other: object) -> bool:
        return (
            isinstance(other, Subject)
            and type(other) is type(self)
            and other.value == self.value
        )

    def __hash__(self) -> int:
        return hash((type(self), self.value))

    def __repr__(self) -> str:
        return f"{type(self).__name__}({self.value!r})"


def _subject_def_of(subject: object) -> p._SubjectDef:
    if (
        not isinstance(subject, type)
        or not issubclass(subject, Subject)
        or subject is Subject
    ):
        raise TypeError(
            "a subject is a subclass of Subject: class CustomerId(Subject[int])"
        )
    return subject._subject_def


class _ClassificationMeta(enum.EnumType):
    """Metaclass validating a ``Classification`` enum subclass immediately at
    definition time and attaching its native ``_Level`` handles."""

    _classification_def: p._ClassificationDef
    _classification_levels: dict[str, p._Level]

    def __new__(
        mcs,
        cls_name: str,
        bases: tuple[type, ...],
        classdict: Any,
        *,
        name: str | None = None,
        **kwargs: Any,
    ) -> Any:
        cls = super().__new__(mcs, cls_name, bases, classdict, **kwargs)
        if not bases or bases == (enum.Enum,):
            return cls
        if name is not None and type(name) is not str:
            raise TypeError("a classification scheme's name is a str")
        scheme_name = p._renamed(cls_name, "snake_case") if name is None else name
        members = list(cls)  # type: ignore[var-annotated]
        specs: list[tuple[str, str | None]] = []
        for member in members:
            level_name = p._renamed(member.name, "snake_case")
            label = (
                member.value if isinstance(member.value, str) and member.value else None
            )
            specs.append((level_name, label))
        scheme = p._ClassificationDef(scheme_name, specs)
        levels = scheme.levels()
        cls._classification_def = scheme
        cls._classification_levels = {
            member.name: level for member, level in zip(members, levels)
        }
        return cls


# [spec:pgorm:req:python.personal-data]
# [spec:pgorm:req:bindings.personal-data]
class Classification(enum.Enum, metaclass=_ClassificationMeta):
    """A data classification scheme whose enum members are levels in rank order
    (lowest first)."""

    @property
    def _level(self) -> p._Level:
        levels: dict[str, p._Level] = type(self)._classification_levels
        return levels[self.name]


# ---------------------------------------------------------------------------
# Closed choices & value-carrying helpers
# ---------------------------------------------------------------------------


@dataclass(frozen=True, slots=True)
class _Choice:
    _value: str

    def __repr__(self) -> str:
        return f"{type(self).__name__}({self._value!r})"


class RecipientKind(_Choice):
    """Who a recipient is to the program."""

    Processor: RecipientKind
    Controller: RecipientKind
    ThirdParty: RecipientKind


RecipientKind.Processor = RecipientKind("processor")
RecipientKind.Controller = RecipientKind("controller")
RecipientKind.ThirdParty = RecipientKind("third_party")


class Gate(_Choice):
    """Whether a subject's choice gates an activity."""

    OptOut: Gate
    OptIn: Gate
    None_: Gate


Gate.OptOut = Gate("opt_out")
Gate.OptIn = Gate("opt_in")
Gate.None_ = Gate("none")


class WhenRestricted(_Choice):
    """What an activity does when a subject's processing is restricted."""

    Stop: WhenRestricted
    Continue: WhenRestricted


WhenRestricted.Stop = WhenRestricted("stop")
WhenRestricted.Continue = WhenRestricted("continue")


@dataclass(frozen=True, slots=True)
class Source:
    """Where a personal-data category's values come from."""

    _choice: str | None = None
    _third_party: str | None = None

    Subject: ClassVar[Source]
    Derived: ClassVar[Source]

    @staticmethod
    def third_party(name: str) -> Source:
        if type(name) is not str:
            raise TypeError("Source.third_party takes a str naming the third party")
        return Source(_choice=None, _third_party=name)


Source.Subject = Source(_choice="subject", _third_party=None)
Source.Derived = Source(_choice="derived", _third_party=None)


@dataclass(frozen=True, slots=True)
class Retain:
    """How long a category's data is kept."""

    _kind: str
    _native: p._Retain | None = None

    UntilErasure: ClassVar[Retain]
    UntilDeleted: ClassVar[Retain]

    def _to_native(self, *, personal: bool) -> p._Retain:
        if self._native is not None:
            return self._native
        if self._kind == "until_erasure":
            return p._Retain.choice("until_erasure", True)
        if self._kind == "until_deleted":
            return p._Retain.choice("until_deleted", False)
        return p._Retain.choice(self._kind, personal)


Retain.UntilErasure = Retain(_kind="until_erasure", _native=None)
Retain.UntilDeleted = Retain(_kind="until_deleted", _native=None)


# [spec:pgorm:req:python.personal-data]
def retain_for(
    *,
    days: int | None = None,
    months: int | None = None,
    years: int | None = None,
    from_: str | None = None,
) -> Retain:
    """Keep a category's data for a timed period counted from a clock column."""
    for label, val in (("days", days), ("months", months), ("years", years)):
        if val is not None and type(val) is not int:
            raise TypeError(f"{label} must be an int")
        if val is not None and val < 0:
            raise p.ConstructionError(
                "a period is `days(n)`, `months(n)` or `years(n)` with `n` positive"
            )
    if from_ is not None and type(from_) is not str:
        raise TypeError("from_ must be a str")
    return Retain(
        _kind="for",
        _native=p._Retain.for_period(
            days=days, months=months, years=years, from_=from_
        ),
    )


@dataclass(frozen=True, slots=True)
class Erase:
    """What erasing a category's data does."""

    _native: p._Erase

    Null: ClassVar[Erase]
    Pseudonymise: ClassVar[Erase]
    DeleteRow: ClassVar[Erase]


Erase.Null = Erase(p._Erase.choice("null"))
Erase.Pseudonymise = Erase(p._Erase.choice("pseudonymise"))
Erase.DeleteRow = Erase(p._Erase.choice("delete_row"))


# [spec:pgorm:req:python.personal-data]
def replace(value: Any) -> Erase:
    """Erase a column by replacing its value with a literal."""
    return Erase(p._Erase.replace(value))


# ---------------------------------------------------------------------------
# Column subject links: any_of, all_of, via
# ---------------------------------------------------------------------------


@dataclass(frozen=True, slots=True)
class ColumnLink:
    """How a personal column links to its subject(s)."""

    _native: p._ColumnLink
    _via_models: tuple[Model[Any], ...] = ()


# [spec:pgorm:req:python.personal-data]
def via(model: ModelLike[Any]) -> ColumnLink:
    """Link a personal column to the subject of ``model``, reached by a
    ``belongs_to`` relation."""
    from .models.model import unwrap_model

    resolved = unwrap_model(model)
    if resolved is None:
        raise TypeError("via() takes a declared Model")
    return ColumnLink(
        _native=p._ColumnLink.via(resolved.table.name, resolved.table.schema),
        _via_models=(resolved,),
    )


# [spec:pgorm:req:python.personal-data]
def any_of(*links: str | ColumnLink) -> ColumnLink:
    """Relate a personal column to any of several subject links (erased when
    any linked subject is erased)."""
    native_links: list[p._ColumnLink] = []
    via_models: list[Model[Any]] = []
    for link in links:
        if type(link) is str:
            native_links.append(p._ColumnLink.column(link))
        elif isinstance(link, ColumnLink):
            native_links.append(link._native)
            via_models.extend(link._via_models)
        else:
            raise TypeError("any_of() takes column names (str) or via(model) links")
    return ColumnLink(
        _native=p._ColumnLink.any_of(native_links),
        _via_models=tuple(via_models),
    )


# [spec:pgorm:req:python.personal-data]
def all_of(*columns: str) -> ColumnLink:
    """Relate a personal column to all of several subject columns on the same
    table (erased only once the last linked subject is erased)."""
    names: list[str] = []
    for col in columns:
        if type(col) is not str:
            raise TypeError("all_of() takes subject column names (str)")
        names.append(col)
    return ColumnLink(_native=p._ColumnLink.all_of(names))


def _column_link_of(of: object) -> ColumnLink | None:
    if of is None:
        return None
    if type(of) is str:
        return ColumnLink(_native=p._ColumnLink.column(of))
    if isinstance(of, ColumnLink):
        return of
    raise TypeError(
        "of must be a column name (str), via(model), any_of(...), or all_of(...)"
    )


# [spec:pgorm:req:python.personal-data-classes]
@dataclass(frozen=True, slots=True)
class _OfOption:
    """An ``Annotated`` metadata option linking a personal field on a class
    model to its subject(s), created by ``pgorm.of(...)``."""

    link: ColumnLink


# [spec:pgorm:req:python.personal-data-classes]
def of(link: str | ColumnLink) -> _OfOption:
    """Link a personal field in a class model's ``Annotated[...]`` to its
    subject(s): ``pgorm.of("sender_id")``, ``pgorm.of(pgorm.via(Model))``,
    ``pgorm.of(pgorm.any_of(...))`` or ``pgorm.of(pgorm.all_of(...))``."""
    resolved = _column_link_of(link)
    if resolved is None:
        raise TypeError(
            "of() takes a column name (str), via(model), any_of(...), or all_of(...)"
        )
    return _OfOption(resolved)


# [spec:pgorm:req:python.personal-data-classes]
@dataclass(frozen=True, slots=True)
class _RetainFrom:
    """An ``Annotated`` metadata marker marking a class model field as the
    table's retention clock, used as ``Annotated[datetime, pgorm.retain_from]``."""

    def __repr__(self) -> str:
        return "pgorm.retain_from"


retain_from: _RetainFrom = _RetainFrom()


# ---------------------------------------------------------------------------
# Regime fact packing helper
# ---------------------------------------------------------------------------


def _pack_facts(
    *,
    gdpr_json: str | None = None,
    uk_gdpr_json: str | None = None,
    ccpa_json: str | None = None,
    app_json: str | None = None,
    extra: Mapping[str, Mapping[str, Any]] | None = None,
) -> dict[str, str]:
    out: dict[str, str] = {}
    if gdpr_json is not None:
        out["gdpr"] = gdpr_json
    if uk_gdpr_json is not None:
        out["uk_gdpr"] = uk_gdpr_json
    if ccpa_json is not None:
        out["ccpa"] = ccpa_json
    if app_json is not None:
        out["app"] = app_json
    if extra is not None:
        if not isinstance(extra, Mapping):
            raise TypeError(
                "facts must be a mapping from regime name to a JSON-object dict"
            )
        for regime_name, payload in extra.items():
            if type(regime_name) is not str:
                raise TypeError("facts keys must be regime name strings")
            if regime_name in out:
                raise p.ConstructionError(
                    f"regime `{regime_name}` facts were given both by keyword and in `facts`"
                )
            if not isinstance(payload, Mapping):
                raise TypeError(f"facts for regime `{regime_name}` must be a mapping")
            try:
                out[regime_name] = json.dumps(dict(payload))
            except (TypeError, ValueError) as error:
                raise p.ConstructionError(
                    f"facts for regime `{regime_name}` must be JSON-serializable: {error}"
                ) from None
    return out


# ---------------------------------------------------------------------------
# Recipient, Activity, Hold, PersonalData, ClassifiedData
# ---------------------------------------------------------------------------


# [spec:pgorm:req:python.personal-data]
# [spec:pgorm:req:bindings.personal-data]
@dataclass(frozen=True, slots=True, init=False)
class Recipient:
    """A party that receives or holds personal data."""

    name: str
    label: str
    kind: RecipientKind
    countries: tuple[str, ...]
    _native: p._RecipientDef

    def __init__(
        self,
        name: str,
        *,
        kind: RecipientKind,
        countries: Sequence[str],
        label: str | None = None,
        gdpr: _gdpr.Recipient | None = None,
        uk_gdpr: _gdpr.Recipient | None = None,
        ccpa: _ccpa.Recipient | None = None,
        app: _app.Recipient | None = None,
        facts: Mapping[str, Mapping[str, Any]] | None = None,
    ) -> None:
        if type(name) is not str:
            raise TypeError("Recipient name must be a str")
        if not isinstance(kind, RecipientKind):
            raise TypeError("Recipient kind must be a RecipientKind")
        if isinstance(countries, str) or not isinstance(countries, Sequence):
            raise TypeError(
                "Recipient countries must be a sequence of ISO country codes"
            )
        country_list: list[str] = []
        for code in countries:
            if type(code) is not str:
                raise TypeError("Recipient countries must be strings")
            country_list.append(code)
        if label is not None and type(label) is not str:
            raise TypeError("Recipient label must be a str")
        if gdpr is not None or uk_gdpr is not None:
            from . import gdpr as _gdpr

            if gdpr is not None and not isinstance(gdpr, _gdpr.Recipient):
                raise TypeError("gdpr must be a pgorm.gdpr.Recipient")
            if uk_gdpr is not None and not isinstance(uk_gdpr, _gdpr.Recipient):
                raise TypeError("uk_gdpr must be a pgorm.gdpr.Recipient")
        if ccpa is not None:
            from . import ccpa as _ccpa

            if not isinstance(ccpa, _ccpa.Recipient):
                raise TypeError("ccpa must be a pgorm.ccpa.Recipient")
        if app is not None:
            from . import app as _app

            if not isinstance(app, _app.Recipient):
                raise TypeError("app must be a pgorm.app.Recipient")
        packed = _pack_facts(
            gdpr_json=None if gdpr is None else gdpr._to_json(uk=False),
            uk_gdpr_json=None if uk_gdpr is None else uk_gdpr._to_json(uk=True),
            ccpa_json=None if ccpa is None else ccpa._to_json(),
            app_json=None if app is None else app._to_json(),
            extra=facts,
        )
        native = p._RecipientDef(
            name,
            kind=kind._value,
            countries=country_list,
            label=label,
            facts=packed or None,
        )
        object.__setattr__(self, "name", native.name)
        object.__setattr__(self, "label", native.label)
        object.__setattr__(self, "kind", kind)
        object.__setattr__(self, "countries", tuple(country_list))
        object.__setattr__(self, "_native", native)


# [spec:pgorm:req:python.personal-data]
# [spec:pgorm:req:bindings.personal-data]
# [spec:pgorm:req:bindings.personal-gates]
@dataclass(frozen=True, slots=True, init=False)
class Activity:
    """A processing activity. An ``Activity`` is itself a context holding
    itself (``Model.find_for(Marketing)``)."""

    name: str
    label: str
    purposes: tuple[str, ...]
    recipients: tuple[Recipient, ...]
    gate: Gate
    automated_decisions: tuple[str, ...]
    when_restricted: WhenRestricted
    processor: bool
    _native: p._ActivityDef

    def __init__(
        self,
        name: str,
        *,
        purposes: Sequence[str],
        gate: Gate,
        recipients: Sequence[Recipient] = (),
        automated_decisions: Sequence[str] = (),
        when_restricted: WhenRestricted = WhenRestricted.Stop,
        processor: bool = False,
        label: str | None = None,
        gdpr: _gdpr.Activity | None = None,
        uk_gdpr: _gdpr.Activity | None = None,
        ccpa: _ccpa.Activity | None = None,
        app: _app.Activity | None = None,
        facts: Mapping[str, Mapping[str, Any]] | None = None,
    ) -> None:
        if type(name) is not str:
            raise TypeError("Activity name must be a str")
        if isinstance(purposes, str) or not isinstance(purposes, Sequence):
            raise TypeError("Activity purposes must be a sequence of strings")
        purpose_list: list[str] = []
        for item in purposes:
            if type(item) is not str:
                raise TypeError("Activity purposes must be strings")
            purpose_list.append(item)
        if not isinstance(gate, Gate):
            raise TypeError("Activity gate must be a pgorm.Gate")
        if not isinstance(recipients, Sequence):
            raise TypeError("Activity recipients must be a sequence of Recipients")
        rec_list: list[Recipient] = []
        for rec in recipients:
            if not isinstance(rec, Recipient):
                raise TypeError(
                    "Activity recipients must contain pgorm.Recipient instances"
                )
            rec_list.append(rec)
        if isinstance(automated_decisions, str) or not isinstance(
            automated_decisions, Sequence
        ):
            raise TypeError(
                "Activity automated_decisions must be a sequence of strings"
            )
        auto_list: list[str] = []
        for item in automated_decisions:
            if type(item) is not str:
                raise TypeError("Activity automated_decisions must be strings")
            auto_list.append(item)
        if not isinstance(when_restricted, WhenRestricted):
            raise TypeError("Activity when_restricted must be a pgorm.WhenRestricted")
        if type(processor) is not bool:
            raise TypeError("Activity processor must be a bool")
        if label is not None and type(label) is not str:
            raise TypeError("Activity label must be a str")
        if gdpr is not None or uk_gdpr is not None:
            from . import gdpr as _gdpr

            if gdpr is not None and not isinstance(gdpr, _gdpr.Activity):
                raise TypeError("gdpr must be a pgorm.gdpr.Activity")
            if uk_gdpr is not None and not isinstance(uk_gdpr, _gdpr.Activity):
                raise TypeError("uk_gdpr must be a pgorm.gdpr.Activity")
        if ccpa is not None:
            from . import ccpa as _ccpa

            if not isinstance(ccpa, _ccpa.Activity):
                raise TypeError("ccpa must be a pgorm.ccpa.Activity")
        if app is not None:
            from . import app as _app

            if not isinstance(app, _app.Activity):
                raise TypeError("app must be a pgorm.app.Activity")
        packed = _pack_facts(
            gdpr_json=None if gdpr is None else gdpr._to_json(uk=False),
            uk_gdpr_json=None if uk_gdpr is None else uk_gdpr._to_json(uk=True),
            ccpa_json=None if ccpa is None else ccpa._to_json(),
            app_json=None if app is None else app._to_json(),
            extra=facts,
        )
        native = p._ActivityDef(
            name,
            purposes=purpose_list,
            recipients=[r._native for r in rec_list],
            gate=gate._value,
            automated_decisions=auto_list,
            when_restricted=when_restricted._value,
            processor=processor,
            label=label,
            facts=packed or None,
        )
        object.__setattr__(self, "name", native.name)
        object.__setattr__(self, "label", native.label)
        object.__setattr__(self, "purposes", tuple(purpose_list))
        object.__setattr__(self, "recipients", tuple(rec_list))
        object.__setattr__(self, "gate", gate)
        object.__setattr__(self, "automated_decisions", tuple(auto_list))
        object.__setattr__(self, "when_restricted", when_restricted)
        object.__setattr__(self, "processor", processor)
        object.__setattr__(self, "_native", native)


# [spec:pgorm:req:python.personal-data]
# [spec:pgorm:req:bindings.personal-data]
@dataclass(frozen=True, slots=True, init=False)
class Hold:
    """A legal hold keeping personal data or evidence past erasure until its
    retention period ends."""

    name: str
    label: str
    _native: p._HoldDef

    def __init__(
        self,
        name: str,
        *,
        label: str | None = None,
        gdpr: _gdpr.Hold | None = None,
        uk_gdpr: _gdpr.Hold | None = None,
        ccpa: _ccpa.Hold | None = None,
        app: _app.Hold | None = None,
        facts: Mapping[str, Mapping[str, Any]] | None = None,
    ) -> None:
        if type(name) is not str:
            raise TypeError("Hold name must be a str")
        if label is not None and type(label) is not str:
            raise TypeError("Hold label must be a str")
        if gdpr is not None or uk_gdpr is not None:
            from . import gdpr as _gdpr

            if gdpr is not None and not isinstance(gdpr, _gdpr.Hold):
                raise TypeError("gdpr must be a pgorm.gdpr.Hold")
            if uk_gdpr is not None and not isinstance(uk_gdpr, _gdpr.Hold):
                raise TypeError("uk_gdpr must be a pgorm.gdpr.Hold")
        if ccpa is not None:
            from . import ccpa as _ccpa

            if not isinstance(ccpa, _ccpa.Hold):
                raise TypeError("ccpa must be a pgorm.ccpa.Hold")
        if app is not None:
            from . import app as _app

            if not isinstance(app, _app.Hold):
                raise TypeError("app must be a pgorm.app.Hold")
        packed = _pack_facts(
            gdpr_json=None if gdpr is None else gdpr._to_json(),
            uk_gdpr_json=None if uk_gdpr is None else uk_gdpr._to_json(),
            ccpa_json=None if ccpa is None else ccpa._to_json(),
            app_json=None if app is None else app._to_json(),
            extra=facts,
        )
        native = p._HoldDef(name, label=label, facts=packed or None)
        object.__setattr__(self, "name", native.name)
        object.__setattr__(self, "label", native.label)
        object.__setattr__(self, "_native", native)


# [spec:pgorm:req:python.personal-data]
# [spec:pgorm:req:bindings.personal-data]
@dataclass(frozen=True, slots=True, init=False)
class PersonalData:
    """A category of personal data relating to a data subject."""

    name: str
    label: str
    activities: tuple[Activity, ...]
    retain: Retain
    erase: Erase
    level: Classification | None
    source: Source
    hold: Hold | None
    anon: str | None
    _native: p._CategoryDef

    def __init__(
        self,
        name: str,
        *,
        activity: Activity | Sequence[Activity],
        retain: Retain,
        erase: Erase,
        level: Classification | None = None,
        label: str | None = None,
        source: Source = Source.Subject,
        hold: Hold | None = None,
        anon: str | None = None,
        gdpr: _gdpr.Category | None = None,
        uk_gdpr: _gdpr.Category | None = None,
        ccpa: _ccpa.Category | None = None,
        app: _app.Category | None = None,
        facts: Mapping[str, Mapping[str, Any]] | None = None,
    ) -> None:
        if type(name) is not str:
            raise TypeError("PersonalData name must be a str")
        if isinstance(activity, Activity):
            act_list = [activity]
        elif isinstance(activity, Sequence) and not isinstance(activity, str):
            act_list = []
            for item in activity:
                if not isinstance(item, Activity):
                    raise TypeError(
                        "PersonalData activity must be an Activity or sequence of them"
                    )
                act_list.append(item)
        else:
            raise TypeError(
                "PersonalData activity must be an Activity or sequence of them"
            )
        if not isinstance(retain, Retain):
            raise TypeError(
                "PersonalData retain must be Retain.UntilErasure or retain_for(...)"
            )
        if not isinstance(erase, Erase):
            raise TypeError(
                "PersonalData erase must be an Erase choice or replace(...)"
            )
        if level is not None and not isinstance(level, Classification):
            raise TypeError("PersonalData level must be a Classification member")
        if label is not None and type(label) is not str:
            raise TypeError("PersonalData label must be a str")
        if not isinstance(source, Source):
            raise TypeError("PersonalData source must be a pgorm.Source")
        if hold is not None and not isinstance(hold, Hold):
            raise TypeError("PersonalData hold must be a pgorm.Hold")
        if anon is not None and type(anon) is not str:
            raise TypeError("PersonalData anon must be a str")
        if gdpr is not None or uk_gdpr is not None:
            from . import gdpr as _gdpr

            if gdpr is not None and not isinstance(gdpr, _gdpr.Category):
                raise TypeError("gdpr must be a pgorm.gdpr.Category")
            if uk_gdpr is not None and not isinstance(uk_gdpr, _gdpr.Category):
                raise TypeError("uk_gdpr must be a pgorm.gdpr.Category")
        if ccpa is not None:
            from . import ccpa as _ccpa

            if not isinstance(ccpa, _ccpa.Category):
                raise TypeError("ccpa must be a pgorm.ccpa.Category")
        if app is not None:
            from . import app as _app

            if not isinstance(app, _app.Category):
                raise TypeError("app must be a pgorm.app.Category")
        packed = _pack_facts(
            gdpr_json=None if gdpr is None else gdpr._to_json(),
            uk_gdpr_json=None if uk_gdpr is None else uk_gdpr._to_json(),
            ccpa_json=None if ccpa is None else ccpa._to_json(),
            app_json=None if app is None else app._to_json(),
            extra=facts,
        )
        native = p._CategoryDef.personal(
            name,
            activities=[a._native for a in act_list],
            retain=retain._to_native(personal=True),
            erase=erase._native,
            label=label,
            hold=None if hold is None else hold._native,
            level=None if level is None else level._level,
            source_choice=source._choice,
            source_third_party=source._third_party,
            anon=anon,
            facts=packed or None,
        )
        object.__setattr__(self, "name", native.name)
        object.__setattr__(self, "label", native.label)
        object.__setattr__(self, "activities", tuple(act_list))
        object.__setattr__(self, "retain", retain)
        object.__setattr__(self, "erase", erase)
        object.__setattr__(self, "level", level)
        object.__setattr__(self, "source", source)
        object.__setattr__(self, "hold", hold)
        object.__setattr__(self, "anon", anon)
        object.__setattr__(self, "_native", native)

    @property
    def is_personal(self) -> bool:
        return True


# [spec:pgorm:req:python.personal-data]
# [spec:pgorm:req:bindings.personal-data]
@dataclass(frozen=True, slots=True, init=False)
class ClassifiedData:
    """A category of classified data relating to no data subject."""

    name: str
    label: str
    retain: Retain
    erase: Erase
    level: Classification | None
    anon: str | None
    _native: p._CategoryDef

    def __init__(
        self,
        name: str,
        *,
        retain: Retain,
        erase: Erase,
        level: Classification | None = None,
        label: str | None = None,
        anon: str | None = None,
    ) -> None:
        if type(name) is not str:
            raise TypeError("ClassifiedData name must be a str")
        if not isinstance(retain, Retain):
            raise TypeError(
                "ClassifiedData retain must be Retain.UntilDeleted or retain_for(...)"
            )
        if not isinstance(erase, Erase):
            raise TypeError(
                "ClassifiedData erase must be an Erase choice or replace(...)"
            )
        if level is not None and not isinstance(level, Classification):
            raise TypeError("ClassifiedData level must be a Classification member")
        if label is not None and type(label) is not str:
            raise TypeError("ClassifiedData label must be a str")
        if anon is not None and type(anon) is not str:
            raise TypeError("ClassifiedData anon must be a str")
        native = p._CategoryDef.classified(
            name,
            retain=retain._to_native(personal=False),
            erase=erase._native,
            label=label,
            level=None if level is None else level._level,
            anon=anon,
        )
        object.__setattr__(self, "name", native.name)
        object.__setattr__(self, "label", native.label)
        object.__setattr__(self, "retain", retain)
        object.__setattr__(self, "erase", erase)
        object.__setattr__(self, "level", level)
        object.__setattr__(self, "anon", anon)
        object.__setattr__(self, "_native", native)

    @property
    def is_personal(self) -> bool:
        return False
