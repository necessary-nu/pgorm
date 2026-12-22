"""CCPA / CPRA personal-data regime."""

from __future__ import annotations

import json
from collections.abc import Sequence
from dataclasses import dataclass
from typing import TYPE_CHECKING, Any

from . import _native as p
from .personal.regime import BuiltInRegime

if TYPE_CHECKING:
    from .personal.inventory import Inventory

# [spec:pgorm:req:bindings.personal-regimes]
# [spec:pgorm:req:python.personal-data]
CCPA = BuiltInRegime("ccpa")


@dataclass(frozen=True, slots=True)
class _Choice:
    _value: str

    def __repr__(self) -> str:
        return f"{type(self).__name__}({self._value!r})"


class RecipientKind(_Choice):
    """CCPA recipient classification."""

    ServiceProvider: RecipientKind
    Contractor: RecipientKind
    ThirdParty: RecipientKind


RecipientKind.ServiceProvider = RecipientKind("service_provider")
RecipientKind.Contractor = RecipientKind("contractor")
RecipientKind.ThirdParty = RecipientKind("third_party")


class BusinessPurpose(_Choice):
    """Statutory §1798.140 business purpose."""

    Auditing: BusinessPurpose
    Security: BusinessPurpose
    Debugging: BusinessPurpose
    ShortTermTransient: BusinessPurpose
    PerformingServices: BusinessPurpose
    AdvertisingAndMarketing: BusinessPurpose
    InternalResearch: BusinessPurpose
    QualityAndSafety: BusinessPurpose


BusinessPurpose.Auditing = BusinessPurpose("auditing")
BusinessPurpose.Security = BusinessPurpose("security")
BusinessPurpose.Debugging = BusinessPurpose("debugging")
BusinessPurpose.ShortTermTransient = BusinessPurpose("short_term_transient")
BusinessPurpose.PerformingServices = BusinessPurpose("performing_services")
BusinessPurpose.AdvertisingAndMarketing = BusinessPurpose("advertising_and_marketing")
BusinessPurpose.InternalResearch = BusinessPurpose("internal_research")
BusinessPurpose.QualityAndSafety = BusinessPurpose("quality_and_safety")


class SensitiveUse(_Choice):
    """§1798.121 sensitive personal information use classification."""

    Permitted: SensitiveUse
    NotInferring: SensitiveUse
    Beyond: SensitiveUse


SensitiveUse.Permitted = SensitiveUse("permitted")
SensitiveUse.NotInferring = SensitiveUse("not_inferring")
SensitiveUse.Beyond = SensitiveUse("beyond")


class SignificantDecision(_Choice):
    """11 CCR §7200 automated decisionmaking technology classification."""

    FinancialOrLending: SignificantDecision
    Housing: SignificantDecision
    Education: SignificantDecision
    Employment: SignificantDecision
    Healthcare: SignificantDecision
    NotSignificant: SignificantDecision


SignificantDecision.FinancialOrLending = SignificantDecision("financial_or_lending")
SignificantDecision.Housing = SignificantDecision("housing")
SignificantDecision.Education = SignificantDecision("education")
SignificantDecision.Employment = SignificantDecision("employment")
SignificantDecision.Healthcare = SignificantDecision("healthcare")
SignificantDecision.NotSignificant = SignificantDecision("not_significant")


class CategoryKind(_Choice):
    """§1798.140(v)(1)(A)–(K) category of personal information."""

    Identifiers: CategoryKind
    CustomerRecords: CategoryKind
    ProtectedClassifications: CategoryKind
    Commercial: CategoryKind
    Biometric: CategoryKind
    InternetActivity: CategoryKind
    Geolocation: CategoryKind
    Sensory: CategoryKind
    Professional: CategoryKind
    Education: CategoryKind
    Inferences: CategoryKind


