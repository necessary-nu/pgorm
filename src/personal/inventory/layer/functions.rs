//! What every function of the layer shares: its signature, fixed by its
//! subject's name and key type and the context's scopes; its security and
//! `search_path`; the checks it makes of its arguments before anything is
//! read or changed; its revocation from `PUBLIC`; and the drop of every
//! function an earlier layer of the schema created that this one does not
//! declare.

use super::super::FunctionSecurity;
use super::model::{Model, Subject};
use super::sql::{dollar_quoted, ident, literal, qualified, text_array};

/// The comment each function of the layer carries, by which a later file
/// finds the ones it does not declare.
pub(super) const MARK: &str = "pgorm: personal-data layer";

/// Whether a function only reads or also writes.
#[derive(Clone, Copy)]
pub(super) enum Volatility {
    Stable,
    Volatile,
}

pub(super) struct Function {
    pub(super) name: String,
    /// Each parameter's name, type and default.
    pub(super) parameters: Vec<(String, String, Option<&'static str>)>,
    pub(super) volatility: Volatility,
    pub(super) what: String,
    pub(super) body: String,
}

impl Function {
    /// A function of `subject` named `<verb>_<subject>`, taking its key,
    /// then one parameter per scope of the context, in the order of their
    /// names, and `every`, and then `extra`.
    // [spec:pgorm:sem:personal.scoped-functions]
    pub(super) fn of_subject(
        model: &Model<'_>,
        subject: &Subject<'_>,
        verb: &str,
        extra: &[(&str, &str, Option<&'static str>)],
    ) -> FunctionBuilder {
        Self::of_subject_with(model, subject, verb, &[], extra)
    }

    /// A function of `subject` named `<verb>_<subject>`, taking its key,
    /// `leading` required parameters, one parameter per scope of the context
    /// in the order of their names and `every`, and then `trailing`
    /// parameters (each carrying a default where the context holds scopes).
    // [spec:pgorm:sem:personal.scoped-functions]
    pub(super) fn of_subject_with(
        model: &Model<'_>,
        subject: &Subject<'_>,
        verb: &str,
        leading: &[(&str, &str)],
        trailing: &[(&str, &str, Option<&'static str>)],
    ) -> FunctionBuilder {
        let mut parameters = vec![("id".to_owned(), subject.key_type.clone(), None)];
        for (name, sql_type) in leading {
            parameters.push(((*name).to_owned(), (*sql_type).to_owned(), None));
        }
        for scope in &model.scopes {
            parameters.push((scope.parameter.clone(), scope.sql_type().to_owned(), None));
        }
        if !model.scopes.is_empty() {
            parameters.push(("every".to_owned(), "text[]".to_owned(), Some("'{}'")));
        }
        for (name, sql_type, default) in trailing {
            parameters.push(((*name).to_owned(), (*sql_type).to_owned(), *default));
        }
        FunctionBuilder {
            name: format!("{verb}_{}", subject.def.name()),
            parameters,
        }
    }

    /// A function of the inventory's scopes named `name`, taking one
    /// parameter per scope of the context, in the order of their names,
    /// with no `every`, and then `extra`.
    // [spec:pgorm:req:personal.offboarding]
    pub(super) fn of_scope(
        model: &Model<'_>,
        name: &str,
        extra: &[(&str, &str, Option<&'static str>)],
    ) -> FunctionBuilder {
        let mut parameters = Vec::new();
        for scope in &model.scopes {
            parameters.push((scope.parameter.clone(), scope.sql_type().to_owned(), None));
        }
        for (param, sql_type, default) in extra {
            parameters.push(((*param).to_owned(), (*sql_type).to_owned(), *default));
        }
        FunctionBuilder {
            name: name.to_owned(),
            parameters,
        }
    }

    /// The layer's retention sweep function `<layer>.sweep`, taking
    /// `batch integer`, then one parameter per scope of the context in the
    /// order of their names and `every text[] DEFAULT '{}'`, and finally
    /// `key bytea DEFAULT NULL`.
    // [spec:pgorm:sem:personal.sweep]
    pub(super) fn of_sweep(model: &Model<'_>) -> FunctionBuilder {
        let mut parameters = vec![("batch".to_owned(), "integer".to_owned(), None)];
        for scope in &model.scopes {
            parameters.push((scope.parameter.clone(), scope.sql_type().to_owned(), None));
        }
        if !model.scopes.is_empty() {
            parameters.push(("every".to_owned(), "text[]".to_owned(), Some("'{}'")));
        }
        parameters.push(("key".to_owned(), "bytea".to_owned(), Some("NULL")));
        FunctionBuilder {
            name: "sweep".to_owned(),
            parameters,
        }
    }

    /// The function as `REVOKE` and `DROP` name it: its schema, name and
    /// parameters' types.
    pub(super) fn signature(&self, layer: &str) -> String {
        let types: Vec<&str> = self.parameters.iter().map(|(_, t, _)| t.as_str()).collect();
        format!("{}({})", qualified(layer, &self.name), types.join(", "))
    }

    /// `CREATE OR REPLACE` of the function under `security`, its
    /// `search_path` PostgreSQL's catalog alone, replacing an existing
    /// function of the same signature whose parameter names changed without
    /// losing its owner or grants, then its revocation from `PUBLIC` and the
    /// comment marking it the layer's.
    // [spec:pgorm:req:personal.function-security]
    pub(super) fn statements(&self, layer: &str, security: FunctionSecurity) -> Vec<String> {
        let parameters: Vec<String> = self
            .parameters
            .iter()
            .map(|(name, sql_type, default)| match default {
                Some(default) => format!("{} {sql_type} DEFAULT {default}", ident(name)),
                None => format!("{} {sql_type}", ident(name)),
            })
            .collect();
        let parameter_names: Vec<&str> = self
            .parameters
            .iter()
            .map(|(name, _, _)| name.as_str())
            .collect();
        let volatility = match self.volatility {
            Volatility::Stable => "STABLE",
            Volatility::Volatile => "VOLATILE",
        };
        let security = match security {
            FunctionSecurity::Definer => "SECURITY DEFINER",
            FunctionSecurity::Invoker => "SECURITY INVOKER",
        };
        let create = format!(
            "CREATE OR REPLACE FUNCTION {}({})\nRETURNS jsonb\nLANGUAGE plpgsql\n{volatility}\n\
             {security}\nSET search_path = pg_catalog, pg_temp\nAS {}",
            qualified(layer, &self.name),
            parameters.join(", "),
            dollar_quoted(&self.body),
        );
        let signature = self.signature(layer);
        vec![
            replace_function(&signature, &parameter_names, &create),
            format!("REVOKE ALL ON FUNCTION {signature} FROM PUBLIC"),
            format!(
                "COMMENT ON FUNCTION {signature} IS {}",
                literal(&format!("{MARK}: {}", self.what))
            ),
        ]
    }
}

/// PostgreSQL refuses `CREATE OR REPLACE FUNCTION` with SQLSTATE `42P13` when
/// an existing function of the same signature has different input parameter
/// names, so save its owner and non-`PUBLIC` `EXECUTE` grants, drop and
/// recreate it, and restore them only when `proargnames` differs.
fn replace_function(signature: &str, parameter_names: &[&str], create: &str) -> String {
    let sig = literal(signature);
    let body = format!(
        "DECLARE\n  _proc oid := pg_catalog.to_regprocedure({sig});\n  _owner text;\n  _grants \
         jsonb;\n  _grant jsonb;\nBEGIN\n  IF _proc IS NOT NULL AND (\n    SELECT p.proargnames \
         IS DISTINCT FROM {}\n      FROM pg_catalog.pg_proc AS p WHERE p.oid = _proc\n  ) THEN\n    \
         SELECT r.rolname::text, COALESCE((SELECT pg_catalog.jsonb_agg(\n      \
         pg_catalog.jsonb_build_object('role', g.role, 'grantable', g.grantable) ORDER BY g.role)\n      \
         FROM (SELECT r2.rolname::text AS role, pg_catalog.bool_or(a.is_grantable) AS grantable\n        \
         FROM pg_catalog.aclexplode(p.proacl) AS a\n        JOIN pg_catalog.pg_roles AS r2 ON \
         r2.oid = a.grantee\n        WHERE a.privilege_type = 'EXECUTE' AND a.grantee <> 0 AND \
         a.grantee <> p.proowner\n        GROUP BY r2.rolname) AS g), '[]'::jsonb)\n      INTO \
         _owner, _grants\n      FROM pg_catalog.pg_proc AS p\n      JOIN pg_catalog.pg_roles AS r \
         ON r.oid = p.proowner\n      WHERE p.oid = _proc;\n    DROP FUNCTION {signature};\n  END \
         IF;\n  {create};\n  IF _owner IS NOT NULL THEN\n    IF _owner IS DISTINCT FROM \
         current_user::text THEN\n      EXECUTE pg_catalog.format('ALTER FUNCTION %s OWNER TO %I', \
         {sig}, _owner);\n    END IF;\n    REVOKE ALL ON FUNCTION {signature} FROM PUBLIC;\n    \
         FOR _grant IN SELECT e.v FROM pg_catalog.jsonb_array_elements(_grants) AS e(v) LOOP\n      \
         EXECUTE pg_catalog.format('GRANT EXECUTE ON FUNCTION %s TO %I%s', {sig}, _grant ->> \
         'role',\n        CASE WHEN (_grant ->> 'grantable')::boolean THEN ' WITH GRANT OPTION' \
         ELSE '' END);\n    END LOOP;\n  END IF;\nEND;\n",
        text_array(parameter_names),
    );
    format!("DO {}", dollar_quoted(&body))
}

/// A function whose signature is fixed, waiting for its body.
pub(super) struct FunctionBuilder {
    name: String,
    parameters: Vec<(String, String, Option<&'static str>)>,
}

impl FunctionBuilder {
    pub(super) fn name(&self) -> &str {
        &self.name
    }

    pub(super) fn with_body(self, volatility: Volatility, what: String, body: String) -> Function {
        Function {
            name: self.name,
            parameters: self.parameters,
            volatility,
            what,
            body,
        }
    }
}

/// The body's declarations of the scopes: whether the call holds every value
/// of each, as its `every` names them.
// [spec:pgorm:sem:personal.scoped-functions]
pub(super) fn declare_scopes(model: &Model<'_>) -> String {
    model
        .scopes
        .iter()
        .enumerate()
        .map(|(index, scope)| {
            format!(
                "  {} boolean := {} = ANY (\"every\");\n",
                model.every(index),
                literal(&scope.parameter)
            )
        })
        .collect()
}

/// The checks a function makes before anything is read or changed: a key
/// given, an `every` naming scopes the layer holds, and a value of each
/// scope the `every` does not name, each refusal raising `22004` but an
/// unknown scope's `22023`.
// [spec:pgorm:sem:personal.scoped-functions]
pub(super) fn checks(model: &Model<'_>, function: &str) -> String {
    let mut checks = raise_if(
        "\"id\" IS NULL",
        "22004",
        &format!("pgorm: {function} was given no subject's identifier"),
    );
    checks.push_str(&scope_every_checks(model, function));
    checks
}

/// The checks `sweep` makes before anything is read or changed: a positive
/// `batch` size, plus the scope and `every` checks.
// [spec:pgorm:sem:personal.sweep]
pub(super) fn sweep_checks(model: &Model<'_>, function: &str) -> String {
    let mut checks = raise_if(
        "\"batch\" IS NULL",
        "22004",
        &format!("pgorm: {function} was given no batch size"),
    );
    checks.push_str(&raise_if(
        "\"batch\" <= 0",
        "22023",
        &format!("pgorm: {function} requires a positive batch size"),
    ));
    checks.push_str(&scope_every_checks(model, function));
    checks
}

/// Checks on `every` and each scope parameter for functions accepting
/// scopes alongside `every`.
fn scope_every_checks(model: &Model<'_>, function: &str) -> String {
    if model.scopes.is_empty() {
        return String::new();
    }
    let mut checks = String::new();
    let names: Vec<String> = model
        .scopes
        .iter()
        .map(|scope| literal(&scope.parameter))
        .collect();
    let listed: Vec<&str> = model.scopes.iter().map(|s| s.parameter.as_str()).collect();
    checks.push_str(&raise_if(
        "\"every\" IS NULL",
        "22004",
        &format!("pgorm: {function} was given a null every: '{{}}' names no scope"),
    ));
    checks.push_str(&raise_if(
        &format!(
            "EXISTS (SELECT FROM pg_catalog.unnest(\"every\") AS e(n) WHERE e.n IS NULL OR e.n <> \
             ALL (ARRAY[{}]))",
            names.join(", ")
        ),
        "22023",
        &format!(
            "pgorm: {function}'s every names a scope the layer does not hold: its scopes are {}",
            listed.join(", ")
        ),
    ));
    for (index, scope) in model.scopes.iter().enumerate() {
        checks.push_str(&raise_if(
            &format!(
                "{} IS NULL AND NOT {}",
                ident(&scope.parameter),
                model.every(index)
            ),
            "22004",
            &format!(
                "pgorm: {function} was given no {0}, and its every does not name {0}: a call \
                 reaches every value of a scope only by naming it",
                scope.parameter
            ),
        ));
    }
    checks
}

/// The checks a scope function makes before anything is read or changed: a
/// non-null value of every scope the layer holds, each refusal raising
/// `22004`.
// [spec:pgorm:req:personal.offboarding]
pub(super) fn scope_checks(model: &Model<'_>, function: &str) -> String {
    model
        .scopes
        .iter()
        .map(|scope| {
            raise_if(
                &format!("{} IS NULL", ident(&scope.parameter)),
                "22004",
                &format!(
                    "pgorm: {function} was given no {}: a scope call takes a single value of \
                     every scope",
                    scope.parameter
                ),
            )
        })
        .collect()
}

/// `IF condition THEN RAISE .. END IF`, raising `message` under `code`.
pub(super) fn raise_if(condition: &str, code: &str, message: &str) -> String {
    format!(
        "  IF {condition} THEN\n    RAISE EXCEPTION USING ERRCODE = '{code}', MESSAGE = {};\n  END \
         IF;\n",
        literal(message)
    )
}

/// The drop of every function of the layer's schema a layer created, by
/// its comment, that `declared` does not name, its grants with it.
// [spec:pgorm:req:personal.function-security]
pub(super) fn drop_undeclared(layer: &str, declared: &[String]) -> String {
    let declared = match declared.is_empty() {
        true => "'{}'::regprocedure[]".to_owned(),
        false => {
            let each: Vec<String> = declared.iter().map(|d| literal(d)).collect();
            format!("ARRAY[{}]::regprocedure[]", each.join(", "))
        }
    };
    let body = format!(
        "DECLARE\n  _function regprocedure;\nBEGIN\n  FOR _function IN\n    SELECT p.oid::regprocedure\n      \
         FROM pg_catalog.pg_proc AS p\n      JOIN pg_catalog.pg_description AS d\n        ON d.objoid = \
         p.oid AND d.classoid = 'pg_catalog.pg_proc'::regclass AND d.objsubid = 0\n      WHERE \
         p.pronamespace = {}::regnamespace\n        AND pg_catalog.starts_with(d.description, {})\n        \
         AND p.oid <> ALL ({declared}::oid[])\n      ORDER BY p.oid::regprocedure::text\n  LOOP\n    \
         EXECUTE pg_catalog.format('DROP FUNCTION %s', _function);\n  END LOOP;\nEND;\n",
        literal(&ident(layer)),
        literal(MARK),
    );
    format!("DO {}", dollar_quoted(&body))
}
