"""Frozen dataclass reports and exports returned by ``pgorm.personal.Inventory``."""

from __future__ import annotations

import json
from collections.abc import Mapping
from dataclasses import dataclass, field
from types import MappingProxyType
from typing import Any

from .. import _native as p

_PERSONAL = "<personal>"


# ---------------------------------------------------------------------------
# Completeness & verification gaps
# ---------------------------------------------------------------------------


# [spec:pgorm:req:bindings.personal-inventory]
# [spec:pgorm:req:python.personal-data]
@dataclass(frozen=True, slots=True)
class Gap:
    """A completeness or database-verification gap reported by an inventory."""

    kind: str
    message: str
    table: str | None = None
    subjects: tuple[str, ...] = ()
    relation: str | None = None
    column: str | None = None
    home: str | None = None
    subject: str | None = None
    category: str | None = None
    scheme: str | None = None
    schema: str | None = None
    current: str | None = None
    frozen: str | None = None
    constraint: str | None = None
    declared: str | None = None
    found: str | None = None
    references: str | None = None
    on_delete: str | None = None
    role: str | None = None

    def __str__(self) -> str:
        return self.message


def _gaps_from_json(raw_json: str) -> list[Gap]:
    items = json.loads(raw_json)
    return [
        Gap(
            kind=item["kind"],
            message=item["message"],
            table=item.get("table"),
            subjects=tuple(item.get("subjects", ())),
            relation=item.get("relation"),
            column=item.get("column"),
            home=item.get("home"),
            subject=item.get("subject"),
            category=item.get("category"),
            scheme=item.get("scheme"),
            schema=item.get("schema"),
            current=item.get("current"),
            frozen=item.get("frozen"),
            constraint=item.get("constraint"),
            declared=item.get("declared"),
            found=item.get("found"),
            references=item.get("references"),
            on_delete=item.get("on_delete"),
            role=item.get("role"),
        )
        for item in items
    ]


# ---------------------------------------------------------------------------
# Shared records: Person, ChoiceRecord, DisclosureRecord, Recipients
# ---------------------------------------------------------------------------


@dataclass(frozen=True, slots=True)
class Person:
    """The data subject named by an export, erasure, or choice report."""

    name: str
    label: str
    id: Any

    def __repr__(self) -> str:
        return f"Person(name={self.name!r}, label={self.label!r}, id={_PERSONAL})"


@dataclass(frozen=True, slots=True)
class ChoiceRecord:
    """One append-only entry of a subject's choices."""

    seq: int
    at: str
    activity: str | None
    kind: str
    statement: str | None
    by: str | None
    scopes: Mapping[str, Any]

    def __repr__(self) -> str:
        by_repr = _PERSONAL if self.by is not None else "None"
        return (
            f"ChoiceRecord(seq={self.seq!r}, at={self.at!r}, activity={self.activity!r}, "
            f"kind={self.kind!r}, statement={self.statement!r}, by={by_repr}, "
            f"scopes={dict(self.scopes)!r})"
        )


@dataclass(frozen=True, slots=True)
class DisclosureRecord:
    """One recorded disclosure of a subject's personal data."""

    seq: int
    at: str
    recipient: str
    activity: str
    categories: tuple[str, ...]
    source: str | None
    authority: str | None
    scopes: Mapping[str, Any]


@dataclass(frozen=True, slots=True)
class Disclosed:
    """A recipient named in a subject's disclosure records."""

    recipient: str
    times: tuple[str, ...]
    categories: tuple[str, ...]


@dataclass(frozen=True, slots=True)
class Recipients:
    """The recipients a subject's data reached (both declared and disclosed)."""

    declared: tuple[Mapping[str, Any], ...]
    disclosed: tuple[Disclosed, ...]


# ---------------------------------------------------------------------------
# Subject export
# ---------------------------------------------------------------------------


@dataclass(frozen=True, slots=True)
class ExportedField:
    """One personal field in a subject export; ``repr`` masks its value."""

    field: str
    column: str
    label: str
    category: str
    value: Any

    def __repr__(self) -> str:
        return (
            f"ExportedField(field={self.field!r}, column={self.column!r}, "
            f"label={self.label!r}, category={self.category!r}, value={_PERSONAL})"
        )


