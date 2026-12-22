"""Australian Privacy Principles (APP) personal-data regime."""

from __future__ import annotations

import json
from collections.abc import Mapping, Sequence
from dataclasses import dataclass
from types import MappingProxyType
from typing import TYPE_CHECKING, Any, ClassVar

from . import _native as p
from .personal.regime import BuiltInRegime

if TYPE_CHECKING:
    from .personal.inventory import Inventory
    from .personal.reports import ReportRetention

# [spec:pgorm:req:bindings.personal-regimes]
# [spec:pgorm:req:python.personal-data]
APP = BuiltInRegime("app")


@dataclass(frozen=True, slots=True)
class _Choice:
    _value: str

    def __repr__(self) -> str:
        return f"{type(self).__name__}({self._value!r})"


class OverseasGround(_Choice):
    """APP 8 ground for disclosing personal information outside Australia."""

    ReasonableSteps: OverseasGround
    SimilarLaw: OverseasGround
    Consent: OverseasGround
    AuthorisedByLaw: OverseasGround
    PermittedGeneralSituation: OverseasGround
    InternationalAgreement: OverseasGround
    Enforcement: OverseasGround


OverseasGround.ReasonableSteps = OverseasGround("reasonable_steps")
OverseasGround.SimilarLaw = OverseasGround("similar_law")
OverseasGround.Consent = OverseasGround("consent")
OverseasGround.AuthorisedByLaw = OverseasGround("authorised_by_law")
OverseasGround.PermittedGeneralSituation = OverseasGround("permitted_general_situation")
OverseasGround.InternationalAgreement = OverseasGround("international_agreement")
OverseasGround.Enforcement = OverseasGround("enforcement")


class Relation(_Choice):
    """APP 6.2(a) relation for a reasonably expected secondary purpose."""

    Related: Relation
    DirectlyRelated: Relation


Relation.Related = Relation("related")
Relation.DirectlyRelated = Relation("directly_related")


@dataclass(frozen=True, slots=True)
class Purpose:
    """APP 6 ground for using or disclosing personal information."""

    _value: str
    _relation: str | None = None

    Primary: ClassVar[Purpose]
    Consent: ClassVar[Purpose]
    AuthorisedByLaw: ClassVar[Purpose]
    PermittedGeneralSituation: ClassVar[Purpose]
    PermittedHealthSituation: ClassVar[Purpose]
    Enforcement: ClassVar[Purpose]

    @staticmethod
    def expected(relation: Relation) -> Purpose:
        if not isinstance(relation, Relation):
            raise TypeError("Purpose.expected takes an app.Relation")
        return Purpose(_value="expected", _relation=relation._value)


Purpose.Primary = Purpose("primary")
Purpose.Consent = Purpose("consent")
Purpose.AuthorisedByLaw = Purpose("authorised_by_law")
Purpose.PermittedGeneralSituation = Purpose("permitted_general_situation")
Purpose.PermittedHealthSituation = Purpose("permitted_health_situation")
Purpose.Enforcement = Purpose("enforcement")


class SensitiveKind(_Choice):
    """s 6(1) Privacy Act 1988 (Cth) kind of sensitive information."""

    RacialOrEthnicOrigin: SensitiveKind
    PoliticalOpinions: SensitiveKind
    PoliticalAssociation: SensitiveKind
    ReligiousBeliefs: SensitiveKind
    PhilosophicalBeliefs: SensitiveKind
    ProfessionalOrTradeAssociation: SensitiveKind
    TradeUnion: SensitiveKind
    SexualOrientationOrPractices: SensitiveKind
    CriminalRecord: SensitiveKind
    Health: SensitiveKind
    Genetic: SensitiveKind
    BiometricForVerification: SensitiveKind
    BiometricTemplate: SensitiveKind