CategoryKind.Identifiers = CategoryKind("identifiers")
CategoryKind.CustomerRecords = CategoryKind("customer_records")
CategoryKind.ProtectedClassifications = CategoryKind("protected_classifications")
CategoryKind.Commercial = CategoryKind("commercial")
CategoryKind.Biometric = CategoryKind("biometric")
CategoryKind.InternetActivity = CategoryKind("internet_activity")
CategoryKind.Geolocation = CategoryKind("geolocation")
CategoryKind.Sensory = CategoryKind("sensory")
CategoryKind.Professional = CategoryKind("professional")
CategoryKind.Education = CategoryKind("education")
CategoryKind.Inferences = CategoryKind("inferences")


class SensitiveKind(_Choice):
    """§1798.140(ae) kind of sensitive personal information."""

    GovernmentIdentifier: SensitiveKind
    AccountCredentials: SensitiveKind
    PreciseGeolocation: SensitiveKind
    RacialOrEthnicOrigin: SensitiveKind
    CitizenshipOrImmigrationStatus: SensitiveKind
    ReligiousOrPhilosophicalBeliefs: SensitiveKind
    UnionMembership: SensitiveKind
    CommunicationContents: SensitiveKind
    Genetic: SensitiveKind
    Neural: SensitiveKind
    Biometric: SensitiveKind
    Health: SensitiveKind
    SexLifeOrOrientation: SensitiveKind


SensitiveKind.GovernmentIdentifier = SensitiveKind("government_identifier")
SensitiveKind.AccountCredentials = SensitiveKind("account_credentials")
SensitiveKind.PreciseGeolocation = SensitiveKind("precise_geolocation")
SensitiveKind.RacialOrEthnicOrigin = SensitiveKind("racial_or_ethnic_origin")
SensitiveKind.CitizenshipOrImmigrationStatus = SensitiveKind(
    "citizenship_or_immigration_status"
)
SensitiveKind.ReligiousOrPhilosophicalBeliefs = SensitiveKind(
    "religious_or_philosophical_beliefs"
)
SensitiveKind.UnionMembership = SensitiveKind("union_membership")
SensitiveKind.CommunicationContents = SensitiveKind("communication_contents")
SensitiveKind.Genetic = SensitiveKind("genetic")
SensitiveKind.Neural = SensitiveKind("neural")
SensitiveKind.Biometric = SensitiveKind("biometric")
SensitiveKind.Health = SensitiveKind("health")
SensitiveKind.SexLifeOrOrientation = SensitiveKind("sex_life_or_orientation")


class Exception(_Choice):
    """§1798.105(d) deletion exception."""

    Transaction: Exception
    Security: Exception
    Debugging: Exception
    FreeSpeech: Exception
    CalEcpa: Exception
    Research: Exception
    InternalUses: Exception
    LegalObligation: Exception


Exception.Transaction = Exception("transaction")
Exception.Security = Exception("security")
Exception.Debugging = Exception("debugging")
Exception.FreeSpeech = Exception("free_speech")
Exception.CalEcpa = Exception("cal_ecpa")
Exception.Research = Exception("research")
Exception.InternalUses = Exception("internal_uses")
Exception.LegalObligation = Exception("legal_obligation")


# ---------------------------------------------------------------------------
# Fact records passed via ccpa=...
# ---------------------------------------------------------------------------


@dataclass(frozen=True, slots=True)
class Recipient:
    """CCPA facts for a recipient."""

    kind: RecipientKind | None = None

    def _to_json(self) -> str:
        if self.kind is not None and not isinstance(self.kind, RecipientKind):
            raise TypeError("kind must be a ccpa.RecipientKind")
        return p._ccpa_recipient_facts(None if self.kind is None else self.kind._value)