@dataclass(frozen=True, slots=True)
class ExportedRow:
    """One row of an exported table; ``repr`` masks its primary key values."""

    key: Mapping[str, Any]
    fields: tuple[ExportedField, ...]

    def __repr__(self) -> str:
        masked_key = {k: _PERSONAL for k in self.key}
        return f"ExportedRow(key={masked_key!r}, fields={self.fields!r})"


@dataclass(frozen=True, slots=True)
class ExportedTable:
    """One table's exported rows."""

    schema: str
    table: str
    rows: tuple[ExportedRow, ...]


@dataclass(frozen=True, slots=True)
class SubjectExport:
    """Everything an inventory holds of one data subject within reach."""

    subject: Person
    digest: str
    categories: tuple[Mapping[str, Any], ...]
    activities: tuple[Mapping[str, Any], ...]
    recipients: tuple[Mapping[str, Any], ...]
    holds: tuple[Mapping[str, Any], ...]
    tables: tuple[ExportedTable, ...]
    choices: tuple[ChoiceRecord, ...]
    disclosures: tuple[DisclosureRecord, ...]
    _native: p._SubjectExport | None = field(default=None, repr=False, compare=False)


# ---------------------------------------------------------------------------
# Erasure, Sweep, and Choice reports
# ---------------------------------------------------------------------------


@dataclass(frozen=True, slots=True)
class ErasedField:
    field: str
    column: str
    category: str
    erasure: str
    rows: int


@dataclass(frozen=True, slots=True)
class PseudonymisedField:
    field: str
    column: str
    category: str
    rows: int


@dataclass(frozen=True, slots=True)
class HeldField:
    field: str
    column: str
    category: str
    hold: str
    rows: int
    until: str | None


@dataclass(frozen=True, slots=True)
class SharedField:
    field: str
    column: str
    category: str
    rows: int
    links: tuple[str, ...]


@dataclass(frozen=True, slots=True)
class OutsideTable:
    schema: str
    table: str


@dataclass(frozen=True, slots=True)
class KeptRecords:
    hold: str
    choices: int
    disclosures: int
    until: str


@dataclass(frozen=True, slots=True)
class ErasedTable:
    schema: str
    table: str
    deleted: int
    updated: int
    erased: tuple[ErasedField, ...]
    pseudonymised: tuple[PseudonymisedField, ...]
    held: tuple[HeldField, ...]
    shared: tuple[SharedField, ...]


@dataclass(frozen=True, slots=True)
class ErasureReport:
    """What erasing one subject did within reach."""

    subject: Person
    digest: str
    tables: tuple[ErasedTable, ...]
    outside: tuple[OutsideTable, ...]
    categories: tuple[Mapping[str, Any], ...]
    recipients: Recipients
    records: KeptRecords


@dataclass(frozen=True, slots=True)
class SweptCategory:
    category: str
    erasure: str
    rows: int


@dataclass(frozen=True, slots=True)
class SweptTable:
    schema: str
    table: str
    categories: tuple[SweptCategory, ...]


@dataclass(frozen=True, slots=True)
class SweptRecords:
    choices: int
    disclosures: int


@dataclass(frozen=True, slots=True)
class SweepReport:
    """What one retention sweep batch did."""

    digest: str
    tables: tuple[SweptTable, ...]
    records: SweptRecords
    more: bool


@dataclass(frozen=True, slots=True)
class ChoiceReport:
    """What recording a subject's choice or restriction did."""

    subject: Person
    digest: str
    entry: ChoiceRecord
    recipients: Recipients


# ---------------------------------------------------------------------------
# Scope export & disposal
# ---------------------------------------------------------------------------


@dataclass(frozen=True, slots=True)
class ScopeExportTable:
    schema: str
    table: str
    rows: tuple[Mapping[str, Any], ...]

    def __repr__(self) -> str:
        masked = [{k: _PERSONAL for k in row} for row in self.rows]
        return f"ScopeExportTable(schema={self.schema!r}, table={self.table!r}, rows={masked!r})"


@dataclass(frozen=True, slots=True)
class ScopeChoiceRecord:
    subject: str
    id: Any
    record: ChoiceRecord

    def __repr__(self) -> str:
        return (
            f"ScopeChoiceRecord(subject={self.subject!r}, id={_PERSONAL}, "
            f"record={self.record!r})"
        )


@dataclass(frozen=True, slots=True)
class ScopeDisclosureRecord:
    subject: str
    id: Any
    record: DisclosureRecord

    def __repr__(self) -> str:
        return (
            f"ScopeDisclosureRecord(subject={self.subject!r}, id={_PERSONAL}, "
            f"record={self.record!r})"
        )


