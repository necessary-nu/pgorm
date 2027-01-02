//! DDL-driven codegen for PostgreSQL `CREATE [OR REPLACE] FUNCTION`
//! statements and `SECURITY DEFINER` doors.

use std::collections::{BTreeMap, BTreeSet};

use heck::{ToSnakeCase, ToUpperCamelCase};
use pgorm_query::ColumnType;
use pgsql_syntax::NodeEnum;
use pgsql_syntax::protobuf::{
    CreateFunctionStmt, DefElem, FunctionParameter, FunctionParameterMode,
};

use super::{Declared, DeclaredType, declare, objects, types};
#[cfg(feature = "rust")]
use crate::rs_type_text;
use crate::{Error, OutputFile, WriterOutput};

/// Polymorphic and internal pseudo-types that cannot be represented as typed
/// Rust/Python/TypeScript parameters or return values.
const UNSUPPORTED_PSEUDO_TYPES: &[&str] = &[
    "any",
    "anyelement",
    "anyarray",
    "anynonarray",
    "anyenum",
    "anyrange",
    "anymultirange",
    "anycompatible",
    "anycompatiblearray",
    "anycompatiblenonarray",
    "anycompatiblerange",
    "anycompatiblemultirange",
    "record",
    "trigger",
    "event_trigger",
    "internal",
    "cstring",
    "opaque",
    "unknown",
    "language_handler",
    "fdw_handler",
    "table_am_handler",
    "index_am_handler",
    "tsm_handler",
];

/// Volatility classification parsed from a PostgreSQL function's DDL options.
// [spec:pgorm:def:db-fn.codegen]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FunctionVolatility {
    /// `IMMUTABLE` (classified as `reads`).
    Immutable,
    /// `STABLE` (classified as `reads`).
    Stable,
    /// `VOLATILE` (default in PostgreSQL; classified as `writes`).
    Volatile,
}

/// One parsed input parameter of a PostgreSQL function.
// [spec:pgorm:def:db-fn.codegen]
#[derive(Clone, Debug, PartialEq)]
pub struct ParsedFunctionParam {
    /// Parameter name (or synthesized `arg_N` when unnamed in SQL).
    pub name: String,
    /// Mapped PostgreSQL column type.
    pub col_type: ColumnType,
    /// Optional scope type configured via [`FunctionWriterContext`].
    pub scope_type: Option<String>,
    /// Whether this parameter is wrapped in `Redacted<T>`.
    pub redacted: bool,
}

/// One output column of a `RETURNS TABLE(...)` function.
// [spec:pgorm:def:db-fn.codegen]
#[derive(Clone, Debug, PartialEq)]
pub struct ParsedReturnColumn {
    /// Column name.
    pub name: String,
    /// Mapped PostgreSQL column type.
    pub col_type: ColumnType,
}

/// Parsed return shape of a PostgreSQL function.
// [spec:pgorm:def:db-fn.codegen]
#[derive(Clone, Debug, PartialEq)]
pub enum ParsedFunctionReturn {
    /// `RETURNS VOID`
    Void,
    /// `RETURNS <type>`
    Scalar(ColumnType),
    /// `RETURNS SETOF <type>`
    SetofScalar(ColumnType),
    /// `RETURNS TABLE(col1 type1, ...)`
    Table(Vec<ParsedReturnColumn>),
}

/// Structured representation of a parsed PostgreSQL `CREATE FUNCTION` DDL.
// [spec:pgorm:def:db-fn.codegen]
#[derive(Clone, Debug, PartialEq)]
pub struct ParsedFunction {
    /// Optional schema qualifier.
    pub schema: Option<String>,
    /// SQL function name.
    pub name: String,
    /// Effective Rust/language callable name (snake_case).
    pub ident: String,
    /// Ordered input parameters.
    pub params: Vec<ParsedFunctionParam>,
    /// Inferred return shape.
    pub returns: ParsedFunctionReturn,
    /// Parsed volatility (`IMMUTABLE` / `STABLE` / `VOLATILE`).
    pub volatility: FunctionVolatility,
    /// Whether the function is declared `SECURITY DEFINER`.
    pub security_definer: bool,
    /// Effective access mode (`true` = `reads`, `false` = `writes`).
    pub reads: bool,
}

