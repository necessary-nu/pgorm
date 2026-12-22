"""GDPR (Regulation (EU) 2016/679) and UK GDPR personal-data regime."""

from __future__ import annotations

import json
from collections.abc import Sequence
from dataclasses import dataclass
from typing import TYPE_CHECKING, Any, ClassVar

from . import _native as p
from .personal.regime import BuiltInRegime

if TYPE_CHECKING:
    from .personal.inventory import Inventory
    from .personal.reports import Customer, SubjectExport

# [spec:pgorm:req:bindings.personal-regimes]
# [spec:pgorm:req:python.personal-data]
GDPR = BuiltInRegime("gdpr")
UK_GDPR = BuiltInRegime("uk_gdpr")


@dataclass(frozen=True, slots=True)
class _Choice:
    _value: str

    def __repr__(self) -> str:
        return f"{type(self).__name__}({self._value!r})"


class Basis(_Choice):
    """Art. 6(1) lawful basis for processing."""

    Consent: Basis
    Contract: Basis
    LegalObligation: Basis
    VitalInterests: Basis
    PublicTask: Basis
    LegitimateInterests: Basis
    RecognisedLegitimateInterest: Basis


Basis.Consent = Basis("consent")
Basis.Contract = Basis("contract")
Basis.LegalObligation = Basis("legal_obligation")
Basis.VitalInterests = Basis("vital_interests")
Basis.PublicTask = Basis("public_task")
Basis.LegitimateInterests = Basis("legitimate_interests")
Basis.RecognisedLegitimateInterest = Basis("recognised_legitimate_interest")


class SpecialCategory(_Choice):
    """Art. 9(1) special category of personal data."""

    RacialOrEthnicOrigin: SpecialCategory
    PoliticalOpinions: SpecialCategory
    ReligiousOrPhilosophicalBeliefs: SpecialCategory
    TradeUnionMembership: SpecialCategory
    Genetic: SpecialCategory
    Biometric: SpecialCategory
    Health: SpecialCategory
    SexLifeOrOrientation: SpecialCategory


SpecialCategory.RacialOrEthnicOrigin = SpecialCategory("racial_or_ethnic_origin")
SpecialCategory.PoliticalOpinions = SpecialCategory("political_opinions")
SpecialCategory.ReligiousOrPhilosophicalBeliefs = SpecialCategory(
    "religious_or_philosophical_beliefs"
)
SpecialCategory.TradeUnionMembership = SpecialCategory("trade_union_membership")
SpecialCategory.Genetic = SpecialCategory("genetic")
SpecialCategory.Biometric = SpecialCategory("biometric")
SpecialCategory.Health = SpecialCategory("health")
SpecialCategory.SexLifeOrOrientation = SpecialCategory("sex_life_or_orientation")


class SpecialCondition(_Choice):
    """Art. 9(2) condition permitting processing of special-category data."""

    ExplicitConsent: SpecialCondition
    Employment: SpecialCondition
    VitalInterests: SpecialCondition
    NotForProfit: SpecialCondition
    MadePublic: SpecialCondition
    LegalClaims: SpecialCondition
    SubstantialPublicInterest: SpecialCondition
    HealthOrSocialCare: SpecialCondition
    PublicHealth: SpecialCondition
    ArchivingOrResearch: SpecialCondition


SpecialCondition.ExplicitConsent = SpecialCondition("explicit_consent")
SpecialCondition.Employment = SpecialCondition("employment")
SpecialCondition.VitalInterests = SpecialCondition("vital_interests")
SpecialCondition.NotForProfit = SpecialCondition("not_for_profit")
SpecialCondition.MadePublic = SpecialCondition("made_public")
SpecialCondition.LegalClaims = SpecialCondition("legal_claims")
SpecialCondition.SubstantialPublicInterest = SpecialCondition(
    "substantial_public_interest"
)
SpecialCondition.HealthOrSocialCare = SpecialCondition("health_or_social_care")
SpecialCondition.PublicHealth = SpecialCondition("public_health")
SpecialCondition.ArchivingOrResearch = SpecialCondition("archiving_or_research")


class Transfer(_Choice):
    """Chapter V third-country transfer safeguard (GDPR and UK GDPR)."""

    Adequacy: Transfer
    BindingCorporateRules: Transfer
    StandardClauses: Transfer
    CodeOfConduct: Transfer
    Certification: Transfer
    AuthorisedClauses: Transfer
    Idta: Transfer
    Addendum: Transfer
    Derogation: Transfer


