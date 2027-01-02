//! Expansion of `#[pgorm::function(...)]` and `pgorm::db_fn! { ... }` for
//! typed PostgreSQL stored functions and `SECURITY DEFINER` doors.

use proc_macro2::{Span, TokenStream};
use quote::quote;
use syn::parse::{Parse, ParseStream};
use syn::punctuated::Punctuated;
use syn::spanned::Spanned;
use syn::{
    Attribute, Error, Expr, FnArg, GenericArgument, Ident, ItemFn, Lit, Meta, Pat, PathArguments,
    Result, ReturnType, Signature, Token, Type, Visibility,
};

#[derive(Clone, Copy, PartialEq, Eq)]
enum AccessMode {
    Reads,
    Writes,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ReturnShape {
    Void,
    Scalar,
    OptScalar,
    Row,
    OptRow,
    Rows,
}

struct FnOptions {
    schema: Option<String>,
    sql_name: Option<String>,
    access: AccessMode,
    returns: Option<ReturnShape>,
}

impl Default for FnOptions {
    fn default() -> Self {
        Self {
            schema: None,
            sql_name: None,
            access: AccessMode::Writes,
            returns: None,
        }
    }
}

struct ParamSpec {
    ident: Ident,
    ty: Type,
    scope: Option<ScopeParam>,
    cast: Option<String>,
}

struct ScopeParam {
    inner_ty: Type,
    optional: bool,
}

/// One function item inside `db_fn! { ... }` (may end with `;` or `{}`).
struct DbFnDecl {
    attrs: Vec<Attribute>,
    vis: Visibility,
    sig: Signature,
}

impl Parse for DbFnDecl {
    fn parse(input: ParseStream<'_>) -> Result<Self> {
        let attrs = input.call(Attribute::parse_outer)?;
        let vis: Visibility = input.parse()?;
        let sig: Signature = input.parse()?;
        if input.peek(Token![;]) {
            let _: Token![;] = input.parse()?;
        } else {
            let _body: syn::Block = input.parse()?;
        }
        Ok(Self { attrs, vis, sig })
    }
}

struct DbFnList {
    items: Vec<DbFnDecl>,
}

impl Parse for DbFnList {
    fn parse(input: ParseStream<'_>) -> Result<Self> {
        let mut items = Vec::new();
        while !input.is_empty() {
            items.push(input.parse()?);
        }
        Ok(Self { items })
    }
}

// [spec:pgorm:def:db-fn.declare]
pub(crate) fn expand_function_attr(attr: TokenStream, item: ItemFn) -> Result<TokenStream> {
    let mut opts = FnOptions::default();
    if !attr.is_empty() {
        let metas: Punctuated<Meta, Token![,]> = syn::parse2::<MetaList>(attr)?.0;
        apply_metas(&mut opts, metas.iter())?;
    }
    let docs: Vec<Attribute> = item
        .attrs
        .into_iter()
        .filter(|a| a.path().is_ident("doc"))
        .collect();
    expand_one(docs, item.vis, item.sig, opts)
}

// [spec:pgorm:def:db-fn.declare]
pub(crate) fn expand_db_fn_macro(input: TokenStream) -> Result<TokenStream> {
    let list: DbFnList = syn::parse2(input)?;
    let mut out = TokenStream::new();
    for item in list.items {
        let mut opts = FnOptions::default();
        let mut docs = Vec::new();
        for attr in item.attrs {
            if attr.path().is_ident("doc") {
                docs.push(attr);
            } else if attr.path().is_ident("pgorm") {
                let metas =
                    attr.parse_args_with(Punctuated::<Meta, Token![,]>::parse_terminated)?;
                apply_metas(&mut opts, metas.iter())?;
            } else {
                return Err(Error::new(
                    attr.span(),
                    "unsupported attribute inside db_fn!; use #[pgorm(...)]",
                ));
            }
        }
        out.extend(expand_one(docs, item.vis, item.sig, opts)?);
    }
    Ok(out)
}

struct MetaList(Punctuated<Meta, Token![,]>);

impl Parse for MetaList {
    fn parse(input: ParseStream<'_>) -> Result<Self> {
        Ok(Self(Punctuated::parse_terminated(input)?))
    }
}

fn apply_metas<'a>(opts: &mut FnOptions, metas: impl Iterator<Item = &'a Meta>) -> Result<()> {
    let mut saw_access = false;
    for meta in metas {
        match meta {
            Meta::Path(path) if path.is_ident("reads") => {
                if saw_access {
                    return Err(Error::new(
                        path.span(),
                        "specify only one of `reads` or `writes`",
                    ));
                }
                opts.access = AccessMode::Reads;
                saw_access = true;
            }
            Meta::Path(path) if path.is_ident("writes") => {
                if saw_access {
                    return Err(Error::new(
                        path.span(),
                        "specify only one of `reads` or `writes`",
                    ));
                }
                opts.access = AccessMode::Writes;
                saw_access = true;
            }
            Meta::NameValue(nv) if nv.path.is_ident("schema") => {
                let s = expect_str_lit(&nv.value, "schema")?;
                validate_ident(&s, nv.value.span(), "schema")?;
                opts.schema = Some(s);
            }
            Meta::NameValue(nv) if nv.path.is_ident("name") => {
                let s = expect_str_lit(&nv.value, "name")?;
                validate_ident(&s, nv.value.span(), "function name")?;
                opts.sql_name = Some(s);
            }
            Meta::NameValue(nv) if nv.path.is_ident("returns") => {
                let s = expect_str_lit(&nv.value, "returns")?;
                opts.returns = Some(match s.as_str() {
                    "void" => ReturnShape::Void,
                    "scalar" => ReturnShape::Scalar,
                    "opt_scalar" => ReturnShape::OptScalar,
                    "row" => ReturnShape::Row,
                    "opt_row" => ReturnShape::OptRow,
                    "rows" => ReturnShape::Rows,
                    other => {
                        return Err(Error::new(
                            nv.value.span(),
                            format!(
                                "unknown returns shape `{other}`; expected one of: \
                                 void, scalar, opt_scalar, row, opt_row, rows"
                            ),
                        ));
                    }
                });
            }
            other => {
                return Err(Error::new(
                    other.span(),
                    "unknown #[pgorm::function] option; expected schema, name, reads, writes, or returns",
                ));
            }
        }
    }
    Ok(())
}