@dataclass(frozen=True, slots=True)
class ScopeExport:
    """Every row and record within one customer scope."""

    digest: str
    scopes: Mapping[str, Any]
    tables: tuple[ScopeExportTable, ...]
    choices: tuple[ScopeChoiceRecord, ...]
    disclosures: tuple[ScopeDisclosureRecord, ...]


@dataclass(frozen=True, slots=True)
class DisposedTable:
    schema: str
    table: str
    deleted: int
    updated: int
    erased: tuple[ErasedField, ...]
    pseudonymised: tuple[PseudonymisedField, ...]
    held: tuple[HeldField, ...]


@dataclass(frozen=True, slots=True)
class DisposedRecords:
    choices: int
    disclosures: int


@dataclass(frozen=True, slots=True)
class DisposalReport:
    """What disposing of one customer scope did."""

    digest: str
    scopes: Mapping[str, Any]
    tables: tuple[DisposedTable, ...]
    outside: tuple[OutsideTable, ...]
    records: DisposedRecords


# ---------------------------------------------------------------------------
# Processor report & neutral InventoryReport
# ---------------------------------------------------------------------------


@dataclass(frozen=True, slots=True)
class Customer:
    """One controller customer a processor acts on behalf of."""

    name: str
    contact: str
    context: str

    def __post_init__(self) -> None:
        if type(self.name) is not str:
            raise TypeError("Customer name must be a str")
        if type(self.contact) is not str:
            raise TypeError("Customer contact must be a str")
        if type(self.context) is not str:
            raise TypeError("Customer context must be a str")


@dataclass(frozen=True, slots=True)
class ProcessorActivity:
    name: str
    label: str
    purposes: tuple[str, ...]
    categories: tuple[Mapping[str, Any], ...]
    recipients: tuple[Mapping[str, Any], ...]
    automated_decisions: tuple[str, ...]


@dataclass(frozen=True, slots=True)
class CustomerSection:
    customer: Customer
    activities: tuple[ProcessorActivity, ...]


@dataclass(frozen=True, slots=True)
class ProcessorReport:
    sections: tuple[CustomerSection, ...]
    markdown: str

    def __str__(self) -> str:
        return self.markdown


@dataclass(frozen=True, slots=True)
class ReportLevel:
    name: str
    label: str
    rank: int


@dataclass(frozen=True, slots=True)
class ReportClassification:
    name: str
    levels: tuple[ReportLevel, ...]


@dataclass(frozen=True, slots=True)
class ReportTable:
    schema: str
    table: str


@dataclass(frozen=True, slots=True)
class ReportSubject:
    name: str
    label: str
    home_table: ReportTable | None


@dataclass(frozen=True, slots=True)
class ReportActivity:
    name: str
    label: str
    purposes: tuple[str, ...]
    recipients: tuple[str, ...]
    gate: str
    automated_decisions: tuple[str, ...]
    when_restricted: str
    processor: bool
    subjects: tuple[str, ...]
    categories: tuple[str, ...]
    facts: Mapping[str, Any]


@dataclass(frozen=True, slots=True)
class ReportRetention:
    kind: str
    period: Any = None
    from_: str | None = None


@dataclass(frozen=True, slots=True)
class ReportColumn:
    schema: str
    table: str
    column: str
    field: str
    label: str


@dataclass(frozen=True, slots=True)
class ReportGate:
    activity: str
    gate: str
    derived: bool


@dataclass(frozen=True, slots=True)
class ReportCategory:
    name: str
    label: str
    personal: bool
    activities: tuple[str, ...]
    level: str | None
    source: str
    retain: ReportRetention
    erasure: str
    replacement: str | None
    hold: str | None
    columns: tuple[ReportColumn, ...]
    gates: tuple[ReportGate, ...]
    facts: Mapping[str, Any]


@dataclass(frozen=True, slots=True)
class ReportHold:
    name: str
    label: str
    categories: tuple[str, ...]
    evidence: bool
    facts: Mapping[str, Any]


@dataclass(frozen=True, slots=True)
class ReportEvidence:
    retain: Any
    hold: str
    hold_label: str


@dataclass(frozen=True, slots=True)
class ReportScopeColumn:
    schema: str
    table: str
    column: str