Transfer.Adequacy = Transfer("adequacy")
Transfer.BindingCorporateRules = Transfer("binding_corporate_rules")
Transfer.StandardClauses = Transfer("standard_clauses")
Transfer.CodeOfConduct = Transfer("code_of_conduct")
Transfer.Certification = Transfer("certification")
Transfer.AuthorisedClauses = Transfer("authorised_clauses")
Transfer.Idta = Transfer("idta")
Transfer.Addendum = Transfer("addendum")
Transfer.Derogation = Transfer("derogation")


class HoldGround(_Choice):
    """Art. 17(3) exception ground keeping personal data past erasure."""

    Expression: HoldGround
    LegalObligation: HoldGround
    PublicHealth: HoldGround
    ArchivingOrResearch: HoldGround
    LegalClaims: HoldGround


HoldGround.Expression = HoldGround("expression")
HoldGround.LegalObligation = HoldGround("legal_obligation")
HoldGround.PublicHealth = HoldGround("public_health")
HoldGround.ArchivingOrResearch = HoldGround("archiving_or_research")
HoldGround.LegalClaims = HoldGround("legal_claims")


class RestrictedGround(_Choice):
    """Art. 18(2) ground for continuing processing while a subject is restricted."""

    Consent: RestrictedGround
    LegalClaims: RestrictedGround
    OthersRights: RestrictedGround
    PublicInterest: RestrictedGround


RestrictedGround.Consent = RestrictedGround("consent")
RestrictedGround.LegalClaims = RestrictedGround("legal_claims")
RestrictedGround.OthersRights = RestrictedGround("others_rights")
RestrictedGround.PublicInterest = RestrictedGround("public_interest")


@dataclass(frozen=True, slots=True)
class AutomatedGround:
    """Art. 22(2) ground for automated individual decision-making."""

    _kind: str | None = None
    _law: str | None = None

    Contract: ClassVar[AutomatedGround]
    ExplicitConsent: ClassVar[AutomatedGround]

    @staticmethod
    def authorised_by_law(law: str) -> AutomatedGround:
        if type(law) is not str:
            raise TypeError("authorised_by_law takes a string naming the law")
        return AutomatedGround(_kind=None, _law=law)


AutomatedGround.Contract = AutomatedGround(_kind="contract", _law=None)
AutomatedGround.ExplicitConsent = AutomatedGround(_kind="explicit_consent", _law=None)


@dataclass(frozen=True, slots=True)
class CriminalAuthority:
    """Art. 10 authority for processing criminal conviction/offence data."""

    _kind: str | None = None
    _law: str | None = None

    OfficialAuthority: ClassVar[CriminalAuthority]

    @staticmethod
    def authorised_by_law(law: str) -> CriminalAuthority:
        if type(law) is not str:
            raise TypeError("authorised_by_law takes a string naming the law")
        return CriminalAuthority(_kind=None, _law=law)


CriminalAuthority.OfficialAuthority = CriminalAuthority(
    _kind="official_authority", _law=None
)


# ---------------------------------------------------------------------------
# Fact records passed via gdpr=... / uk_gdpr=...
# ---------------------------------------------------------------------------


@dataclass(frozen=True, slots=True)
class Recipient:
    """GDPR / UK GDPR facts for a recipient (Chapter V transfers)."""

    transfers: Sequence[tuple[str, Transfer]] = ()
    organisation: Transfer | None = None

    def _to_json(self, *, uk: bool) -> str:
        pairs: list[tuple[str, str]] = []
        for entry in self.transfers:
            if not isinstance(entry, (tuple, list)) or len(entry) != 2:
                raise TypeError(
                    "transfers must be a sequence of (country, Transfer) pairs"
                )
            country, safeguard = entry
            if type(country) is not str or not isinstance(safeguard, Transfer):
                raise TypeError(
                    "each transfer must be (country: str, safeguard: gdpr.Transfer)"
                )
            pairs.append((country, safeguard._value))
        org: str | None = None
        if self.organisation is not None:
            if not isinstance(self.organisation, Transfer):
                raise TypeError("organisation must be a gdpr.Transfer")
            org = self.organisation._value
        return p._gdpr_recipient_facts(pairs, org, uk)


