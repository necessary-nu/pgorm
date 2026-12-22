"""Inventory option types, disclosures, and keyed/choice inventory views
(`pgorm.personal`)."""

from __future__ import annotations

from collections.abc import Sequence
from dataclasses import dataclass
from typing import TYPE_CHECKING, Any, ClassVar

from .. import _native as p
from ..personal_decl import Activity, Hold, PersonalData, Recipient, Subject
from ..scopes import Context, held
from .reports import (
    ChoiceReport,
    DisposalReport,
    ErasureReport,
    SweepReport,
    _choice_report_from_json,
    _disposal_report_from_json,
    _erasure_report_from_json,
    _sweep_report_from_json,
)

if TYPE_CHECKING:
    from ..models.record import Database
    from .inventory import Inventory


# [spec:pgorm:req:bindings.personal-inventory]
# [spec:pgorm:req:python.personal-data]
@dataclass(frozen=True, slots=True)
class Functions:
    """Function security for the generated personal-data database layer."""

    _value: str

    Definer: ClassVar[Functions]
    Invoker: ClassVar[Functions]

    def __repr__(self) -> str:
        return f"Functions({self._value!r})"


Functions.Definer = Functions("definer")
Functions.Invoker = Functions("invoker")


# [spec:pgorm:req:bindings.personal-inventory]
# [spec:pgorm:req:python.personal-data]
@dataclass(frozen=True, slots=True)
class Evidence:
    """Retention period and legal hold for choices and disclosure records."""

    _period: p._Period
    hold: Hold


def evidence(
    *,
    days: int | None = None,
    months: int | None = None,
    years: int | None = None,
    hold: Hold,
) -> Evidence:
    """Declare how long choices and disclosure records are kept and under
    which legal hold."""
    for label, val in (("days", days), ("months", months), ("years", years)):
        if val is not None and type(val) is not int:
            raise TypeError(f"{label} must be an int")
        if val is not None and val < 0:
            raise p.ConstructionError(
                "a period is `days(n)`, `months(n)` or `years(n)` with `n` positive"
            )
    if not isinstance(hold, Hold):
        raise TypeError("evidence hold must be a pgorm.Hold")
    return Evidence(_period=p._Period(days=days, months=months, years=years), hold=hold)


# [spec:pgorm:req:bindings.personal-inventory]
# [spec:pgorm:req:python.personal-data]
@dataclass(frozen=True, slots=True, init=False)
class Disclosure:
    """A disclosure of a subject's personal data to a recipient."""

    activity: str
    recipient: str
    categories: tuple[str, ...]
    source: str | None
    authority: str | None
    _native: p._Disclosure

    def __init__(
        self,
        activity: Activity | str,
        recipient: Recipient | str,
        categories: Sequence[PersonalData | str],
        *,
        source: str | None = None,
        authority: str | None = None,
    ) -> None:
        if isinstance(activity, Activity):
            act_name = activity.name
        elif type(activity) is str:
            act_name = activity
        else:
            raise TypeError("Disclosure activity must be a pgorm.Activity or str")
        if isinstance(recipient, Recipient):
            rec_name = recipient.name
        elif type(recipient) is str:
            rec_name = recipient
        else:
            raise TypeError("Disclosure recipient must be a pgorm.Recipient or str")
        if isinstance(categories, str) or not isinstance(categories, Sequence):
            raise TypeError(
                "Disclosure categories must be a sequence of PersonalData or str"
            )
        cat_names: list[str] = []
        for cat in categories:
            if isinstance(cat, PersonalData):
                cat_names.append(cat.name)
            elif type(cat) is str:
                cat_names.append(cat)
            else:
                raise TypeError(
                    "Disclosure categories must contain PersonalData or str"
                )
        if source is not None and type(source) is not str:
            raise TypeError("Disclosure source must be a str")
        if authority is not None and type(authority) is not str:
            raise TypeError("Disclosure authority must be a str")
        native = p._Disclosure(
            act_name, rec_name, cat_names, source=source, authority=authority
        )
        object.__setattr__(self, "activity", act_name)
        object.__setattr__(self, "recipient", rec_name)
        object.__setattr__(self, "categories", tuple(cat_names))
        object.__setattr__(self, "source", source)
        object.__setattr__(self, "authority", authority)
        object.__setattr__(self, "_native", native)


def _subject_parts(subject: object) -> tuple[p._SubjectDef, Any]:
    if not isinstance(subject, Subject) or type(subject) is Subject:
        raise TypeError(
            "subject must be an instance of a pgorm.Subject subclass, e.g. CustomerId(42)"
        )
    return type(subject)._subject_def, subject.value


def _activity_name(activity: object) -> str:
    if isinstance(activity, Activity):
        return activity.name
    if type(activity) is str:
        return activity
    raise TypeError("activity must be a pgorm.Activity or str")