/// Configuration for [`functions_from_sql`] and [`parse_functions`].
// [spec:pgorm:def:db-fn.codegen]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FunctionWriterContext {
    /// Function names (`"fn_name"` or `"schema.fn_name"`) explicitly marked as
    /// `reads` even when their DDL omits `STABLE` / `IMMUTABLE` (for example,
    /// `SECURITY DEFINER` read doors).
    pub read_only_functions: BTreeSet<String>,
    /// Parameter-level scope mapping keyed by `(function_name, param_name)` ->
    /// Rust scope type spelling (e.g. `"CompanyId"` or `"Option<UserId>"`).
    pub param_scopes: BTreeMap<(String, String), String>,
    /// Global parameter-name scope mapping keyed by `param_name` -> scope type.
    pub param_name_scopes: BTreeMap<String, String>,
    /// Explicit `(function_name, param_name)` parameters wrapped in `Redacted<T>`.
    pub redacted_params: BTreeSet<(String, String)>,
    /// Global parameter names wrapped in `Redacted<T>`.
    pub redacted_param_names: BTreeSet<String>,
    /// Extra Rust `use ...;` import paths emitted at the top of the generated module.
    pub extra_imports: Vec<String>,
    /// Output module file name (defaults to `"functions.rs"`).
    pub module_name: String,
}

impl Default for FunctionWriterContext {
    fn default() -> Self {
        Self {
            read_only_functions: BTreeSet::new(),
            param_scopes: BTreeMap::new(),
            param_name_scopes: BTreeMap::new(),
            redacted_params: BTreeSet::new(),
            redacted_param_names: BTreeSet::new(),
            extra_imports: Vec::new(),
            module_name: "functions.rs".to_owned(),
        }
    }
}

impl FunctionWriterContext {
    /// Create a default configuration.
    pub fn new() -> Self {
        Self::default()
    }

    /// Allow-list a function (`"name"` or `"schema.name"`) as `reads`.
    pub fn allow_read_only(mut self, name: impl Into<String>) -> Self {
        self.read_only_functions.insert(name.into());
        self
    }

    /// Map `(function, param)` to a `#[pgorm(scope)]` type.
    pub fn scope_param(
        mut self,
        function: impl Into<String>,
        param: impl Into<String>,
        scope_type: impl Into<String>,
    ) -> Self {
        self.param_scopes
            .insert((function.into(), param.into()), scope_type.into());
        self
    }

    /// Map every parameter named `param` to a `#[pgorm(scope)]` type.
    pub fn scope_param_name(
        mut self,
        param: impl Into<String>,
        scope_type: impl Into<String>,
    ) -> Self {
        self.param_name_scopes
            .insert(param.into(), scope_type.into());
        self
    }

    /// Mark `(function, param)` as `Redacted<T>`.
    pub fn redact_param(mut self, function: impl Into<String>, param: impl Into<String>) -> Self {
        self.redacted_params.insert((function.into(), param.into()));
        self
    }

    /// Mark every parameter named `param` as `Redacted<T>`.
    pub fn redact_param_name(mut self, param: impl Into<String>) -> Self {
        self.redacted_param_names.insert(param.into());
        self
    }

    /// Add a Rust import path (without leading `use` or trailing `;`).
    pub fn with_import(mut self, path: impl Into<String>) -> Self {
        self.extra_imports.push(path.into());
        self
    }

    fn is_read_only(&self, schema: Option<&str>, name: &str) -> bool {
        if self.read_only_functions.contains(name) {
            return true;
        }
        if let Some(schema) = schema {
            let qualified = format!("{schema}.{name}");
            if self.read_only_functions.contains(&qualified) {
                return true;
            }
        }
        false
    }

    fn scope_for(&self, schema: Option<&str>, fn_name: &str, param: &str) -> Option<String> {
        if let Some(schema) = schema {
            let q = format!("{schema}.{fn_name}");
            if let Some(ty) = self.param_scopes.get(&(q, param.to_owned())) {
                return Some(ty.clone());
            }
        }
        if let Some(ty) = self
            .param_scopes
            .get(&(fn_name.to_owned(), param.to_owned()))
        {
            return Some(ty.clone());
        }
        self.param_name_scopes.get(param).cloned()
    }