SensitiveKind.RacialOrEthnicOrigin = SensitiveKind("racial_or_ethnic_origin")
SensitiveKind.PoliticalOpinions = SensitiveKind("political_opinions")
SensitiveKind.PoliticalAssociation = SensitiveKind("political_association")
SensitiveKind.ReligiousBeliefs = SensitiveKind("religious_beliefs")
SensitiveKind.PhilosophicalBeliefs = SensitiveKind("philosophical_beliefs")
SensitiveKind.ProfessionalOrTradeAssociation = SensitiveKind(
    "professional_or_trade_association"
)
SensitiveKind.TradeUnion = SensitiveKind("trade_union")
SensitiveKind.SexualOrientationOrPractices = SensitiveKind(
    "sexual_orientation_or_practices"
)
SensitiveKind.CriminalRecord = SensitiveKind("criminal_record")
SensitiveKind.Health = SensitiveKind("health")
SensitiveKind.Genetic = SensitiveKind("genetic")
SensitiveKind.BiometricForVerification = SensitiveKind("biometric_for_verification")
SensitiveKind.BiometricTemplate = SensitiveKind("biometric_template")


@dataclass(frozen=True, slots=True)
class SensitiveCollection:
    """APP 3.3 / 3.4 collection ground for sensitive information."""

    _exception: str | None = None

    Consent: ClassVar[SensitiveCollection]

    @staticmethod
    def exception(reason: str) -> SensitiveCollection:
        if type(reason) is not str:
            raise TypeError("SensitiveCollection.exception takes a str")
        return SensitiveCollection(_exception=reason)


SensitiveCollection.Consent = SensitiveCollection(_exception=None)


class CollectedFrom(_Choice):
    """APP 3.6 ground for collecting personal information from a third party."""

    Consent: CollectedFrom
    AuthorisedByLaw: CollectedFrom
    Impracticable: CollectedFrom


CollectedFrom.Consent = CollectedFrom("consent")
CollectedFrom.AuthorisedByLaw = CollectedFrom("authorised_by_law")
CollectedFrom.Impracticable = CollectedFrom("impracticable")


class HoldReason(_Choice):
    """APP 11.2 reason keeping personal information past erasure."""

    RequiredByLaw: HoldReason
    CommonwealthRecord: HoldReason


HoldReason.RequiredByLaw = HoldReason("required_by_law")
HoldReason.CommonwealthRecord = HoldReason("commonwealth_record")


# ---------------------------------------------------------------------------
# Fact records passed via app=...
# ---------------------------------------------------------------------------


@dataclass(frozen=True, slots=True)
class Recipient:
    """APP facts for a recipient (APP 8 overseas disclosures)."""

    overseas: Sequence[tuple[str, OverseasGround]] = ()

    def _to_json(self) -> str:
        pairs: list[tuple[str, str]] = []
        for entry in self.overseas:
            if not isinstance(entry, (tuple, list)) or len(entry) != 2:
                raise TypeError(
                    "overseas must be a sequence of (country, app.OverseasGround) pairs"
                )
            country, ground = entry
            if type(country) is not str or not isinstance(ground, OverseasGround):
                raise TypeError(
                    "each overseas entry must be (country: str, ground: app.OverseasGround)"
                )
            pairs.append((country, ground._value))
        return p._app_recipient_facts(pairs)


@dataclass(frozen=True, slots=True)
class Activity:
    """APP facts for a processing activity (APP 6 and APP 7)."""

    purpose: Purpose | None = None
    direct_marketing: bool | None = None

    def _to_json(self) -> str:
        if self.purpose is not None and not isinstance(self.purpose, Purpose):
            raise TypeError("purpose must be an app.Purpose")
        if (
            self.direct_marketing is not None
            and type(self.direct_marketing) is not bool
        ):
            raise TypeError("direct_marketing must be a bool")
        return p._app_activity_facts(
            None if self.purpose is None else self.purpose._value,
            None if self.purpose is None else self.purpose._relation,
            self.direct_marketing,
        )


