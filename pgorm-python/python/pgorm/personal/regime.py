"""Built-in and custom Python regimes for pgorm's personal-data layer."""

from __future__ import annotations

from dataclasses import dataclass
from typing import TYPE_CHECKING, Any

if TYPE_CHECKING:
    from .reports import InventoryReport


# [spec:pgorm:req:bindings.personal-regimes]
# [spec:pgorm:req:python.personal-data]
@dataclass(frozen=True, slots=True)
class BuiltInRegime:
    """Sentinel for one of pgorm's compiled first-party regimes (`gdpr`,
    `uk_gdpr`, `ccpa`, `app`)."""

    name: str


# [spec:pgorm:req:bindings.personal-regimes]
# [spec:pgorm:req:python.personal-data]
@dataclass(frozen=True, slots=True)
class DeclarationInfo:
    """Metadata of a declaration handed to ``Regime.read_facts``: its kind
    (``"recipient"``, ``"activity"``, ``"category"``, or ``"hold"``), machine
    name, and human-readable label."""

    kind: str
    name: str
    label: str


# [spec:pgorm:req:bindings.personal-regimes]
# [spec:pgorm:req:python.personal-data]
class Regime:
    """Base class for a personal-data regime written in Python.

    Subclasses set ``name`` (lowercase ASCII letters, digits, and ``_``,
    1..=63 bytes) and override ``read_facts`` and ``check``:

    - ``read_facts(self, declaration, facts)`` validates and returns normalized
      JSON-compatible dict facts for a declaration, raising
      ``pgorm.ConstructionError`` on refusal.
    - ``check(self, report)`` inspects the inventory's neutral
      ``InventoryReport`` at build time, raising ``pgorm.ConstructionError`` on
      refusal.

    A custom regime writes no SQL; its reports are ordinary Python functions
    over ``inventory.report()``, ``SubjectExport``, and ``ErasureReport``.
    """

    name: str = ""

    def read_facts(
        self, declaration: DeclarationInfo, facts: dict[str, Any]
    ) -> dict[str, Any]:
        return facts

    def check(self, report: InventoryReport) -> None:
        return None