    fn is_redacted(&self, schema: Option<&str>, fn_name: &str, param: &str) -> bool {
        if let Some(schema) = schema {
            let q = format!("{schema}.{fn_name}");
            if self.redacted_params.contains(&(q, param.to_owned())) {
                return true;
            }
        }
        self.redacted_params
            .contains(&(fn_name.to_owned(), param.to_owned()))
            || self.redacted_param_names.contains(param)
    }
}

/// Parse all `CREATE [OR REPLACE] FUNCTION` statements from SQL DDL text,
/// resolving custom enums, ranges, and domains declared in the same text.
// [spec:pgorm:def:db-fn.codegen]
pub fn parse_functions(
    sql: &str,
    ctx: &FunctionWriterContext,
) -> Result<Vec<ParsedFunction>, Error> {
    let parsed = pgsql_syntax::parse(sql, pgsql_syntax::ParserOptions::DEFAULT)
        .map_err(|err| Error::TransformError(format!("function DDL did not parse: {err}")))?;

    let mut declared = Declared::new();
    let mut raw_fns: Vec<(usize, &CreateFunctionStmt)> = Vec::new();
    for (idx, raw) in parsed.protobuf.stmts.iter().enumerate() {
        let at = idx + 1;
        let Some(node) = raw.stmt.as_ref().and_then(|s| s.node.as_ref()) else {
            continue;
        };
        match node {
            NodeEnum::CreateEnumStmt(stmt) => {
                let (identity, values) = objects::enum_type(stmt, at)?;
                declare(&mut declared, identity, DeclaredType::Enum(values), at)?;
            }
            NodeEnum::CreateRangeStmt(stmt) => {
                let range = objects::range_type(stmt, &declared, at)?;
                let multi = DeclaredType::Multirange(range.subtype.clone());
                declare(
                    &mut declared,
                    range.range,
                    DeclaredType::Range(range.subtype),
                    at,
                )?;
                declare(&mut declared, range.multirange, multi, at)?;
            }
            NodeEnum::CreateDomainStmt(stmt) => {
                let (identity, base) = objects::domain(stmt, &declared, at)?;
                declare(&mut declared, identity, DeclaredType::Domain(base), at)?;
            }
            NodeEnum::CreateFunctionStmt(stmt) => {
                raw_fns.push((at, stmt));
            }
            // Non-function DDL statements (tables, views, grants, etc.) are
            // skipped so `functions_from_sql` can ingest full baseline migrations.
            _ => {}
        }
    }

    let mut out = Vec::with_capacity(raw_fns.len());
    let mut seen_idents: BTreeMap<String, String> = BTreeMap::new();
    for (at, stmt) in raw_fns {
        let parsed_fn = parse_one_function(stmt, &declared, ctx, at)?;
        let display_name = match &parsed_fn.schema {
            Some(s) => format!("{s}.{}", parsed_fn.name),
            None => parsed_fn.name.clone(),
        };
        if let Some(prev) = seen_idents.insert(parsed_fn.ident.clone(), display_name.clone()) {
            return Err(Error::TransformError(format!(
                "overloaded function `{display_name}` collides with `{prev}` (ident `{}`); \
                 disambiguate overloaded signatures before generating bindings",
                parsed_fn.ident
            )));
        }
        out.push(parsed_fn);
    }
    Ok(out)
}