fn expect_str_lit(expr: &Expr, key: &str) -> Result<String> {
    match expr {
        Expr::Lit(lit) => match &lit.lit {
            Lit::Str(s) => Ok(s.value()),
            _ => Err(Error::new(
                expr.span(),
                format!("`{key}` must be a string literal"),
            )),
        },
        _ => Err(Error::new(
            expr.span(),
            format!("`{key}` must be a string literal"),
        )),
    }
}

fn validate_ident(s: &str, span: Span, label: &str) -> Result<()> {
    if s.is_empty() || s.contains('\0') {
        return Err(Error::new(
            span,
            format!("{label} must be a non-empty SQL identifier with no NUL bytes"),
        ));
    }
    Ok(())
}

fn validate_cast(s: &str, span: Span) -> Result<()> {
    if s.is_empty()
        || s.contains('\0')
        || s.contains(';')
        || s.contains("--")
        || s.contains("/*")
        || s.contains("*/")
        || s.contains('\'')
    {
        return Err(Error::new(
            span,
            format!("invalid PostgreSQL type cast `{s}`"),
        ));
    }
    if !s
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '"' | ' ' | '[' | ']'))
    {
        return Err(Error::new(
            span,
            format!("invalid character in PostgreSQL type cast `{s}`"),
        ));
    }
    Ok(())
}

fn unwrap_outer_generic<'a>(ty: &'a Type, wrapper: &str) -> Option<&'a Type> {
    let Type::Path(tp) = ty else {
        return None;
    };
    let seg = tp.path.segments.last()?;
    if seg.ident != wrapper {
        return None;
    }
    let PathArguments::AngleBracketed(args) = &seg.arguments else {
        return None;
    };
    match args.args.first()? {
        GenericArgument::Type(inner) => Some(inner),
        _ => None,
    }
}

fn is_unit_type(ty: &Type) -> bool {
    matches!(ty, Type::Tuple(t) if t.elems.is_empty())
}

