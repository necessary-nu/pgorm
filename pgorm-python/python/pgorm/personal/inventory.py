"""Personal-data inventory, function security, evidence retention, disclosures,
and keyed/choice views (`pgorm.personal`)."""

from __future__ import annotations

import dataclasses
from collections.abc import Sequence
from pathlib import Path
from typing import TYPE_CHECKING, Any, get_args, get_origin, get_type_hints

from .. import _native as p
from ..personal_decl import Activity, Subject
from ..scopes import Context, Every, Scope, ScopeContext, held
from .regime import BuiltInRegime, Regime
from .reports import (
    ChoiceReport,
    Customer,
    DisclosureRecord,
    DisposalReport,
    ErasureReport,
    Gap,
    InventoryReport,
    ProcessorReport,
    Recipients,
    ScopeExport,
    SubjectExport,
    SweepReport,
    _choice_report_from_json,
    _disclosure_record_from_json,
    _disposal_report_from_json,
    _erasure_report_from_json,
    _gaps_from_json,
    _inventory_report_from_json,
    _processor_report_from_json,
    _recipients_from_json,
    _scope_export_from_json,
    _subject_export_from_native,
    _sweep_report_from_json,
)
from .views import (
    ChoiceInventory,
    Disclosure,
    Evidence,
    Functions,
    KeyedInventory,
    _activity_name,
    _batch_size,
    _subject_parts,
)

if TYPE_CHECKING:
    from .._entities import Entity
    from .._registered.entities import EntityView
    from ..models.model import Model, ModelLike
    from ..models.record import Database, ReadDatabase
    from ..models.relations import Relation


def _extract_context_spec(context: object) -> tuple[str | None, list[str]]:
    if context is None:
        return None, []
    if (
        isinstance(context, type)
        and issubclass(context, Scope)
        and context is not Scope
    ):
        return context.__name__, [context.__name__]
    if (
        isinstance(context, type)
        and issubclass(context, ScopeContext)
        and context is not ScopeContext
    ):
        scopes: list[str] = []
        annotations: dict[str, Any]
        try:
            annotations = get_type_hints(context)
        except (NameError, TypeError, AttributeError):
            annotations = dict(getattr(context, "__annotations__", {}))
        if not annotations and dataclasses.is_dataclass(context):
            annotations = {f.name: f.type for f in dataclasses.fields(context)}
        for ann in annotations.values():
            if isinstance(ann, type) and issubclass(ann, Scope) and ann is not Scope:
                scopes.append(ann.__name__)
            else:
                origin: object = get_origin(ann)
                if origin is Every:
                    args = get_args(ann)
                    if (
                        len(args) == 1
                        and isinstance(args[0], type)
                        and issubclass(args[0], Scope)
                        and args[0] is not Scope
                    ):
                        scopes.append(args[0].__name__)
        return context.__name__, scopes
    raise TypeError(
        "inventory context must be a Scope subclass, a ScopeContext subclass, or None"
    )