@dataclass(frozen=True, slots=True)
class ReportScope:
    name: str
    parameter: str
    tables: tuple[ReportScopeColumn, ...]


@dataclass(frozen=True, slots=True)
class InventoryReport:
    """The neutral inventory data map report."""

    classification: ReportClassification | None
    subjects: tuple[ReportSubject, ...]
    recipients: tuple[Mapping[str, Any], ...]
    activities: tuple[ReportActivity, ...]
    categories: tuple[ReportCategory, ...]
    holds: tuple[ReportHold, ...]
    evidence: ReportEvidence
    function_security: str
    scopes: tuple[ReportScope, ...]
    regimes: tuple[str, ...]
    markdown: str

    def __str__(self) -> str:
        return self.markdown


# ---------------------------------------------------------------------------
# JSON deserialization helpers
# ---------------------------------------------------------------------------


def _parse_person(raw: dict[str, Any]) -> Person:
    return Person(name=raw["name"], label=raw["label"], id=raw["id"])


def _parse_choice_record(raw: dict[str, Any]) -> ChoiceRecord:
    return ChoiceRecord(
        seq=raw["seq"],
        at=raw["at"],
        activity=raw.get("activity"),
        kind=raw["kind"],
        statement=raw.get("statement"),
        by=raw.get("by"),
        scopes=MappingProxyType(dict(raw.get("scopes", {}))),
    )


def _parse_disclosure_record(raw: dict[str, Any]) -> DisclosureRecord:
    return DisclosureRecord(
        seq=raw["seq"],
        at=raw["at"],
        recipient=raw["recipient"],
        activity=raw["activity"],
        categories=tuple(raw["categories"]),
        source=raw.get("source"),
        authority=raw.get("authority"),
        scopes=MappingProxyType(dict(raw.get("scopes", {}))),
    )


def _parse_recipients(raw: dict[str, Any]) -> Recipients:
    return Recipients(
        declared=tuple(MappingProxyType(dict(r)) for r in raw["declared"]),
        disclosed=tuple(
            Disclosed(
                recipient=d["recipient"],
                times=tuple(d["times"]),
                categories=tuple(d["categories"]),
            )
            for d in raw["disclosed"]
        ),
    )


def _parse_report_retention(raw: dict[str, Any]) -> ReportRetention:
    return ReportRetention(
        kind=raw["kind"],
        period=raw.get("period"),
        from_=raw.get("from"),
    )


def _subject_export_from_native(native: p._SubjectExport) -> SubjectExport:
    data = json.loads(native.to_json())
    return SubjectExport(
        subject=_parse_person(data["subject"]),
        digest=data["digest"],
        categories=tuple(MappingProxyType(dict(c)) for c in data["categories"]),
        activities=tuple(MappingProxyType(dict(a)) for a in data["activities"]),
        recipients=tuple(MappingProxyType(dict(r)) for r in data["recipients"]),
        holds=tuple(MappingProxyType(dict(h)) for h in data["holds"]),
        tables=tuple(
            ExportedTable(
                schema=t["schema"],
                table=t["table"],
                rows=tuple(
                    ExportedRow(
                        key=MappingProxyType(dict(row["key"])),
                        fields=tuple(
                            ExportedField(
                                field=f["field"],
                                column=f["column"],
                                label=f["label"],
                                category=f["category"],
                                value=f["value"],
                            )
                            for f in row["fields"]
                        ),
                    )
                    for row in t["rows"]
                ),
            )
            for t in data["tables"]
        ),
        choices=tuple(_parse_choice_record(c) for c in data["choices"]),
        disclosures=tuple(_parse_disclosure_record(d) for d in data["disclosures"]),
        _native=native,
    )


