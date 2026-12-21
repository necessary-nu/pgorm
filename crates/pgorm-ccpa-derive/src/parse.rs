//! Attribute parsing helpers for `#[ccpa(..)]`.

use proc_macro2::{Span, TokenStream as TokenStream2};
use quote::{quote, quote_spanned};
use syn::meta::ParseNestedMeta;
use syn::parse::ParseStream;
use syn::spanned::Spanned;
use syn::{DeriveInput, Expr, ExprArray, ExprLit, Ident, Lit, LitBool, LitStr, Token};

/// Emit a `const` block that panics at compile time with `refusal`'s text when
/// `refusal` holds one, spanned at `span`.
// [spec:pgorm:req:ccpa.checks]
pub(crate) fn refusal_const(span: Span, refusal: TokenStream2) -> TokenStream2 {
    quote_spanned! {span=>
        const _: () = {
            const REFUSAL: ::pgorm_ccpa::pgorm::personal::check::Refusal<'static> = #refusal;
            const LEN: usize = REFUSAL.len();
            const BYTES: [u8; LEN] = REFUSAL.bytes::<LEN>();
            if REFUSAL.is_refused() {
                ::core::panic!("{}", ::pgorm_ccpa::pgorm::personal::check::text(&BYTES));
            }
        };
    }
}

pub(crate) fn keys(
    input: &DeriveInput,
    mut key: impl FnMut(&ParseNestedMeta) -> syn::Result<()>,
) -> syn::Result<()> {
    for attr in input.attrs.iter().filter(|a| a.path().is_ident("ccpa")) {
        attr.parse_nested_meta(|meta| key(&meta))?;
    }
    Ok(())
}

/// Emit the typed CCPA trait implementation and the `Under<Ccpa>` JSON
/// serialization implementation for `ident`.
// [spec:pgorm:def:ccpa.regime]
pub(crate) fn facts_impls(
    ident: &Ident,
    ccpa_trait: TokenStream2,
    facts_type: TokenStream2,
    facts: TokenStream2,
) -> TokenStream2 {
    quote! {
        #[automatically_derived]
        impl ::pgorm_ccpa::#ccpa_trait for #ident {
            const FACTS: ::pgorm_ccpa::#facts_type = #facts;
        }

        #[automatically_derived]
        impl ::pgorm_ccpa::pgorm::personal::Under<::pgorm_ccpa::Ccpa> for #ident {
            fn facts() -> ::std::string::String {
                ::pgorm_ccpa::serde_json::to_string(
                    &<Self as ::pgorm_ccpa::#ccpa_trait>::FACTS,
                )
                .unwrap_or_default()
            }
        }
    }
}

pub(crate) fn some_or_none(value: Option<TokenStream2>) -> TokenStream2 {
    match value {
        Some(value) => quote!(::core::option::Option::Some(#value)),
        None => quote!(::core::option::Option::None),
    }
}

/// Parse a single key value of type `T`, refusing duplicate occurrences.
pub(crate) fn parse_once<T: syn::parse::Parse>(
    meta: &ParseNestedMeta,
    slot: &mut Option<T>,
    key: &str,
) -> syn::Result<()> {
    if slot.is_some() {
        return Err(meta.error(format!("`{key}` is given twice")));
    }
    *slot = Some(meta.value()?.parse()?);
    Ok(())
}

/// Parse a list of bare identifiers: `[A, B]` (or a single bare identifier `A`).
pub(crate) fn parse_ident_list(value: ParseStream, key: &str) -> syn::Result<Vec<Ident>> {
    if value.peek(syn::token::Bracket) {
        let array: ExprArray = value.parse()?;
        array
            .elems
            .iter()
            .map(|elem| match elem {
                Expr::Path(path) => path.path.get_ident().cloned().ok_or_else(|| {
                    syn::Error::new(
                        elem.span(),
                        format!(
                            "`{key}` lists identifiers: `{key} = [PerformingServices, Security]`"
                        ),
                    )
                }),
                other => Err(syn::Error::new(
                    other.span(),
                    format!("`{key}` lists identifiers: `{key} = [PerformingServices, Security]`"),
                )),
            })
            .collect()
    } else {
        let ident: Ident = value.parse().map_err(|_| {
            syn::Error::new(
                value.span(),
                format!("`{key}` lists identifiers: `{key} = [PerformingServices, Security]`"),
            )
        })?;
        Ok(vec![ident])
    }
}

pub(crate) fn parse_string_list(value: ParseStream, key: &str) -> syn::Result<Vec<LitStr>> {
    let array: ExprArray = value.parse()?;
    array
        .elems
        .iter()
        .map(|elem| match elem {
            Expr::Lit(ExprLit {
                lit: Lit::Str(lit), ..
            }) => Ok(lit.clone()),
            other => Err(syn::Error::new(
                other.span(),
                format!("`{key}` lists strings: `{key} = [\"..\", ..]`"),
            )),
        })
        .collect()
}

pub(crate) fn parse_significant_decisions(value: ParseStream) -> syn::Result<Vec<(LitStr, Ident)>> {
    let array: ExprArray = value.parse()?;
    let usage = "`significant_decisions` lists `(\"decision\", Kind)` pairs: \
                 `significant_decisions = [(\"hiring\", Employment)]`";
    array
        .elems
        .iter()
        .map(|elem| {
            let Expr::Tuple(tuple) = elem else {
                return Err(syn::Error::new(elem.span(), usage));
            };
            if tuple.elems.len() != 2 {
                return Err(syn::Error::new(tuple.span(), usage));
            }
            let decision = match &tuple.elems[0] {
                Expr::Lit(ExprLit {
                    lit: Lit::Str(lit), ..
                }) => lit.clone(),
                other => return Err(syn::Error::new(other.span(), usage)),
            };
            let kind = match &tuple.elems[1] {
                Expr::Path(path) => path
                    .path
                    .get_ident()
                    .cloned()
                    .ok_or_else(|| syn::Error::new(path.span(), usage))?,
                other => return Err(syn::Error::new(other.span(), usage)),
            };
            Ok((decision, kind))
        })
        .collect()
}

/// Parse `appeal` (flag) or `appeal = true`/`false`, refusing duplicates.
pub(crate) fn parse_flag_or_bool_once(
    meta: &ParseNestedMeta,
    slot: &mut Option<bool>,
    key: &str,
) -> syn::Result<()> {
    if slot.is_some() {
        return Err(meta.error(format!("`{key}` is given twice")));
    }
    if meta.input.peek(Token![=]) {
        let lit: LitBool = meta.value()?.parse()?;
        *slot = Some(lit.value);
        Ok(())
    } else if meta.input.is_empty() || meta.input.peek(Token![,]) {
        *slot = Some(true);
        Ok(())
    } else {
        Err(meta.error(format!("`{key}` is a flag: `#[ccpa({key})]`")))
    }
}