fn parse_one_function(
    stmt: &CreateFunctionStmt,
    declared: &Declared,
    ctx: &FunctionWriterContext,
    at: usize,
) -> Result<ParsedFunction, Error> {
    let names = extract_funcname(&stmt.funcname, at)?;
    let (schema, name) = match names.as_slice() {
        [n] => (None, n.clone()),
        [s, n] => (Some(s.clone()), n.clone()),
        _ => {
            return Err(Error::TransformError(format!(
                "statement {at}: unsupported qualified function name `{}`",
                names.join(".")
            )));
        }
    };
    let label = match &schema {
        Some(s) => format!("{s}.{name}"),
        None => name.clone(),
    };
    if stmt.is_procedure {
        return Err(Error::TransformError(format!(
            "function `{label}`: CREATE PROCEDURE is unsupported; use CREATE FUNCTION"
        )));
    }

    let mut params = Vec::new();
    let mut table_cols = Vec::new();
    for (idx, param_node) in stmt.parameters.iter().enumerate() {
        let Some(NodeEnum::FunctionParameter(fp)) = param_node.node.as_ref() else {
            return Err(Error::TransformError(format!(
                "function `{label}`: unexpected parameter AST node"
            )));
        };
        parse_param(
            fp,
            idx,
            schema.as_deref(),
            &name,
            &label,
            declared,
            ctx,
            at,
            &mut params,
            &mut table_cols,
        )?;
    }

    let returns = parse_return_type(stmt, &label, table_cols, declared, at)?;
    let (volatility, security_definer) = parse_options(&stmt.options);
    let reads = matches!(
        volatility,
        FunctionVolatility::Immutable | FunctionVolatility::Stable
    ) || ctx.is_read_only(schema.as_deref(), &name);

    let ident = match &schema {
        Some(s) if s != "public" => format!("{}_{}", s.to_snake_case(), name.to_snake_case()),
        _ => name.to_snake_case(),
    };

    Ok(ParsedFunction {
        schema,
        name,
        ident,
        params,
        returns,
        volatility,
        security_definer,
        reads,
    })
}

#[allow(clippy::too_many_arguments)]
fn parse_param(
    fp: &FunctionParameter,
    idx: usize,
    schema: Option<&str>,
    fn_name: &str,
    label: &str,
    declared: &Declared,
    ctx: &FunctionWriterContext,
    at: usize,
    params: &mut Vec<ParsedFunctionParam>,
    table_cols: &mut Vec<ParsedReturnColumn>,
) -> Result<(), Error> {
    let mode = FunctionParameterMode::try_from(fp.mode).unwrap_or(FunctionParameterMode::Undefined);
    let param_name = if fp.name.is_empty() {
        format!("arg_{}", idx + 1)
    } else {
        fp.name.clone()
    };
    let Some(arg_type) = fp.arg_type.as_ref() else {
        return Err(Error::TransformError(format!(
            "function `{label}` parameter `{param_name}` is missing a type"
        )));
    };
    check_pseudo_type(arg_type, label, &format!("parameter `{param_name}`"))?;
    let col_type = types::column_kind(
        arg_type,
        declared,
        &format!("function `{label}` parameter `{param_name}`"),
        at,
    )?
    .col_type;

    match mode {
        FunctionParameterMode::FuncParamIn
        | FunctionParameterMode::FuncParamDefault
        | FunctionParameterMode::Undefined => {
            let scope_type = ctx.scope_for(schema, fn_name, &param_name);
            let redacted = ctx.is_redacted(schema, fn_name, &param_name);
            params.push(ParsedFunctionParam {
                name: param_name,
                col_type,
                scope_type,
                redacted,
            });
            Ok(())
        }
        FunctionParameterMode::FuncParamTable => {
            table_cols.push(ParsedReturnColumn {
                name: param_name,
                col_type,
            });
            Ok(())
        }
        FunctionParameterMode::FuncParamOut => Err(Error::TransformError(format!(
            "function `{label}`: OUT parameter `{param_name}` is unsupported; use RETURNS TABLE(...)"
        ))),
        FunctionParameterMode::FuncParamInout => Err(Error::TransformError(format!(
            "function `{label}`: INOUT parameter `{param_name}` is unsupported"
        ))),
        FunctionParameterMode::FuncParamVariadic => Err(Error::TransformError(format!(
            "function `{label}`: VARIADIC parameter `{param_name}` is unsupported"
        ))),
    }
}

fn parse_return_type(
    stmt: &CreateFunctionStmt,
    label: &str,
    table_cols: Vec<ParsedReturnColumn>,
    declared: &Declared,
    at: usize,
) -> Result<ParsedFunctionReturn, Error> {
    if !table_cols.is_empty() {
        return Ok(ParsedFunctionReturn::Table(table_cols));
    }
    let Some(ret_type) = stmt.return_type.as_ref() else {
        return Ok(ParsedFunctionReturn::Void);
    };
    if is_void_type(ret_type) {
        return Ok(ParsedFunctionReturn::Void);
    }
    check_pseudo_type(ret_type, label, "return type")?;
    let col_type = types::column_kind(
        ret_type,
        declared,
        &format!("function `{label}` return type"),
        at,
    )?
    .col_type;
    if ret_type.setof {
        Ok(ParsedFunctionReturn::SetofScalar(col_type))
    } else {
        Ok(ParsedFunctionReturn::Scalar(col_type))
    }
}