fn parse_params(sig: &Signature) -> Result<Vec<ParamSpec>> {
    let mut params = Vec::new();
    for arg in &sig.inputs {
        let FnArg::Typed(pat_ty) = arg else {
            return Err(Error::new(
                arg.span(),
                "#[pgorm::function] parameters cannot take `self`",
            ));
        };
        let Pat::Ident(pat_ident) = &*pat_ty.pat else {
            return Err(Error::new(
                pat_ty.pat.span(),
                "#[pgorm::function] parameters must be simple identifiers",
            ));
        };
        let mut is_scope = false;
        let mut cast = None;
        for attr in &pat_ty.attrs {
            if !attr.path().is_ident("pgorm") {
                return Err(Error::new(
                    attr.span(),
                    "unsupported parameter attribute; use #[pgorm(scope)] or #[pgorm(cast = \"...\")]",
                ));
            }
            let metas = attr.parse_args_with(Punctuated::<Meta, Token![,]>::parse_terminated)?;
            for meta in metas {
                match meta {
                    Meta::Path(p) if p.is_ident("scope") => is_scope = true,
                    Meta::NameValue(nv)
                        if nv.path.is_ident("cast") || nv.path.is_ident("sql_type") =>
                    {
                        let s = expect_str_lit(&nv.value, "cast")?;
                        validate_cast(&s, nv.value.span())?;
                        cast = Some(s);
                    }
                    other => {
                        return Err(Error::new(
                            other.span(),
                            "unknown parameter #[pgorm(...)] option; expected `scope` or `cast = \"...\"`",
                        ));
                    }
                }
            }
        }
        let scope = if is_scope {
            if let Some(inner) = unwrap_outer_generic(&pat_ty.ty, "Option") {
                Some(ScopeParam {
                    inner_ty: inner.clone(),
                    optional: true,
                })
            } else {
                Some(ScopeParam {
                    inner_ty: (*pat_ty.ty).clone(),
                    optional: false,
                })
            }
        } else {
            None
        };
        params.push(ParamSpec {
            ident: pat_ident.ident.clone(),
            ty: (*pat_ty.ty).clone(),
            scope,
            cast,
        });
    }
    Ok(params)
}

