use pgorm_codegen::{
    Error as CodegenError, FunctionWriterContext, functions_from_sql, parse_functions,
};

fn check_eq<T: PartialEq + std::fmt::Debug>(
    label: &str,
    actual: T,
    expected: T,
) -> Result<(), String> {
    if actual != expected {
        return Err(format!("{label}: expected {expected:?}, got {actual:?}"));
    }
    Ok(())
}

// [spec:pgorm:def:db-fn.codegen/test]
#[test]
fn functions_from_sql_generates_and_refuses_unsupported() -> Result<(), String> {
    struct Observed {
        file_name: String,
        rust_source: String,
        parsed_count: usize,
        out_refused: bool,
        inout_refused: bool,
        variadic_refused: bool,
        polymorphic_refused: bool,
        overload_refused: bool,
    }

    fn produce() -> Result<Observed, String> {
        let ddl = "
            CREATE TABLE ledger (id bigint PRIMARY KEY, company_id bigint NOT NULL, label text NOT NULL);

            CREATE OR REPLACE FUNCTION public.door_read_ledger(
                p_company_id bigint,
                p_limit int
            ) RETURNS TABLE (id bigint, label text)
            LANGUAGE sql SECURITY DEFINER AS $$
                SELECT id, label FROM ledger WHERE company_id = p_company_id LIMIT p_limit
            $$;

            CREATE FUNCTION fn_compute_hash(p_secret text) RETURNS text
            LANGUAGE sql IMMUTABLE AS $$ SELECT p_secret $$;

            CREATE FUNCTION fn_audit_touch(p_company_id bigint, p_note text) RETURNS void
            LANGUAGE sql VOLATILE SECURITY DEFINER AS $$ SELECT 1 $$;

            CREATE FUNCTION fn_all_ids() RETURNS SETOF bigint
            LANGUAGE sql STABLE AS $$ SELECT id FROM ledger $$;
        ";

        let ctx = FunctionWriterContext::new()
            .allow_read_only("public.door_read_ledger")
            .scope_param_name("p_company_id", "CompanyId")
            .redact_param("fn_compute_hash", "p_secret")
            .with_import("crate::scopes::CompanyId");

        let parsed = parse_functions(ddl, &ctx).map_err(|e| e.to_string())?;
        let output = functions_from_sql(ddl, &ctx).map_err(|e| e.to_string())?;
        let file = output
            .files
            .into_iter()
            .next()
            .ok_or_else(|| "expected one generated file".to_owned())?;

        let is_transform_err = |sql: &str| {
            matches!(
                functions_from_sql(sql, &FunctionWriterContext::new()),
                Err(CodegenError::TransformError(_))
            )
        };

        Ok(Observed {
            file_name: file.name,
            rust_source: file.content,
            parsed_count: parsed.len(),
            out_refused: is_transform_err(
                "CREATE FUNCTION bad_out(OUT x int) LANGUAGE sql AS $$ SELECT 1 $$;",
            ),
            inout_refused: is_transform_err(
                "CREATE FUNCTION bad_inout(INOUT x int) LANGUAGE sql AS $$ SELECT x $$;",
            ),
            variadic_refused: is_transform_err(
                "CREATE FUNCTION bad_var(VARIADIC xs int[]) RETURNS int LANGUAGE sql AS $$ SELECT 1 $$;",
            ),
            polymorphic_refused: is_transform_err(
                "CREATE FUNCTION bad_poly(x anyelement) RETURNS anyelement LANGUAGE sql AS $$ SELECT x $$;",
            ),
            overload_refused: is_transform_err(
                "CREATE FUNCTION dup(a int) RETURNS int LANGUAGE sql AS $$ SELECT a $$;
                 CREATE FUNCTION dup(a text) RETURNS text LANGUAGE sql AS $$ SELECT a $$;",
            ),
        })
    }

    fn verify(res: Result<Observed, String>) -> Result<(), String> {
        let Observed {
            file_name,
            rust_source,
            parsed_count,
            out_refused,
            inout_refused,
            variadic_refused,
            polymorphic_refused,
            overload_refused,
        } = res?;

        check_eq("file_name", file_name.as_str(), "functions.rs")?;
        check_eq("parsed_count", parsed_count, 4)?;
        for expected in [
            "pub struct DoorReadLedgerRow",
            "schema = \"public\", name = \"door_read_ledger\", reads, returns = \"rows\"",
            "#[pgorm(scope)] p_company_id: CompanyId",
            "name = \"fn_compute_hash\", reads, returns = \"scalar\"",
            "p_secret: pgorm::Redacted<String>",
            "name = \"fn_audit_touch\", writes, returns = \"void\"",
            "pub struct FnAllIdsRow",
            "name = \"fn_all_ids\", reads, returns = \"rows\"",
        ] {
            if !rust_source.contains(expected) {
                return Err(format!(
                    "generated Rust missing `{expected}`:\n{rust_source}"
                ));
            }
        }
        check_eq("out_refused", out_refused, true)?;
        check_eq("inout_refused", inout_refused, true)?;
        check_eq("variadic_refused", variadic_refused, true)?;
        check_eq("polymorphic_refused", polymorphic_refused, true)?;
        check_eq("overload_refused", overload_refused, true)?;
        Ok(())
    }

    verify(produce())
}