fn parse_options(options: &[pgsql_syntax::protobuf::Node]) -> (FunctionVolatility, bool) {
    let mut volatility = FunctionVolatility::Volatile;
    let mut security_definer = false;
    for node in options {
        let Some(NodeEnum::DefElem(def)) = node.node.as_ref() else {
            continue;
        };
        apply_def_elem(def, &mut volatility, &mut security_definer);
    }
    (volatility, security_definer)
}

fn apply_def_elem(def: &DefElem, volatility: &mut FunctionVolatility, security_definer: &mut bool) {
    match def.defname.as_str() {
        "volatility" => {
            if let Some(NodeEnum::String(s)) = def.arg.as_ref().and_then(|a| a.node.as_ref()) {
                match s.sval.as_str() {
                    "immutable" => *volatility = FunctionVolatility::Immutable,
                    "stable" => *volatility = FunctionVolatility::Stable,
                    _ => *volatility = FunctionVolatility::Volatile,
                }
            }
        }
        "security" => match def.arg.as_ref().and_then(|a| a.node.as_ref()) {
            Some(NodeEnum::Boolean(b)) => *security_definer = b.boolval,
            Some(NodeEnum::Integer(i)) => *security_definer = i.ival != 0,
            _ => {}
        },
        _ => {}
    }
}

fn extract_funcname(
    nodes: &[pgsql_syntax::protobuf::Node],
    at: usize,
) -> Result<Vec<String>, Error> {
    let mut out = Vec::with_capacity(nodes.len());
    for node in nodes {
        match node.node.as_ref() {
            Some(NodeEnum::String(s)) => out.push(s.sval.clone()),
            _ => {
                return Err(Error::TransformError(format!(
                    "statement {at}: non-identifier in function name"
                )));
            }
        }
    }
    if out.is_empty() {
        return Err(Error::TransformError(format!(
            "statement {at}: empty function name"
        )));
    }
    Ok(out)
}

fn type_last_name(ty: &pgsql_syntax::protobuf::TypeName) -> Option<String> {
    let last = ty.names.last()?;
    match last.node.as_ref() {
        Some(NodeEnum::String(s)) => Some(s.sval.to_ascii_lowercase()),
        _ => None,
    }
}

fn is_void_type(ty: &pgsql_syntax::protobuf::TypeName) -> bool {
    type_last_name(ty).as_deref() == Some("void")
}

fn check_pseudo_type(
    ty: &pgsql_syntax::protobuf::TypeName,
    fn_label: &str,
    slot: &str,
) -> Result<(), Error> {
    if let Some(name) = type_last_name(ty)
        && UNSUPPORTED_PSEUDO_TYPES.contains(&name.as_str())
    {
        return Err(Error::TransformError(format!(
            "function `{fn_label}`: polymorphic or pseudo-type `{name}` on {slot} is unsupported"
        )));
    }
    Ok(())
}

/// Generate formatted Rust source files containing typed `#[pgorm::function]`
/// bindings and `FromQueryResult` row structs from PostgreSQL `CREATE FUNCTION`
/// DDL without touching the filesystem.
// [spec:pgorm:def:db-fn.codegen]
#[cfg(feature = "rust")]
pub fn functions_from_sql(sql: &str, ctx: &FunctionWriterContext) -> Result<WriterOutput, Error> {
    let parsed = parse_functions(sql, ctx)?;
    let mut source = String::new();
    source.push_str("//! Generated PostgreSQL function and SECURITY DEFINER door bindings.\n\n");
    source.push_str("#[allow(unused_imports)]\n");
    source.push_str("use pgorm::entity::prelude::*;\n");
    for import in &ctx.extra_imports {
        source.push_str("use ");
        source.push_str(import);
        source.push_str(";\n");
    }
    source.push('\n');

    for func in &parsed {
        emit_rust_function(&mut source, func);
    }

    let file = syn::parse_file(&source).map_err(|err| {
        Error::TransformError(format!(
            "generated Rust for functions failed to parse: {err}\n{source}"
        ))
    })?;
    let formatted = prettyplease::unparse(&file);
    Ok(WriterOutput {
        files: vec![OutputFile {
            name: ctx.module_name.clone(),
            content: formatted,
        }],
    })
}