def _erasure_report_from_json(raw_json: str) -> ErasureReport:
    data = json.loads(raw_json)
    return ErasureReport(
        subject=_parse_person(data["subject"]),
        digest=data["digest"],
        tables=tuple(
            ErasedTable(
                schema=t["schema"],
                table=t["table"],
                deleted=t["deleted"],
                updated=t["updated"],
                erased=tuple(
                    ErasedField(
                        field=f["field"],
                        column=f["column"],
                        category=f["category"],
                        erasure=f["erasure"],
                        rows=f["rows"],
                    )
                    for f in t["erased"]
                ),
                pseudonymised=tuple(
                    PseudonymisedField(
                        field=f["field"],
                        column=f["column"],
                        category=f["category"],
                        rows=f["rows"],
                    )
                    for f in t["pseudonymised"]
                ),
                held=tuple(
                    HeldField(
                        field=f["field"],
                        column=f["column"],
                        category=f["category"],
                        hold=f["hold"],
                        rows=f["rows"],
                        until=f.get("until"),
                    )
                    for f in t["held"]
                ),
                shared=tuple(
                    SharedField(
                        field=f["field"],
                        column=f["column"],
                        category=f["category"],
                        rows=f["rows"],
                        links=tuple(f["links"]),
                    )
                    for f in t["shared"]
                ),
            )
            for t in data["tables"]
        ),
        outside=tuple(
            OutsideTable(schema=o["schema"], table=o["table"]) for o in data["outside"]
        ),
        categories=tuple(MappingProxyType(dict(c)) for c in data["categories"]),
        recipients=_parse_recipients(data["recipients"]),
        records=KeptRecords(
            hold=data["records"]["hold"],
            choices=data["records"]["choices"],
            disclosures=data["records"]["disclosures"],
            until=data["records"]["until"],
        ),
    )


def _sweep_report_from_json(raw_json: str) -> SweepReport:
    data = json.loads(raw_json)
    return SweepReport(
        digest=data["digest"],
        tables=tuple(
            SweptTable(
                schema=t["schema"],
                table=t["table"],
                categories=tuple(
                    SweptCategory(
                        category=c["category"],
                        erasure=c["erasure"],
                        rows=c["rows"],
                    )
                    for c in t["categories"]
                ),
            )
            for t in data["tables"]
        ),
        records=SweptRecords(
            choices=data["records"]["choices"],
            disclosures=data["records"]["disclosures"],
        ),
        more=data["more"],
    )


def _choice_report_from_json(raw_json: str) -> ChoiceReport:
    data = json.loads(raw_json)
    return ChoiceReport(
        subject=_parse_person(data["subject"]),
        digest=data["digest"],
        entry=_parse_choice_record(data["entry"]),
        recipients=_parse_recipients(data["recipients"]),
    )


def _disclosure_record_from_json(raw_json: str) -> DisclosureRecord:
    return _parse_disclosure_record(json.loads(raw_json))


def _recipients_from_json(raw_json: str) -> Recipients:
    return _parse_recipients(json.loads(raw_json))


def _scope_export_from_json(raw_json: str) -> ScopeExport:
    data = json.loads(raw_json)
    return ScopeExport(
        digest=data["digest"],
        scopes=MappingProxyType(dict(data["scopes"])),
        tables=tuple(
            ScopeExportTable(
                schema=t["schema"],
                table=t["table"],
                rows=tuple(MappingProxyType(dict(row)) for row in t["rows"]),
            )
            for t in data["tables"]
        ),
        choices=tuple(
            ScopeChoiceRecord(
                subject=c["subject"],
                id=c["id"],
                record=_parse_choice_record(c),
            )
            for c in data["choices"]
        ),
        disclosures=tuple(
            ScopeDisclosureRecord(
                subject=d["subject"],
                id=d["id"],
                record=_parse_disclosure_record(d),
            )
            for d in data["disclosures"]
        ),
    )


def _disposal_report_from_json(raw_json: str) -> DisposalReport:
    data = json.loads(raw_json)
    return DisposalReport(
        digest=data["digest"],
        scopes=MappingProxyType(dict(data["scopes"])),
        tables=tuple(
            DisposedTable(
                schema=t["schema"],
                table=t["table"],
                deleted=t["deleted"],
                updated=t["updated"],
                erased=tuple(
                    ErasedField(
                        field=f["field"],
                        column=f["column"],
                        category=f["category"],
                        erasure=f["erasure"],
                        rows=f["rows"],
                    )
                    for f in t["erased"]
                ),
                pseudonymised=tuple(
                    PseudonymisedField(
                        field=f["field"],
                        column=f["column"],
                        category=f["category"],
                        rows=f["rows"],
                    )
                    for f in t["pseudonymised"]
                ),
                held=tuple(
                    HeldField(
                        field=f["field"],
                        column=f["column"],
                        category=f["category"],
                        hold=f["hold"],
                        rows=f["rows"],
                        until=f.get("until"),
                    )
                    for f in t["held"]
                ),
            )
            for t in data["tables"]
        ),
        outside=tuple(
            OutsideTable(schema=o["schema"], table=o["table"]) for o in data["outside"]
        ),
        records=DisposedRecords(
            choices=data["records"]["choices"],
            disclosures=data["records"]["disclosures"],
        ),
    )


