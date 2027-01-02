from typing import Any, Never

from ._expressions import Condition
from ._models import _ScopeContext
from ._native import Join, Table
from ._personal_inventory import _Inventory, _SubjectExport
from ._pipeline_builder import Pipeline

class _ModelGate:
    def __init__(self, _native_only: Never, /) -> None: ...
    @staticmethod
    def of(
        table: dict[str, Any],
        relations: list[dict[str, Any]],
        via_targets: list[tuple[dict[str, Any], list[dict[str, Any]]]],
    ) -> _ModelGate | None: ...
    @property
    def is_gated(self) -> bool: ...
    def check_context(self, /, cx: _ScopeContext | None) -> None: ...
    def gate_condition(
        self, /, cx: _ScopeContext | None, qualifier: str
    ) -> Condition | None: ...
    def join_condition(
        self, /, cx: _ScopeContext | None, qualifier: str
    ) -> Condition | None: ...
    def filter_pipeline(
        self, /, pipeline: Pipeline, cx: _ScopeContext | None, qualifier: str
    ) -> Pipeline: ...
    def join_pipeline(
        self,
        /,
        pipeline: Pipeline,
        table: Table,
        on: Any,
        kind: Join,
        cx: _ScopeContext | None,
        qualifier: str,
        with_binder: bool = ...,
    ) -> Pipeline: ...
    def check_whole_model(self, /, cx: _ScopeContext | None) -> None: ...
    def check_columns(self, /, cx: _ScopeContext | None, columns: list[str]) -> None: ...

def _gdpr_recipient_facts(
    transfers: list[tuple[str, str]], organisation: str | None, uk: bool
) -> str: ...
def _gdpr_activity_facts(
    basis: str | None,
    special: str | None,
    criminal_kind: str | None,
    criminal_law: str | None,
    direct_marketing: bool | None,
    automated_kind: str | None,
    automated_law: str | None,
    restricted: str | None,
    uk: bool,
) -> str: ...
def _gdpr_category_facts(special: str | None, criminal: bool) -> str: ...
def _gdpr_hold_facts(ground: str | None) -> str: ...
def _ccpa_recipient_facts(kind: str | None) -> str: ...
def _ccpa_activity_facts(
    business_purposes: list[str],
    commercial_purposes: list[str],
    sold: bool | None,
    shared: bool | None,
    sensitive_use: str | None,
    significant_decisions: list[tuple[str, str]],
    appeal: bool,
) -> str: ...
def _ccpa_category_facts(
    category: str | None,
    sensitive: str | None,
    retention_criteria: str | None,
) -> str: ...
def _ccpa_hold_facts(exception: str | None) -> str: ...
def _app_recipient_facts(overseas: list[tuple[str, str]]) -> str: ...
def _app_activity_facts(
    purpose: str | None,
    expected_relation: str | None,
    direct_marketing: bool | None,
) -> str: ...
def _app_category_facts(
    sensitive: str | None,
    has_sensitive_collection: bool,
    sensitive_collection_exception: str | None,
    collected_from: str | None,
) -> str: ...
def _app_hold_facts(reason: str | None) -> str: ...
def _json_dumps(value: Any) -> str: ...
def _check_purpose_sql(
    entries: list[tuple[_ModelGate, str | None, _ScopeContext | None]], sql: str
) -> None: ...
def _format_record_text(
    type_name: str, fields: list[tuple[str, str | None, str]]
) -> str: ...
def _gdpr_records(inventory: _Inventory) -> tuple[str, str]: ...
def _gdpr_processor_records(
    inventory: _Inventory, customers: list[tuple[str, str, str]]
) -> tuple[str, str]: ...
def _gdpr_portable(export: _SubjectExport) -> _SubjectExport: ...
def _ccpa_disclosures(inventory: _Inventory) -> tuple[str, str]: ...
def _app_policy_facts(inventory: _Inventory) -> tuple[str, str]: ...