@dataclass(frozen=True, slots=True)
class Category:
    """APP facts for a personal-data category (s 6(1), APP 3.3–3.6)."""

    sensitive: SensitiveKind | None = None
    sensitive_collection: SensitiveCollection | None = None
    collected_from: CollectedFrom | None = None

    def _to_json(self) -> str:
        if self.sensitive is not None and not isinstance(self.sensitive, SensitiveKind):
            raise TypeError("sensitive must be an app.SensitiveKind")
        if self.sensitive_collection is not None and not isinstance(
            self.sensitive_collection, SensitiveCollection
        ):
            raise TypeError("sensitive_collection must be an app.SensitiveCollection")
        if self.collected_from is not None and not isinstance(
            self.collected_from, CollectedFrom
        ):
            raise TypeError("collected_from must be an app.CollectedFrom")
        return p._app_category_facts(
            None if self.sensitive is None else self.sensitive._value,
            self.sensitive_collection is not None,
            None
            if self.sensitive_collection is None
            else self.sensitive_collection._exception,
            None if self.collected_from is None else self.collected_from._value,
        )


@dataclass(frozen=True, slots=True)
class Hold:
    """APP facts for a legal hold (APP 11.2)."""

    reason: HoldReason | None = None

    def _to_json(self) -> str:
        if self.reason is not None and not isinstance(self.reason, HoldReason):
            raise TypeError("reason must be an app.HoldReason")
        return p._app_hold_facts(None if self.reason is None else self.reason._value)


# ---------------------------------------------------------------------------
# Frozen report dataclasses (APP 1 privacy policy facts)
# ---------------------------------------------------------------------------


@dataclass(frozen=True, slots=True)
class PolicyTable:
    schema: str
    table: str


@dataclass(frozen=True, slots=True)
class PolicyHold:
    name: str
    label: str
    reason: str


@dataclass(frozen=True, slots=True)
class PolicyCategory:
    name: str
    label: str
    sensitive: str | None
    sensitive_collection: Any
    source: str
    collected_from: str | None
    tables: tuple[PolicyTable, ...]
    activities: tuple[str, ...]
    purposes: tuple[str, ...]
    retention: ReportRetention
    erasure: str
    disposal: str
    hold: PolicyHold | None


@dataclass(frozen=True, slots=True)
class PolicyActivity:
    name: str
    label: str
    purposes: tuple[str, ...]
    app6_purpose: Any
    direct_marketing: bool
    gate: str
    categories: tuple[str, ...]


@dataclass(frozen=True, slots=True)
class PolicyOverseasRecipient:
    name: str
    label: str
    kind: str
    overseas: Mapping[str, str]


@dataclass(frozen=True, slots=True)
class OverseasDisclosure:
    likely: bool
    countries: tuple[str, ...]
    recipients: tuple[PolicyOverseasRecipient, ...]


@dataclass(frozen=True, slots=True)
class PolicyChoiceActivity:
    name: str
    label: str
    direct_marketing: bool
    purposes: tuple[str, ...]


@dataclass(frozen=True, slots=True)
class PolicyChoices:
    stopped_by_opt_out: tuple[PolicyChoiceActivity, ...]
    started_by_consent: tuple[PolicyChoiceActivity, ...]


@dataclass(frozen=True, slots=True)
class PolicyDecisionCategory:
    name: str
    label: str
    sensitive: str | None = None


@dataclass(frozen=True, slots=True)
class PolicyAutomatedDecision:
    decision: str
    activities: tuple[str, ...]
    categories: tuple[PolicyDecisionCategory, ...]


@dataclass(frozen=True, slots=True)
class PolicyFacts:
    """APP 1 privacy policy facts computed from an inventory."""

    categories: tuple[PolicyCategory, ...]
    purposes: tuple[str, ...]
    activities: tuple[PolicyActivity, ...]
    overseas: OverseasDisclosure
    choices: PolicyChoices
    automated_decisions: tuple[PolicyAutomatedDecision, ...]
    markdown: str

    def __str__(self) -> str:
        return self.markdown