def _processor_report_from_json(raw_json: str, markdown: str) -> ProcessorReport:
    data = json.loads(raw_json)
    return ProcessorReport(
        sections=tuple(
            CustomerSection(
                customer=Customer(
                    name=s["customer"]["name"],
                    contact=s["customer"]["contact"],
                    context=s["customer"]["context"],
                ),
                activities=tuple(
                    ProcessorActivity(
                        name=a["name"],
                        label=a["label"],
                        purposes=tuple(a["purposes"]),
                        categories=tuple(
                            MappingProxyType(dict(c)) for c in a["categories"]
                        ),
                        recipients=tuple(
                            MappingProxyType(dict(r)) for r in a["recipients"]
                        ),
                        automated_decisions=tuple(a["automated_decisions"]),
                    )
                    for a in s["activities"]
                ),
            )
            for s in data["sections"]
        ),
        markdown=markdown,
    )


def _inventory_report_from_json(raw_json: str, markdown: str) -> InventoryReport:
    data = json.loads(raw_json)
    cls_raw = data.get("classification")
    classification = (
        None
        if cls_raw is None
        else ReportClassification(
            name=cls_raw["name"],
            levels=tuple(
                ReportLevel(name=lv["name"], label=lv["label"], rank=lv["rank"])
                for lv in cls_raw["levels"]
            ),
        )
    )
    return InventoryReport(
        classification=classification,
        subjects=tuple(
            ReportSubject(
                name=s["name"],
                label=s["label"],
                home_table=(
                    None
                    if s.get("home_table") is None
                    else ReportTable(
                        schema=s["home_table"]["schema"],
                        table=s["home_table"]["table"],
                    )
                ),
            )
            for s in data["subjects"]
        ),
        recipients=tuple(MappingProxyType(dict(r)) for r in data["recipients"]),
        activities=tuple(
            ReportActivity(
                name=a["name"],
                label=a["label"],
                purposes=tuple(a["purposes"]),
                recipients=tuple(a["recipients"]),
                gate=a["gate"],
                automated_decisions=tuple(a["automated_decisions"]),
                when_restricted=a["when_restricted"],
                processor=a["processor"],
                subjects=tuple(a["subjects"]),
                categories=tuple(a["categories"]),
                facts=MappingProxyType(dict(a.get("facts", {}))),
            )
            for a in data["activities"]
        ),
        categories=tuple(
            ReportCategory(
                name=c["name"],
                label=c["label"],
                personal=c["personal"],
                activities=tuple(c["activities"]),
                level=c.get("level"),
                source=c["source"],
                retain=_parse_report_retention(c["retain"]),
                erasure=c["erasure"],
                replacement=c.get("replacement"),
                hold=c.get("hold"),
                columns=tuple(
                    ReportColumn(
                        schema=col["schema"],
                        table=col["table"],
                        column=col["column"],
                        field=col["field"],
                        label=col["label"],
                    )
                    for col in c["columns"]
                ),
                gates=tuple(
                    ReportGate(
                        activity=g["activity"],
                        gate=g["gate"],
                        derived=g["derived"],
                    )
                    for g in c["gates"]
                ),
                facts=MappingProxyType(dict(c.get("facts", {}))),
            )
            for c in data["categories"]
        ),
        holds=tuple(
            ReportHold(
                name=h["name"],
                label=h["label"],
                categories=tuple(h["categories"]),
                evidence=h["evidence"],
                facts=MappingProxyType(dict(h.get("facts", {}))),
            )
            for h in data["holds"]
        ),
        evidence=ReportEvidence(
            retain=data["evidence"]["retain"],
            hold=data["evidence"]["hold"],
            hold_label=data["evidence"]["hold_label"],
        ),
        function_security=data["function_security"],
        scopes=tuple(
            ReportScope(
                name=sc["name"],
                parameter=sc["parameter"],
                tables=tuple(
                    ReportScopeColumn(
                        schema=t["schema"], table=t["table"], column=t["column"]
                    )
                    for t in sc["tables"]
                ),
            )
            for sc in data["scopes"]
        ),
        regimes=tuple(data["regimes"]),
        markdown=markdown,
    )
