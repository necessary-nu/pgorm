def _models_from_sql(
    ddl: str,
    schema_name: str | None,
    unkinded_disjoint: list[tuple[tuple[str | None, str], list[tuple[str | None, str]], str | None]],
) -> str: ...
def _functions_from_sql(
    ddl: str,
    read_only_functions: list[str],
    param_scopes: list[tuple[str, str, str]],
    param_name_scopes: list[tuple[str, str]],
    redacted_params: list[tuple[str, str]],
    redacted_param_names: list[str],
) -> str: ...