fn resolve_return(
    ret: &ReturnType,
    explicit: Option<ReturnShape>,
) -> Result<(TokenStream, TokenStream)> {
    match (ret, explicit) {
        (ReturnType::Default, None | Some(ReturnShape::Void)) => {
            Ok((quote!(pgorm::function::Void), quote!(())))
        }
        (ReturnType::Default, Some(_)) => Err(Error::new(
            ret.span(),
            "non-void #[pgorm::function] must declare a return type",
        )),
        (ReturnType::Type(_, ty), None) => {
            if is_unit_type(ty) {
                Ok((quote!(pgorm::function::Void), quote!(())))
            } else if let Some(inner) = unwrap_outer_generic(ty, "Vec") {
                Ok((quote!(pgorm::function::Rows<#inner>), quote!(Vec<#inner>)))
            } else if let Some(inner) = unwrap_outer_generic(ty, "Option") {
                Ok((
                    quote!(pgorm::function::OptScalar<#inner>),
                    quote!(Option<#inner>),
                ))
            } else {
                Ok((quote!(pgorm::function::Scalar<#ty>), quote!(#ty)))
            }
        }
        (ReturnType::Type(_, ty), Some(ReturnShape::Void)) => {
            if !is_unit_type(ty) {
                return Err(Error::new(
                    ty.span(),
                    "`returns = \"void\"` requires return type `()` (or omitted)",
                ));
            }
            Ok((quote!(pgorm::function::Void), quote!(())))
        }
        (ReturnType::Type(_, ty), Some(ReturnShape::Scalar)) => {
            Ok((quote!(pgorm::function::Scalar<#ty>), quote!(#ty)))
        }
        (ReturnType::Type(_, ty), Some(ReturnShape::OptScalar)) => {
            let inner = unwrap_outer_generic(ty, "Option").unwrap_or(ty);
            Ok((
                quote!(pgorm::function::OptScalar<#inner>),
                quote!(Option<#inner>),
            ))
        }
        (ReturnType::Type(_, ty), Some(ReturnShape::Row)) => {
            Ok((quote!(pgorm::function::Row<#ty>), quote!(#ty)))
        }
        (ReturnType::Type(_, ty), Some(ReturnShape::OptRow)) => {
            let inner = unwrap_outer_generic(ty, "Option").unwrap_or(ty);
            Ok((
                quote!(pgorm::function::OptRow<#inner>),
                quote!(Option<#inner>),
            ))
        }
        (ReturnType::Type(_, ty), Some(ReturnShape::Rows)) => {
            let inner = unwrap_outer_generic(ty, "Vec").unwrap_or(ty);
            Ok((quote!(pgorm::function::Rows<#inner>), quote!(Vec<#inner>)))
        }
    }
}

fn expand_one(
    docs: Vec<Attribute>,
    vis: Visibility,
    sig: Signature,
    opts: FnOptions,
) -> Result<TokenStream> {
    let fn_ident = sig.ident.clone();
    let sql_name = opts.sql_name.unwrap_or_else(|| fn_ident.to_string());
    validate_ident(&sql_name, fn_ident.span(), "function name")?;
    let schema_lit = match &opts.schema {
        Some(s) => quote!(Some(#s)),
        None => quote!(None),
    };
    let params = parse_params(&sig)?;
    let (ret_marker, ret_output) = resolve_return(&sig.output, opts.returns)?;

    let (access_ty, conn_bound) = match opts.access {
        AccessMode::Reads => (quote!(pgorm::Reads), quote!(pgorm::Connection)),
        AccessMode::Writes => (quote!(pgorm::Writes), quote!(pgorm::ConnectionMut)),
    };

    let casts: Vec<TokenStream> = params
        .iter()
        .map(|p| match &p.cast {
            Some(c) => quote!(Some(#c)),
            None => quote!(None),
        })
        .collect();

    let scope_params: Vec<&ParamSpec> = params.iter().filter(|p| p.scope.is_some()).collect();
    let non_scope_args: Vec<TokenStream> = params
        .iter()
        .filter(|p| p.scope.is_none())
        .map(|p| {
            let ident = &p.ident;
            let ty = &p.ty;
            quote!(#ident: #ty)
        })
        .collect();
    let non_scope_names: Vec<&Ident> = params
        .iter()
        .filter(|p| p.scope.is_none())
        .map(|p| &p.ident)
        .collect();

    let methods = if scope_params.is_empty() {
        let value_exprs: Vec<TokenStream> = params
            .iter()
            .map(|p| {
                let ident = &p.ident;
                quote!(pgorm::pgorm_query::Value::from(#ident))
            })
            .collect();
        quote! {
            /// Stage a typed call to this PostgreSQL function.
            pub fn prepare(#(#non_scope_args),*) -> pgorm::function::DbFunctionCall<#ret_marker, #access_ty> {
                let qualified = pgorm::function::quote_function_name(#schema_lit, #sql_name);
                pgorm::function::DbFunctionCall::from_parts(
                    &qualified,
                    &[#(#casts),*],
                    vec![#(#value_exprs),*],
                )
            }

            /// Execute this PostgreSQL function against `db`.
            pub async fn call<C>(db: &C, #(#non_scope_args),*) -> Result<#ret_output, pgorm::Error>
            where
                C: #conn_bound + ?Sized,
            {
                Self::prepare(#(#non_scope_names),*).exec(db).await
            }
        }
    } else {
        let scope_bounds: Vec<TokenStream> = scope_params
            .iter()
            .filter_map(|p| {
                p.scope.as_ref().map(|s| {
                    let inner = &s.inner_ty;
                    quote!(pgorm::Provides<#inner>)
                })
            })
            .collect();
        let build_stmts: Vec<TokenStream> = params
            .iter()
            .map(|p| match &p.scope {
                Some(ScopeParam { inner_ty, optional: false }) => {
                    let pname = p.ident.to_string();
                    quote! {
                        match pgorm::function::extract_scope::<#inner_ty, Cx>(cx, #sql_name, #pname) {
                            Ok(val) => __values.push(val),
                            Err(err) => return pgorm::function::DbFunctionCall::refused(err),
                        }
                    }
                }
                Some(ScopeParam { inner_ty, optional: true }) => {
                    quote! {
                        match pgorm::function::extract_opt_scope::<#inner_ty, Cx>(cx, #sql_name) {
                            Ok(val) => __values.push(val),
                            Err(err) => return pgorm::function::DbFunctionCall::refused(err),
                        }
                    }
                }
                None => {
                    let ident = &p.ident;
                    quote! {
                        __values.push(pgorm::pgorm_query::Value::from(#ident));
                    }
                }
            })
            .collect();
        quote! {
            /// Stage a typed scoped call to this PostgreSQL function under `cx`.
            pub fn prepare_for<Cx>(
                cx: &Cx,
                #(#non_scope_args),*
            ) -> pgorm::function::DbFunctionCall<#ret_marker, #access_ty>
            where
                Cx: pgorm::ScopeContext #(+ #scope_bounds)*,
            {
                let mut __values = Vec::new();
                #(#build_stmts)*
                let qualified = pgorm::function::quote_function_name(#schema_lit, #sql_name);
                pgorm::function::DbFunctionCall::from_parts(
                    &qualified,
                    &[#(#casts),*],
                    __values,
                )
            }

            /// Execute this scoped PostgreSQL function against `db` under `cx`.
            pub async fn call_for<Cx, C>(
                db: &C,
                cx: &Cx,
                #(#non_scope_args),*
            ) -> Result<#ret_output, pgorm::Error>
            where
                Cx: pgorm::ScopeContext #(+ #scope_bounds)*,
                C: #conn_bound + ?Sized,
            {
                Self::prepare_for(cx, #(#non_scope_names),*).exec(db).await
            }
        }
    };

    Ok(quote! {
        #(#docs)*
        #[derive(Debug, Clone, Copy)]
        #[allow(non_camel_case_types)]
        #vis struct #fn_ident;

        impl #fn_ident {
            #methods
        }
    })
}