#[cfg(feature = "rust")]
fn emit_rust_function(out: &mut String, func: &ParsedFunction) {
    let row_struct_name = format!("{}Row", func.ident.to_upper_camel_case());
    match &func.returns {
        ParsedFunctionReturn::Table(cols) => {
            out.push_str("#[derive(Clone, Debug, PartialEq, pgorm::FromQueryResult)]\n");
            out.push_str(&format!("pub struct {row_struct_name} {{\n"));
            for col in cols {
                let field = rust_ident(&col.name.to_snake_case());
                let ty = rs_type_text(&col.col_type, None);
                out.push_str(&format!("    pub {field}: {ty},\n"));
            }
            out.push_str("}\n\n");
        }
        ParsedFunctionReturn::SetofScalar(col_type) => {
            let field = rust_ident(&func.name.to_snake_case());
            let ty = rs_type_text(col_type, None);
            out.push_str("#[derive(Clone, Debug, PartialEq, pgorm::FromQueryResult)]\n");
            out.push_str(&format!("pub struct {row_struct_name} {{\n"));
            out.push_str(&format!("    pub {field}: {ty},\n"));
            out.push_str("}\n\n");
        }
        ParsedFunctionReturn::Void | ParsedFunctionReturn::Scalar(_) => {}
    }

    let mut attrs = Vec::new();
    if let Some(schema) = &func.schema {
        attrs.push(format!("schema = \"{schema}\""));
    }
    attrs.push(format!("name = \"{}\"", func.name));
    attrs.push(if func.reads {
        "reads".to_owned()
    } else {
        "writes".to_owned()
    });
    let (ret_attr, ret_ty) = match &func.returns {
        ParsedFunctionReturn::Void => ("void", "()".to_owned()),
        ParsedFunctionReturn::Scalar(col_type) => ("scalar", rs_type_text(col_type, None)),
        ParsedFunctionReturn::SetofScalar(_) | ParsedFunctionReturn::Table(_) => {
            ("rows", format!("Vec<{row_struct_name}>"))
        }
    };
    attrs.push(format!("returns = \"{ret_attr}\""));

    if func.security_definer {
        out.push_str(&format!(
            "/// `SECURITY DEFINER` PostgreSQL function `{}`.\n",
            func.name
        ));
    } else {
        out.push_str(&format!("/// PostgreSQL function `{}`.\n", func.name));
    }
    out.push_str(&format!("#[pgorm::function({})]\n", attrs.join(", ")));
    let fn_ident = rust_ident(&func.ident);
    out.push_str(&format!("pub fn {fn_ident}(\n"));
    for param in &func.params {
        let p_ident = rust_ident(&param.name.to_snake_case());
        let base_ty = match &param.scope_type {
            Some(scope_ty) => scope_ty.clone(),
            None => rs_type_text(&param.col_type, None),
        };
        let final_ty = if param.redacted {
            format!("pgorm::Redacted<{base_ty}>")
        } else {
            base_ty
        };
        if param.scope_type.is_some() {
            out.push_str(&format!("    #[pgorm(scope)] {p_ident}: {final_ty},\n"));
        } else {
            out.push_str(&format!("    {p_ident}: {final_ty},\n"));
        }
    }
    out.push_str(&format!(") -> {ret_ty} {{}}\n\n"));
}

#[cfg(feature = "rust")]
fn rust_ident(name: &str) -> String {
    match name {
        "as" | "async" | "await" | "break" | "const" | "continue" | "crate" | "dyn" | "else"
        | "enum" | "extern" | "false" | "fn" | "for" | "if" | "impl" | "in" | "let" | "loop"
        | "match" | "mod" | "move" | "mut" | "pub" | "ref" | "return" | "self" | "Self"
        | "static" | "struct" | "super" | "trait" | "true" | "type" | "unsafe" | "use"
        | "where" | "while" => format!("r#{name}"),
        other => other.to_owned(),
    }
}