@dataclass(frozen=True, slots=True)
class Activity:
    """CCPA facts for a processing activity."""

    business_purposes: Sequence[BusinessPurpose] = ()
    commercial_purposes: Sequence[str] = ()
    sold: bool | None = None
    shared: bool | None = None
    sensitive_use: SensitiveUse | None = None
    significant_decisions: Sequence[tuple[str, SignificantDecision]] = ()
    appeal: bool = False

    def _to_json(self) -> str:
        business: list[str] = []
        for bp in self.business_purposes:
            if not isinstance(bp, BusinessPurpose):
                raise TypeError(
                    "business_purposes must contain ccpa.BusinessPurpose values"
                )
            business.append(bp._value)
        commercial: list[str] = []
        for cp in self.commercial_purposes:
            if type(cp) is not str:
                raise TypeError("commercial_purposes must contain strings")
            commercial.append(cp)
        if self.sold is not None and type(self.sold) is not bool:
            raise TypeError("sold must be a bool")
        if self.shared is not None and type(self.shared) is not bool:
            raise TypeError("shared must be a bool")
        if self.sensitive_use is not None and not isinstance(
            self.sensitive_use, SensitiveUse
        ):
            raise TypeError("sensitive_use must be a ccpa.SensitiveUse")
        decisions: list[tuple[str, str]] = []
        for entry in self.significant_decisions:
            if not isinstance(entry, (tuple, list)) or len(entry) != 2:
                raise TypeError(
                    "significant_decisions must be a sequence of (decision, SignificantDecision)"
                )
            desc, kind = entry
            if type(desc) is not str or not isinstance(kind, SignificantDecision):
                raise TypeError(
                    "each significant decision must be (str, ccpa.SignificantDecision)"
                )
            decisions.append((desc, kind._value))
        if type(self.appeal) is not bool:
            raise TypeError("appeal must be a bool")
        return p._ccpa_activity_facts(
            business,
            commercial,
            self.sold,
            self.shared,
            None if self.sensitive_use is None else self.sensitive_use._value,
            decisions,
            self.appeal,
        )


@dataclass(frozen=True, slots=True)
class Category:
    """CCPA facts for a personal-data category."""

    category: CategoryKind | None = None
    sensitive: SensitiveKind | None = None
    retention_criteria: str | None = None

    def _to_json(self) -> str:
        if self.category is not None and not isinstance(self.category, CategoryKind):
            raise TypeError("category must be a ccpa.CategoryKind")
        if self.sensitive is not None and not isinstance(self.sensitive, SensitiveKind):
            raise TypeError("sensitive must be a ccpa.SensitiveKind")
        if (
            self.retention_criteria is not None
            and type(self.retention_criteria) is not str
        ):
            raise TypeError("retention_criteria must be a str")
        return p._ccpa_category_facts(
            None if self.category is None else self.category._value,
            None if self.sensitive is None else self.sensitive._value,
            self.retention_criteria,
        )


@dataclass(frozen=True, slots=True)
class Hold:
    """CCPA facts for a legal hold (§1798.105(d))."""

    exception: Exception | None = None

    def _to_json(self) -> str:
        if self.exception is not None and not isinstance(self.exception, Exception):
            raise TypeError("exception must be a ccpa.Exception")
        return p._ccpa_hold_facts(
            None if self.exception is None else self.exception._value
        )


# ---------------------------------------------------------------------------
# Frozen report dataclasses
# ---------------------------------------------------------------------------


@dataclass(frozen=True, slots=True)
class DisclosedRecipient:
    """A recipient reported in CCPA disclosures."""

    name: str
    label: str
    kind: str


@dataclass(frozen=True, slots=True)
class RetentionDisclosure:
    """Retention period or criteria reported under §1798.100(a)(3)."""

    kind: str
    period: str | None = None
    from_: str | None = None
    criteria: str | None = None


@dataclass(frozen=True, slots=True)
class CategoryDisclosure:
    """Disclosures for one declared personal category under CCPA."""

    name: str
    label: str
    category: str
    sensitive: str | None
    sources: tuple[str, ...]
    business_purposes: tuple[str, ...]
    commercial_purposes: tuple[str, ...]
    recipients: tuple[DisclosedRecipient, ...]
    sold: bool
    sold_to: tuple[DisclosedRecipient, ...]
    shared: bool
    shared_with: tuple[DisclosedRecipient, ...]
    retention: RetentionDisclosure
    kept_pseudonymised: bool