@dataclass(frozen=True, slots=True)
class Activity:
    """GDPR / UK GDPR facts for a processing activity."""

    basis: Basis | None = None
    special: SpecialCondition | None = None
    criminal: CriminalAuthority | None = None
    direct_marketing: bool | None = None
    automated: AutomatedGround | None = None
    restricted: RestrictedGround | None = None

    def _to_json(self, *, uk: bool) -> str:
        if self.basis is not None and not isinstance(self.basis, Basis):
            raise TypeError("basis must be a gdpr.Basis")
        if self.special is not None and not isinstance(self.special, SpecialCondition):
            raise TypeError("special must be a gdpr.SpecialCondition")
        if self.criminal is not None and not isinstance(
            self.criminal, CriminalAuthority
        ):
            raise TypeError("criminal must be a gdpr.CriminalAuthority")
        if (
            self.direct_marketing is not None
            and type(self.direct_marketing) is not bool
        ):
            raise TypeError("direct_marketing must be a bool")
        if self.automated is not None and not isinstance(
            self.automated, AutomatedGround
        ):
            raise TypeError("automated must be a gdpr.AutomatedGround")
        if self.restricted is not None and not isinstance(
            self.restricted, RestrictedGround
        ):
            raise TypeError("restricted must be a gdpr.RestrictedGround")
        return p._gdpr_activity_facts(
            None if self.basis is None else self.basis._value,
            None if self.special is None else self.special._value,
            None if self.criminal is None else self.criminal._kind,
            None if self.criminal is None else self.criminal._law,
            self.direct_marketing,
            None if self.automated is None else self.automated._kind,
            None if self.automated is None else self.automated._law,
            None if self.restricted is None else self.restricted._value,
            uk,
        )


@dataclass(frozen=True, slots=True)
class Category:
    """GDPR / UK GDPR facts for a personal-data category."""

    special: SpecialCategory | None = None
    criminal: bool = False

    def _to_json(self) -> str:
        if self.special is not None and not isinstance(self.special, SpecialCategory):
            raise TypeError("special must be a gdpr.SpecialCategory")
        if type(self.criminal) is not bool:
            raise TypeError("criminal must be a bool")
        return p._gdpr_category_facts(
            None if self.special is None else self.special._value,
            self.criminal,
        )


@dataclass(frozen=True, slots=True)
class Hold:
    """GDPR / UK GDPR facts for a legal hold (Art. 17(3))."""

    ground: HoldGround | None = None

    def _to_json(self) -> str:
        if self.ground is not None and not isinstance(self.ground, HoldGround):
            raise TypeError("ground must be a gdpr.HoldGround")
        return p._gdpr_hold_facts(None if self.ground is None else self.ground._value)


# ---------------------------------------------------------------------------
# Frozen report dataclasses (Art. 30(1), Art. 30(2), Art. 20(1))
# ---------------------------------------------------------------------------


@dataclass(frozen=True, slots=True)
class Ground:
    """An Art. 10 or Art. 22(2) ground as reported in Art. 30(1) records."""

    kind: str
    law: str | None = None


@dataclass(frozen=True, slots=True)
class SubjectEntry:
    """One category of data subjects in an Art. 30(1) activity record."""

    name: str
    label: str


@dataclass(frozen=True, slots=True)
class CategoryKind:
    """Whether a category is ordinary, special (Art. 9), or criminal (Art. 10)."""

    kind: str
    category: str | None = None


@dataclass(frozen=True, slots=True)
class HoldRecord:
    """Hold keeping a category past erasure, with its Art. 17(3) ground."""

    name: str
    label: str
    ground: str


@dataclass(frozen=True, slots=True)
class RetentionRecord:
    """Retention and erasure time limit in an Art. 30(1) record."""

    limit: str
    erasure: str
    kept_pseudonymised: bool
    note: str | None = None
    hold: HoldRecord | None = None


@dataclass(frozen=True, slots=True)
class ColumnRecord:
    """One table column holding a category in an Art. 30(1) record."""

    schema: str
    table: str
    column: str
    field: str


@dataclass(frozen=True, slots=True)
class CategoryRecord:
    """One personal-data category in an Art. 30(1) controller record."""

    name: str
    label: str
    kind: CategoryKind
    source: str
    retention: RetentionRecord
    columns: tuple[ColumnRecord, ...]


@dataclass(frozen=True, slots=True)
class TransferRecord:
    """One third-country transfer and Chapter V safeguard."""

    country: str
    safeguard: str


@dataclass(frozen=True, slots=True)
class RecipientRecord:
    """One recipient with its Chapter V transfers."""

    name: str
    label: str
    kind: str
    countries: tuple[str, ...]
    transfers: tuple[TransferRecord, ...]
    organisation: str | None = None