/// Generate Python `pgorm.db_function(...)` descriptors from PostgreSQL
/// `CREATE FUNCTION` DDL.
pub fn python_functions_from_sql(
    sql: &str,
    ctx: &FunctionWriterContext,
) -> Result<WriterOutput, Error> {
    let parsed = parse_functions(sql, ctx)?;
    let mut out = String::new();
    out.push_str("\"\"\"Generated PostgreSQL function bindings.\"\"\"\n\n");
    out.push_str("from __future__ import annotations\n\n");
    out.push_str("import pgorm\n\n");
    for func in &parsed {
        let mode = if func.reads { "reads" } else { "writes" };
        let returns = match &func.returns {
            ParsedFunctionReturn::Void => "void",
            ParsedFunctionReturn::Scalar(_) => "scalar",
            ParsedFunctionReturn::SetofScalar(_) | ParsedFunctionReturn::Table(_) => "rows",
        };
        let params: Vec<String> = func
            .params
            .iter()
            .map(|p| {
                let mut parts = vec![format!("name={:?}", p.name)];
                if let Some(scope) = &p.scope_type {
                    parts.push(format!("scope={scope:?}"));
                }
                if p.redacted {
                    parts.push("redacted=True".to_owned());
                }
                format!("pgorm.DbParam({})", parts.join(", "))
            })
            .collect();
        let schema_arg = match &func.schema {
            Some(s) => format!("schema={s:?}, "),
            None => String::new(),
        };
        out.push_str(&format!(
            "{} = pgorm.db_function({:?}, {}params=[{}], access={:?}, returns={:?})\n",
            func.ident,
            func.name,
            schema_arg,
            params.join(", "),
            mode,
            returns
        ));
    }
    Ok(WriterOutput {
        files: vec![OutputFile {
            name: "functions.py".to_owned(),
            content: out,
        }],
    })
}

/// Generate TypeScript `dbFunction(...)` descriptors from PostgreSQL
/// `CREATE FUNCTION` DDL.
pub fn typescript_functions_from_sql(
    sql: &str,
    ctx: &FunctionWriterContext,
) -> Result<WriterOutput, Error> {
    let parsed = parse_functions(sql, ctx)?;
    let mut out = String::new();
    out.push_str("// Generated PostgreSQL function bindings.\n\n");
    out.push_str("import { dbFunction } from \"pgorm\";\n\n");
    for func in &parsed {
        let mode = if func.reads { "reads" } else { "writes" };
        let returns = match &func.returns {
            ParsedFunctionReturn::Void => "void",
            ParsedFunctionReturn::Scalar(_) => "scalar",
            ParsedFunctionReturn::SetofScalar(_) | ParsedFunctionReturn::Table(_) => "rows",
        };
        let params: Vec<String> = func
            .params
            .iter()
            .map(|p| {
                let mut fields = vec![format!("name: {:?}", p.name)];
                if let Some(scope) = &p.scope_type {
                    fields.push(format!("scope: {scope:?}"));
                }
                if p.redacted {
                    fields.push("redacted: true".to_owned());
                }
                format!("{{ {} }}", fields.join(", "))
            })
            .collect();
        let schema_field = match &func.schema {
            Some(s) => format!("schema: {s:?}, "),
            None => String::new(),
        };
        let ts_name = to_lower_camel(&func.ident);
        out.push_str(&format!(
            "export const {ts_name} = dbFunction({{ {schema_field}name: {:?}, params: [{}], access: {:?}, returns: {:?} }});\n",
            func.name,
            params.join(", "),
            mode,
            returns
        ));
    }
    Ok(WriterOutput {
        files: vec![OutputFile {
            name: "functions.ts".to_owned(),
            content: out,
        }],
    })
}

fn to_lower_camel(snake: &str) -> String {
    let upper = snake.to_upper_camel_case();
    let mut chars = upper.chars();
    match chars.next() {
        Some(first) => first.to_lowercase().collect::<String>() + chars.as_str(),
        None => String::new(),
    }
}