# [spec:pgorm:req:bindings.personal-regimes]
# [spec:pgorm:req:python.personal-data]
def policy_facts(inventory: Inventory) -> PolicyFacts:
    """Compute APP 1 privacy policy facts from ``inventory``."""
    from .personal.inventory import Inventory as Inv
    from .personal.reports import _parse_report_retention

    if not isinstance(inventory, Inv):
        raise TypeError("app.policy_facts takes a pgorm.personal.Inventory")
    raw_json, markdown = p._app_policy_facts(inventory._native)
    data = json.loads(raw_json)
    return PolicyFacts(
        categories=tuple(
            PolicyCategory(
                name=c["name"],
                label=c["label"],
                sensitive=c.get("sensitive"),
                sensitive_collection=c.get("sensitive_collection"),
                source=c["source"],
                collected_from=c.get("collected_from"),
                tables=tuple(
                    PolicyTable(schema=t["schema"], table=t["table"])
                    for t in c["tables"]
                ),
                activities=tuple(c["activities"]),
                purposes=tuple(c["purposes"]),
                retention=_parse_report_retention(c["retention"]),
                erasure=c["erasure"],
                disposal=c["disposal"],
                hold=(
                    None
                    if c.get("hold") is None
                    else PolicyHold(
                        name=c["hold"]["name"],
                        label=c["hold"]["label"],
                        reason=c["hold"]["reason"],
                    )
                ),
            )
            for c in data["categories"]
        ),
        purposes=tuple(data["purposes"]),
        activities=tuple(
            PolicyActivity(
                name=a["name"],
                label=a["label"],
                purposes=tuple(a["purposes"]),
                app6_purpose=a["app6_purpose"],
                direct_marketing=a["direct_marketing"],
                gate=a["gate"],
                categories=tuple(a["categories"]),
            )
            for a in data["activities"]
        ),
        overseas=OverseasDisclosure(
            likely=data["overseas"]["likely"],
            countries=tuple(data["overseas"]["countries"]),
            recipients=tuple(
                PolicyOverseasRecipient(
                    name=r["name"],
                    label=r["label"],
                    kind=r["kind"],
                    overseas=MappingProxyType(dict(r["overseas"])),
                )
                for r in data["overseas"]["recipients"]
            ),
        ),
        choices=PolicyChoices(
            stopped_by_opt_out=tuple(
                PolicyChoiceActivity(
                    name=a["name"],
                    label=a["label"],
                    direct_marketing=a["direct_marketing"],
                    purposes=tuple(a["purposes"]),
                )
                for a in data["choices"]["stopped_by_opt_out"]
            ),
            started_by_consent=tuple(
                PolicyChoiceActivity(
                    name=a["name"],
                    label=a["label"],
                    direct_marketing=a["direct_marketing"],
                    purposes=tuple(a["purposes"]),
                )
                for a in data["choices"]["started_by_consent"]
            ),
        ),
        automated_decisions=tuple(
            PolicyAutomatedDecision(
                decision=d["decision"],
                activities=tuple(d["activities"]),
                categories=tuple(
                    PolicyDecisionCategory(
                        name=cat["name"],
                        label=cat["label"],
                        sensitive=cat.get("sensitive"),
                    )
                    for cat in d["categories"]
                ),
            )
            for d in data["automated_decisions"]
        ),
        markdown=markdown,
    )


__all__ = [
    "APP",
    "Activity",
    "Category",
    "CollectedFrom",
    "Hold",
    "HoldReason",
    "OverseasDisclosure",
    "OverseasGround",
    "PolicyActivity",
    "PolicyAutomatedDecision",
    "PolicyCategory",
    "PolicyChoiceActivity",
    "PolicyChoices",
    "PolicyDecisionCategory",
    "PolicyFacts",
    "PolicyHold",
    "PolicyOverseasRecipient",
    "PolicyTable",
    "Purpose",
    "Recipient",
    "Relation",
    "SensitiveCollection",
    "SensitiveKind",
    "policy_facts",
]