@dataclass(frozen=True, slots=True)
class ActivityRecord:
    """One controller processing activity in an Art. 30(1) record."""

    name: str
    label: str
    purposes: tuple[str, ...]
    basis: str
    special: str | None
    criminal: Ground | None
    automated_decisions: tuple[str, ...]
    automated: Ground | None
    direct_marketing: bool
    subjects: tuple[SubjectEntry, ...]
    categories: tuple[CategoryRecord, ...]
    recipients: tuple[RecipientRecord, ...]


@dataclass(frozen=True, slots=True)
class RegimeRecords:
    """One GDPR regime's Art. 30(1) controller record."""

    regime: str
    activities: tuple[ActivityRecord, ...]


@dataclass(frozen=True, slots=True)
class Records:
    """Art. 30(1) controller records of processing activities."""

    regimes: tuple[RegimeRecords, ...]
    markdown: str

    def regime(self, name: str) -> RegimeRecords | None:
        return next((r for r in self.regimes if r.regime == name), None)

    def __str__(self) -> str:
        return self.markdown


@dataclass(frozen=True, slots=True)
class ProcessorCategoryRecord:
    """One personal-data category in an Art. 30(2) processor record."""

    name: str
    label: str
    kind: CategoryKind
    source: str


@dataclass(frozen=True, slots=True)
class ProcessorActivityRecord:
    """One processor activity in an Art. 30(2) processor record."""

    name: str
    label: str
    purposes: tuple[str, ...]
    categories: tuple[ProcessorCategoryRecord, ...]
    recipients: tuple[RecipientRecord, ...]


@dataclass(frozen=True, slots=True)
class CustomerProcessorSection:
    """One customer's section of an Art. 30(2) processor record."""

    customer: Customer
    activities: tuple[ProcessorActivityRecord, ...]


@dataclass(frozen=True, slots=True)
class RegimeProcessorRecords:
    """One GDPR regime's Art. 30(2) processor record."""

    regime: str
    sections: tuple[CustomerProcessorSection, ...]


@dataclass(frozen=True, slots=True)
class ProcessorRecords:
    """Art. 30(2) processor records of processing activities."""

    regimes: tuple[RegimeProcessorRecords, ...]
    markdown: str

    def regime(self, name: str) -> RegimeProcessorRecords | None:
        return next((r for r in self.regimes if r.regime == name), None)

    def __str__(self) -> str:
        return self.markdown


def _parse_ground(raw: dict[str, Any] | None) -> Ground | None:
    if raw is None:
        return None
    return Ground(kind=raw["kind"], law=raw.get("law"))


def _parse_category_kind(raw: dict[str, Any]) -> CategoryKind:
    return CategoryKind(kind=raw["kind"], category=raw.get("category"))


def _parse_recipient(raw: dict[str, Any]) -> RecipientRecord:
    return RecipientRecord(
        name=raw["name"],
        label=raw["label"],
        kind=raw["kind"],
        countries=tuple(raw["countries"]),
        transfers=tuple(
            TransferRecord(country=t["country"], safeguard=t["safeguard"])
            for t in raw["transfers"]
        ),
        organisation=raw.get("organisation"),
    )


def _parse_retention(raw: dict[str, Any]) -> RetentionRecord:
    hold_raw = raw.get("hold")
    hold = (
        None
        if hold_raw is None
        else HoldRecord(
            name=hold_raw["name"],
            label=hold_raw["label"],
            ground=hold_raw["ground"],
        )
    )
    return RetentionRecord(
        limit=raw["limit"],
        erasure=raw["erasure"],
        kept_pseudonymised=raw["kept_pseudonymised"],
        note=raw.get("note"),
        hold=hold,
    )