def _batch_size(batch: object) -> int:
    if type(batch) is not int:
        raise TypeError("batch must be an int")
    if batch < 0 or batch > 2**32 - 1:
        raise p.ConstructionError("batch must be a non-negative u32 integer")
    return batch


# [spec:pgorm:req:bindings.personal-inventory]
# [spec:pgorm:req:python.personal-data]
@dataclass(frozen=True, slots=True)
class KeyedInventory:
    """An inventory view carrying a ``PseudonymKey`` for keyed ``erase``,
    ``sweep``, and ``dispose_scope`` calls."""

    _inventory: Inventory
    _key: p.PseudonymKey

    async def erase(self, conn: Database, subject: Subject[Any]) -> ErasureReport:
        sdef, val = _subject_parts(subject)
        return _erasure_report_from_json(
            await self._inventory._native.erase(conn, sdef, val, self._key)
        )

    async def erase_for(
        self, conn: Database, cx: Context, subject: Subject[Any]
    ) -> ErasureReport:
        sdef, val = _subject_parts(subject)
        return _erasure_report_from_json(
            await self._inventory._native.erase_for(
                conn, held(cx), sdef, val, self._key
            )
        )

    async def sweep(self, conn: Database, batch: int) -> SweepReport:
        return _sweep_report_from_json(
            await self._inventory._native.sweep(conn, _batch_size(batch), self._key)
        )

    async def sweep_for(self, conn: Database, cx: Context, batch: int) -> SweepReport:
        return _sweep_report_from_json(
            await self._inventory._native.sweep_for(
                conn, held(cx), _batch_size(batch), self._key
            )
        )

    async def dispose_scope(self, conn: Database, cx: Context) -> DisposalReport:
        return _disposal_report_from_json(
            await self._inventory._native.dispose_scope(conn, held(cx), self._key)
        )


# [spec:pgorm:req:bindings.personal-inventory]
# [spec:pgorm:req:python.personal-data]
@dataclass(frozen=True, slots=True)
class ChoiceInventory:
    """An inventory view carrying a notice ``statement`` and ``by`` actor for
    choice and restriction calls."""

    _inventory: Inventory
    statement: str | None
    by: str | None

    def __repr__(self) -> str:
        by_repr = "<personal>" if self.by is not None else "None"
        return f"ChoiceInventory(statement={self.statement!r}, by={by_repr})"

    async def opt_out(
        self, conn: Database, subject: Subject[Any], activity: Activity | str
    ) -> ChoiceReport:
        sdef, val = _subject_parts(subject)
        return _choice_report_from_json(
            await self._inventory._native.opt_out(
                conn, sdef, val, _activity_name(activity), self.statement, self.by
            )
        )

    async def opt_out_for(
        self,
        conn: Database,
        cx: Context,
        subject: Subject[Any],
        activity: Activity | str,
    ) -> ChoiceReport:
        sdef, val = _subject_parts(subject)
        return _choice_report_from_json(
            await self._inventory._native.opt_out_for(
                conn,
                held(cx),
                sdef,
                val,
                _activity_name(activity),
                self.statement,
                self.by,
            )
        )

    async def opt_in(
        self, conn: Database, subject: Subject[Any], activity: Activity | str
    ) -> ChoiceReport:
        sdef, val = _subject_parts(subject)
        return _choice_report_from_json(
            await self._inventory._native.opt_in(
                conn, sdef, val, _activity_name(activity), self.statement, self.by
            )
        )

    async def opt_in_for(
        self,
        conn: Database,
        cx: Context,
        subject: Subject[Any],
        activity: Activity | str,
    ) -> ChoiceReport:
        sdef, val = _subject_parts(subject)
        return _choice_report_from_json(
            await self._inventory._native.opt_in_for(
                conn,
                held(cx),
                sdef,
                val,
                _activity_name(activity),
                self.statement,
                self.by,
            )
        )

    async def restrict(self, conn: Database, subject: Subject[Any]) -> ChoiceReport:
        sdef, val = _subject_parts(subject)
        return _choice_report_from_json(
            await self._inventory._native.restrict(
                conn, sdef, val, self.statement, self.by
            )
        )

    async def restrict_for(
        self, conn: Database, cx: Context, subject: Subject[Any]
    ) -> ChoiceReport:
        sdef, val = _subject_parts(subject)
        return _choice_report_from_json(
            await self._inventory._native.restrict_for(
                conn, held(cx), sdef, val, self.statement, self.by
            )
        )

    async def unrestrict(self, conn: Database, subject: Subject[Any]) -> ChoiceReport:
        sdef, val = _subject_parts(subject)
        return _choice_report_from_json(
            await self._inventory._native.unrestrict(
                conn, sdef, val, self.statement, self.by
            )
        )

    async def unrestrict_for(
        self, conn: Database, cx: Context, subject: Subject[Any]
    ) -> ChoiceReport:
        sdef, val = _subject_parts(subject)
        return _choice_report_from_json(
            await self._inventory._native.unrestrict_for(
                conn, held(cx), sdef, val, self.statement, self.by
            )
        )