# [spec:pgorm:req:bindings.personal-inventory]
# [spec:pgorm:req:python.personal-data]
class Inventory:
    """Personal-data inventory over declared ``Model``s and registered Rust
    ``Entity``s, under zero or more regimes."""

    __slots__ = ("_native",)
    _native: p._Inventory

    def __init__(
        self,
        tables: Sequence[ModelLike[Any] | Entity | EntityView[Any, Any]],
        *,
        regimes: Sequence[BuiltInRegime | Regime] = (),
        context: type[Scope[Any] | ScopeContext] | None = None,
        functions: Functions,
        evidence: Evidence,
        pgcrypto_schema: str | None = None,
        restrictable: bool = False,
        access_record: str | None = None,
        relations: Sequence[Relation] = (),
    ) -> None:
        from .._registered.entities import EntityView
        from ..models.model import unwrap_model
        from ..models.relations import Relation as Rel
        from ..models.relations import same_table

        if isinstance(tables, (str, bytes)) or not isinstance(tables, Sequence):
            raise TypeError(
                "Inventory tables must be a sequence of Models or registered Entities"
            )
        if not isinstance(functions, Functions):
            raise TypeError(
                "functions is required and must be Functions.Definer or Functions.Invoker"
            )
        if not isinstance(evidence, Evidence):
            raise TypeError(
                "evidence is required and must be pgorm.personal.evidence(...)"
            )
        if pgcrypto_schema is not None and type(pgcrypto_schema) is not str:
            raise TypeError("pgcrypto_schema must be a str")
        if type(restrictable) is not bool:
            raise TypeError("restrictable must be a bool")
        if access_record is not None and type(access_record) is not str:
            raise TypeError("access_record must be a str naming a PostgreSQL role")
        extra_rels: list[Rel] = []
        for rel in relations:
            if not isinstance(rel, Rel):
                raise TypeError("relations must contain pgorm.Relation instances")
            if rel.kind == "belongs_to":
                extra_rels.append(rel)

        prepared_tables: list[Any] = []
        for entry in tables:
            if isinstance(entry, p.Entity):
                prepared_tables.append(entry)
            elif isinstance(entry, EntityView):
                prepared_tables.append(entry._entity)  # type: ignore[attr-defined]
            elif (resolved := unwrap_model(entry)) is not None:
                if resolved.table.alias is not None:
                    raise p.ConstructionError(
                        "pass declared Models unaliased to Inventory"
                    )
                model_rels = list(resolved._belongs_to)
                for rel in extra_rels:
                    if same_table(rel.from_, resolved) and rel not in model_rels:
                        model_rels.append(rel)
                prepared_tables.append(
                    (resolved._described(), [r._described() for r in model_rels])
                )
            else:
                raise TypeError(
                    "Inventory tables must be declared Models or registered Entities"
                )

        prepared_regimes: list[Any] = []
        for regime in regimes:
            if isinstance(regime, BuiltInRegime):
                prepared_regimes.append(regime.name)
            elif isinstance(regime, Regime):
                prepared_regimes.append(regime)
            else:
                raise TypeError(
                    "regimes must be built-in regimes (pgorm.gdpr.GDPR, ...) or Regime subclasses"
                )

        context_label, context_scopes = _extract_context_spec(context)
        self._native = p._Inventory(
            prepared_tables,
            regimes=prepared_regimes,
            context_label=context_label,
            context_scopes=context_scopes,
            functions=functions._value,
            evidence_period=evidence._period,
            evidence_hold=evidence.hold._native,
            pgcrypto_schema=pgcrypto_schema,
            restrictable=restrictable,
            access_record=access_record,
        )

    @property
    def digest(self) -> str:
        return self._native.digest

    @property
    def regimes(self) -> tuple[str, ...]:
        return tuple(self._native.regimes)

    @property
    def context_scopes(self) -> tuple[str, ...]:
        return tuple(self._native.context_scopes)

    def completeness(self) -> list[Gap]:
        return _gaps_from_json(self._native.completeness())

    async def verify(self, conn: ReadDatabase) -> list[Gap]:
        return _gaps_from_json(await self._native.verify(conn))

    def migration_file(self, name: str) -> p.MigrationFile:
        if type(name) is not str:
            raise TypeError("migration_file name must be a str")
        return self._native.migration_file(name)

    def anonymizer_file(self, name: str) -> p.MigrationFile:
        if type(name) is not str:
            raise TypeError("anonymizer_file name must be a str")
        return self._native.anonymizer_file(name)

    def access_record_file(self, name: str) -> p.MigrationFile:
        if type(name) is not str:
            raise TypeError("access_record_file name must be a str")
        return self._native.access_record_file(name)

    def check_frozen(self, directory: str | Path) -> None:
        self._native.check_frozen(Path(directory))

    def check_frozen_anonymizer(self, directory: str | Path) -> None:
        self._native.check_frozen_anonymizer(Path(directory))

    def check_frozen_access_record(self, directory: str | Path) -> None:
        self._native.check_frozen_access_record(Path(directory))

    def key(self, key: p.PseudonymKey) -> KeyedInventory:
        if not isinstance(key, p.PseudonymKey):
            raise TypeError("key() takes a pgorm.personal.PseudonymKey")
        return KeyedInventory(self, key)

    def choice(
        self, statement: str | None = None, by: str | None = None
    ) -> ChoiceInventory:
        if statement is not None and type(statement) is not str:
            raise TypeError("statement must be a str or None")
        if by is not None and type(by) is not str:
            raise TypeError("by must be a str or None")
        return ChoiceInventory(self, statement, by)

    async def export(self, conn: ReadDatabase, subject: Subject[Any]) -> SubjectExport:
        sdef, val = _subject_parts(subject)
        return _subject_export_from_native(await self._native.export(conn, sdef, val))

    async def export_for(
        self, conn: ReadDatabase, cx: Context, subject: Subject[Any]
    ) -> SubjectExport:
        sdef, val = _subject_parts(subject)
        return _subject_export_from_native(
            await self._native.export_for(conn, held(cx), sdef, val)
        )

    async def erase(self, conn: Database, subject: Subject[Any]) -> ErasureReport:
        sdef, val = _subject_parts(subject)
        return _erasure_report_from_json(await self._native.erase(conn, sdef, val))

    async def erase_for(
        self, conn: Database, cx: Context, subject: Subject[Any]
    ) -> ErasureReport:
        sdef, val = _subject_parts(subject)
        return _erasure_report_from_json(
            await self._native.erase_for(conn, held(cx), sdef, val)
        )

    async def sweep(self, conn: Database, batch: int) -> SweepReport:
        return _sweep_report_from_json(
            await self._native.sweep(conn, _batch_size(batch))
        )

    async def sweep_for(self, conn: Database, cx: Context, batch: int) -> SweepReport:
        return _sweep_report_from_json(
            await self._native.sweep_for(conn, held(cx), _batch_size(batch))
        )

    async def opt_out(
        self, conn: Database, subject: Subject[Any], activity: Activity | str
    ) -> ChoiceReport:
        sdef, val = _subject_parts(subject)
        return _choice_report_from_json(
            await self._native.opt_out(conn, sdef, val, _activity_name(activity))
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
            await self._native.opt_out_for(
                conn, held(cx), sdef, val, _activity_name(activity)
            )
        )

    async def opt_in(
        self, conn: Database, subject: Subject[Any], activity: Activity | str
    ) -> ChoiceReport:
        sdef, val = _subject_parts(subject)
        return _choice_report_from_json(
            await self._native.opt_in(conn, sdef, val, _activity_name(activity))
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
            await self._native.opt_in_for(
                conn, held(cx), sdef, val, _activity_name(activity)
            )
        )

    async def restrict(self, conn: Database, subject: Subject[Any]) -> ChoiceReport:
        sdef, val = _subject_parts(subject)
        return _choice_report_from_json(await self._native.restrict(conn, sdef, val))

    async def restrict_for(
        self, conn: Database, cx: Context, subject: Subject[Any]
    ) -> ChoiceReport:
        sdef, val = _subject_parts(subject)
        return _choice_report_from_json(
            await self._native.restrict_for(conn, held(cx), sdef, val)
        )

    async def unrestrict(self, conn: Database, subject: Subject[Any]) -> ChoiceReport:
        sdef, val = _subject_parts(subject)
        return _choice_report_from_json(await self._native.unrestrict(conn, sdef, val))

    async def unrestrict_for(
        self, conn: Database, cx: Context, subject: Subject[Any]
    ) -> ChoiceReport:
        sdef, val = _subject_parts(subject)
        return _choice_report_from_json(
            await self._native.unrestrict_for(conn, held(cx), sdef, val)
        )

    async def disclose(
        self, conn: Database, subject: Subject[Any], disclosure: Disclosure
    ) -> DisclosureRecord:
        sdef, val = _subject_parts(subject)
        if not isinstance(disclosure, Disclosure):
            raise TypeError("disclosure must be a pgorm.personal.Disclosure")
        return _disclosure_record_from_json(
            await self._native.disclose(conn, sdef, val, disclosure._native)
        )

    async def disclose_for(
        self,
        conn: Database,
        cx: Context,
        subject: Subject[Any],
        disclosure: Disclosure,
    ) -> DisclosureRecord:
        sdef, val = _subject_parts(subject)
        if not isinstance(disclosure, Disclosure):
            raise TypeError("disclosure must be a pgorm.personal.Disclosure")
        return _disclosure_record_from_json(
            await self._native.disclose_for(
                conn, held(cx), sdef, val, disclosure._native
            )
        )

    async def recipients(self, conn: ReadDatabase, subject: Subject[Any]) -> Recipients:
        sdef, val = _subject_parts(subject)
        return _recipients_from_json(await self._native.recipients(conn, sdef, val))

    async def recipients_for(
        self, conn: ReadDatabase, cx: Context, subject: Subject[Any]
    ) -> Recipients:
        sdef, val = _subject_parts(subject)
        return _recipients_from_json(
            await self._native.recipients_for(conn, held(cx), sdef, val)
        )

    async def export_scope(self, conn: ReadDatabase, cx: Context) -> ScopeExport:
        return _scope_export_from_json(await self._native.export_scope(conn, held(cx)))

    async def dispose_scope(self, conn: Database, cx: Context) -> DisposalReport:
        return _disposal_report_from_json(
            await self._native.dispose_scope(conn, held(cx))
        )

    def processor_report(self, customers: Sequence[Customer]) -> ProcessorReport:
        items: list[tuple[str, str, str]] = []
        for cust in customers:
            if not isinstance(cust, Customer):
                raise TypeError("customers must be pgorm.personal.Customer instances")
            items.append((cust.name, cust.contact, cust.context))
        raw_json, markdown = self._native.processor_report(items)
        return _processor_report_from_json(raw_json, markdown)

    def report(self) -> InventoryReport:
        raw_json, markdown = self._native.report()
        return _inventory_report_from_json(raw_json, markdown)