# [spec:pgorm:req:bindings.personal-regimes]
# [spec:pgorm:req:python.personal-data]
def records(inventory: Inventory) -> Records:
    """Compute Art. 30(1) controller records from ``inventory``."""
    from .personal.inventory import Inventory as Inv

    if not isinstance(inventory, Inv):
        raise TypeError("gdpr.records takes a pgorm.personal.Inventory")
    raw_json, markdown = p._gdpr_records(inventory._native)
    data = json.loads(raw_json)
    regimes = tuple(
        RegimeRecords(
            regime=r["regime"],
            activities=tuple(
                ActivityRecord(
                    name=a["name"],
                    label=a["label"],
                    purposes=tuple(a["purposes"]),
                    basis=a["basis"],
                    special=a.get("special"),
                    criminal=_parse_ground(a.get("criminal")),
                    automated_decisions=tuple(a.get("automated_decisions", ())),
                    automated=_parse_ground(a.get("automated")),
                    direct_marketing=a["direct_marketing"],
                    subjects=tuple(
                        SubjectEntry(name=s["name"], label=s["label"])
                        for s in a["subjects"]
                    ),
                    categories=tuple(
                        CategoryRecord(
                            name=c["name"],
                            label=c["label"],
                            kind=_parse_category_kind(c["kind"]),
                            source=c["source"],
                            retention=_parse_retention(c["retention"]),
                            columns=tuple(
                                ColumnRecord(
                                    schema=col["schema"],
                                    table=col["table"],
                                    column=col["column"],
                                    field=col["field"],
                                )
                                for col in c["columns"]
                            ),
                        )
                        for c in a["categories"]
                    ),
                    recipients=tuple(_parse_recipient(rec) for rec in a["recipients"]),
                )
                for a in r["activities"]
            ),
        )
        for r in data["regimes"]
    )
    return Records(regimes=regimes, markdown=markdown)


# [spec:pgorm:req:bindings.personal-regimes]
# [spec:pgorm:req:python.personal-data]
def processor_records(
    inventory: Inventory, customers: Sequence[Customer]
) -> ProcessorRecords:
    """Compute Art. 30(2) processor records from ``inventory`` for ``customers``."""
    from .personal.inventory import Inventory as Inv
    from .personal.reports import Customer as Cust

    if not isinstance(inventory, Inv):
        raise TypeError("gdpr.processor_records takes a pgorm.personal.Inventory")
    items: list[tuple[str, str, str]] = []
    for cust in customers:
        if not isinstance(cust, Cust):
            raise TypeError("customers must be pgorm.personal.Customer instances")
        items.append((cust.name, cust.contact, cust.context))
    raw_json, markdown = p._gdpr_processor_records(inventory._native, items)
    data = json.loads(raw_json)
    regimes = tuple(
        RegimeProcessorRecords(
            regime=r["regime"],
            sections=tuple(
                CustomerProcessorSection(
                    customer=Cust(
                        name=s["customer"]["name"],
                        contact=s["customer"]["contact"],
                        context=s["customer"]["context"],
                    ),
                    activities=tuple(
                        ProcessorActivityRecord(
                            name=a["name"],
                            label=a["label"],
                            purposes=tuple(a["purposes"]),
                            categories=tuple(
                                ProcessorCategoryRecord(
                                    name=c["name"],
                                    label=c["label"],
                                    kind=_parse_category_kind(c["kind"]),
                                    source=c["source"],
                                )
                                for c in a["categories"]
                            ),
                            recipients=tuple(
                                _parse_recipient(rec) for rec in a["recipients"]
                            ),
                        )
                        for a in s["activities"]
                    ),
                )
                for s in r["sections"]
            ),
        )
        for r in data["regimes"]
    )
    return ProcessorRecords(regimes=regimes, markdown=markdown)


# [spec:pgorm:req:bindings.personal-regimes]
# [spec:pgorm:req:python.personal-data]
def portable(export: SubjectExport) -> SubjectExport:
    """Filter ``export`` to fields portable under Art. 20(1)."""
    from .personal.reports import SubjectExport as Exp
    from .personal.reports import _subject_export_from_native

    if not isinstance(export, Exp) or export._native is None:
        raise TypeError(
            "gdpr.portable takes a SubjectExport returned by Inventory.export"
        )
    filtered_native = p._gdpr_portable(export._native)
    return _subject_export_from_native(filtered_native)


__all__ = [
    "GDPR",
    "UK_GDPR",
    "Activity",
    "ActivityRecord",
    "AutomatedGround",
    "Basis",
    "Category",
    "CategoryKind",
    "CategoryRecord",
    "ColumnRecord",
    "CriminalAuthority",
    "CustomerProcessorSection",
    "Ground",
    "Hold",
    "HoldGround",
    "HoldRecord",
    "ProcessorActivityRecord",
    "ProcessorCategoryRecord",
    "ProcessorRecords",
    "Recipient",
    "RecipientRecord",
    "Records",
    "RegimeProcessorRecords",
    "RegimeRecords",
    "RestrictedGround",
    "RetentionRecord",
    "SpecialCategory",
    "SpecialCondition",
    "SubjectEntry",
    "Transfer",
    "TransferRecord",
    "portable",
    "processor_records",
    "records",
]