@dataclass(frozen=True, slots=True)
class SensitiveDisclosure:
    """Disclosures for one §1798.140(ae) sensitive personal information kind."""

    kind: str
    categories: tuple[str, ...]
    business_purposes: tuple[str, ...]
    commercial_purposes: tuple[str, ...]
    sensitive_uses: tuple[str, ...]


@dataclass(frozen=True, slots=True)
class SignificantDecisionDisclosure:
    """Disclosures for one significant automated decision under 11 CCR §7200+."""

    decision: str
    kind: str
    activity: str
    activity_label: str
    opt_out: bool
    appeal: bool


@dataclass(frozen=True, slots=True)
class Disclosures:
    """CCPA disclosures at collection (§1798.100) and privacy policy (§1798.130)."""

    categories: tuple[CategoryDisclosure, ...]
    sensitive: tuple[SensitiveDisclosure, ...]
    significant_decisions: tuple[SignificantDecisionDisclosure, ...]
    markdown: str

    def __str__(self) -> str:
        return self.markdown


def _parse_disclosed_recipient(raw: dict[str, Any]) -> DisclosedRecipient:
    return DisclosedRecipient(name=raw["name"], label=raw["label"], kind=raw["kind"])


def _parse_retention(raw: dict[str, Any]) -> RetentionDisclosure:
    return RetentionDisclosure(
        kind=raw["kind"],
        period=raw.get("period"),
        from_=raw.get("from"),
        criteria=raw.get("criteria"),
    )


# [spec:pgorm:req:bindings.personal-regimes]
# [spec:pgorm:req:python.personal-data]
def disclosures(inventory: Inventory) -> Disclosures:
    """Compute CCPA disclosures from ``inventory``."""
    from .personal.inventory import Inventory as Inv

    if not isinstance(inventory, Inv):
        raise TypeError("ccpa.disclosures takes a pgorm.personal.Inventory")
    raw_json, markdown = p._ccpa_disclosures(inventory._native)
    data = json.loads(raw_json)
    return Disclosures(
        categories=tuple(
            CategoryDisclosure(
                name=c["name"],
                label=c["label"],
                category=c["category"],
                sensitive=c.get("sensitive"),
                sources=tuple(c["sources"]),
                business_purposes=tuple(c["business_purposes"]),
                commercial_purposes=tuple(c["commercial_purposes"]),
                recipients=tuple(
                    _parse_disclosed_recipient(r) for r in c["recipients"]
                ),
                sold=c["sold"],
                sold_to=tuple(_parse_disclosed_recipient(r) for r in c["sold_to"]),
                shared=c["shared"],
                shared_with=tuple(
                    _parse_disclosed_recipient(r) for r in c["shared_with"]
                ),
                retention=_parse_retention(c["retention"]),
                kept_pseudonymised=c["kept_pseudonymised"],
            )
            for c in data["categories"]
        ),
        sensitive=tuple(
            SensitiveDisclosure(
                kind=s["kind"],
                categories=tuple(s["categories"]),
                business_purposes=tuple(s["business_purposes"]),
                commercial_purposes=tuple(s["commercial_purposes"]),
                sensitive_uses=tuple(s["sensitive_uses"]),
            )
            for s in data["sensitive"]
        ),
        significant_decisions=tuple(
            SignificantDecisionDisclosure(
                decision=d["decision"],
                kind=d["kind"],
                activity=d["activity"],
                activity_label=d["activity_label"],
                opt_out=d["opt_out"],
                appeal=d["appeal"],
            )
            for d in data["significant_decisions"]
        ),
        markdown=markdown,
    )


__all__ = [
    "CCPA",
    "Activity",
    "BusinessPurpose",
    "Category",
    "CategoryDisclosure",
    "CategoryKind",
    "DisclosedRecipient",
    "Disclosures",
    "Exception",
    "Hold",
    "Recipient",
    "RecipientKind",
    "RetentionDisclosure",
    "SensitiveDisclosure",
    "SensitiveKind",
    "SensitiveUse",
    "SignificantDecision",
    "SignificantDecisionDisclosure",
    "disclosures",
]
