//! Derive macros for `pgorm-gdpr`: `Recipient`, `Activity`, `Category` and
//! `Hold`.
//!
//! Each derive reads `#[gdpr(..)]` and `#[uk_gdpr(..)]`, implements
//! `Under<Gdpr>` from `#[gdpr(..)]` (or with no keys when neither attribute is
//! given) and `Under<UkGdpr>` from `#[uk_gdpr(..)]` (falling back to
//! `#[gdpr(..)]` where no `#[uk_gdpr(..)]` is given and the two laws read the
//! declaration alike), and evaluates every check of `pgorm_gdpr::check` as a
//! compile-time constant.

use proc_macro::TokenStream;
use proc_macro2::{Span, TokenStream as TokenStream2};
use quote::{quote, quote_spanned};
use syn::meta::ParseNestedMeta;
use syn::parse::ParseStream;
use syn::punctuated::Punctuated;
use syn::spanned::Spanned;
use syn::{
    DeriveInput, Expr, ExprLit, Ident, Lit, LitBool, LitStr, Meta, Token, parse_macro_input,
};

const UK_GDPR_SAFEGUARDS: [&str; 5] = [
    "Adequacy",
    "BindingCorporateRules",
    "Idta",
    "Addendum",
    "Derogation",
];

fn refusal_const(span: Span, refusal: TokenStream2) -> TokenStream2 {
    quote_spanned! {span=>
        const _: () = {
            const REFUSAL: ::pgorm_gdpr::pgorm::personal::check::Refusal<'static> = #refusal;
            const LEN: usize = REFUSAL.len();
            const BYTES: [u8; LEN] = REFUSAL.bytes::<LEN>();
            if REFUSAL.is_refused() {
                ::core::panic!("{}", ::pgorm_gdpr::pgorm::personal::check::text(&BYTES));
            }
        };
    }
}

/// A `const` that panics with `second`'s message only when `first` did not
/// already refuse, avoiding duplicate errors when `UkGdpr` inherits `#[gdpr]`
/// and both would report the same failure.
fn secondary_refusal_const(span: Span, first: TokenStream2, second: TokenStream2) -> TokenStream2 {
    quote_spanned! {span=>
        const _: () = {
            const FIRST: ::pgorm_gdpr::pgorm::personal::check::Refusal<'static> = #first;
            const SECOND: ::pgorm_gdpr::pgorm::personal::check::Refusal<'static> = #second;
            const LEN: usize = SECOND.len();
            const BYTES: [u8; LEN] = SECOND.bytes::<LEN>();
            if !FIRST.is_refused() && SECOND.is_refused() {
                ::core::panic!("{}", ::pgorm_gdpr::pgorm::personal::check::text(&BYTES));
            }
        };
    }
}

fn has_attr(input: &DeriveInput, name: &str) -> bool {
    input.attrs.iter().any(|attr| attr.path().is_ident(name))
}

fn parse_attr_keys(
    input: &DeriveInput,
    attr_name: &str,
    mut on_key: impl FnMut(&ParseNestedMeta) -> syn::Result<()>,
) -> syn::Result<()> {
    for attr in input.attrs.iter().filter(|a| a.path().is_ident(attr_name)) {
        match &attr.meta {
            Meta::Path(_) => {}
            Meta::List(list) if list.tokens.is_empty() => {}
            Meta::List(_) => {
                attr.parse_nested_meta(|meta| on_key(&meta))?;
            }
            Meta::NameValue(_) => {
                return Err(syn::Error::new(
                    attr.span(),
                    format!("expected `#[{attr_name}(..)]` or `#[{attr_name}]`"),
                ));
            }
        }
    }
    Ok(())
}

fn some_or_none(value: Option<TokenStream2>) -> TokenStream2 {
    match value {
        Some(value) => quote!(::core::option::Option::Some(#value)),
        None => quote!(::core::option::Option::None),
    }
}

fn facts_impls(
    ident: &Ident,
    regime_ty: TokenStream2,
    of_trait: TokenStream2,
    facts_ty: TokenStream2,
    facts_expr: TokenStream2,
) -> TokenStream2 {
    quote! {
        #[automatically_derived]
        impl ::pgorm_gdpr::#of_trait<::pgorm_gdpr::#regime_ty> for #ident {
            const FACTS: ::pgorm_gdpr::#facts_ty = #facts_expr;
        }

        #[automatically_derived]
        impl ::pgorm_gdpr::pgorm::personal::Under<::pgorm_gdpr::#regime_ty> for #ident {
            fn facts() -> ::std::string::String {
                ::pgorm_gdpr::serde_json::to_string(
                    &<Self as ::pgorm_gdpr::#of_trait<::pgorm_gdpr::#regime_ty>>::FACTS,
                )
                .unwrap_or_default()
            }
        }
    }
}

/// Best-effort read of `#[pgorm(countries = [".."])]` on a recipient so that
/// when no `#[uk_gdpr]` is given, `Under<UkGdpr>` is emitted only when the
/// `#[gdpr]` facts are also valid under `UkGdpr` (i.e. the two laws read the
/// recipient alike).
fn read_pgorm_countries(input: &DeriveInput) -> Option<Vec<String>> {
    let mut found: Option<Vec<String>> = None;
    for attr in input.attrs.iter().filter(|a| a.path().is_ident("pgorm")) {
        let _ = attr.parse_nested_meta(|meta| {
            if meta.path.is_ident("countries") {
                if let Ok(value) = meta.value()
                    && let Ok(array) = value.parse::<syn::ExprArray>()
                {
                    let mut codes = Vec::new();
                    for elem in &array.elems {
                        if let Expr::Lit(ExprLit {
                            lit: Lit::Str(lit), ..
                        }) = elem
                        {
                            codes.push(lit.value());
                        }
                    }
                    found = Some(codes);
                }
                Ok(())
            } else {
                // Skip other #[pgorm(..)] keys without erroring.
                if let Ok(value) = meta.value() {
                    let _: syn::Result<Expr> = value.parse();
                }
                Ok(())
            }
        });
    }
    found
}

#[derive(Clone)]
struct ParsedTransfer {
    country: LitStr,
    safeguard: Ident,
}

#[derive(Clone, Default)]
struct ParsedRecipient {
    transfers: Option<(Span, Vec<ParsedTransfer>)>,
    organisation: Option<Ident>,
}

fn parse_transfers(value: ParseStream) -> syn::Result<Vec<ParsedTransfer>> {
    let content;
    syn::bracketed!(content in value);
    let mut items = Vec::new();
    while !content.is_empty() {
        let tuple;
        syn::parenthesized!(tuple in content);
        let country: LitStr = tuple.parse()?;
        let _: Token![,] = tuple.parse()?;
        let safeguard: Ident = tuple.parse()?;
        if tuple.peek(Token![,]) {
            let _: Token![,] = tuple.parse()?;
        }
        if !tuple.is_empty() {
            return Err(tuple.error("expected `(\"CC\", Safeguard)`"));
        }
        items.push(ParsedTransfer { country, safeguard });
        if content.peek(Token![,]) {
            let _: Token![,] = content.parse()?;
        } else {
            break;
        }
    }
    Ok(items)
}

fn parse_recipient(input: &DeriveInput, attr_name: &str) -> syn::Result<ParsedRecipient> {
    let mut parsed = ParsedRecipient::default();
    parse_attr_keys(input, attr_name, |meta| {
        if meta.path.is_ident("transfers") {
            if parsed.transfers.is_some() {
                return Err(meta.error("`transfers` is given twice"));
            }
            let value = meta.value()?;
            let items = parse_transfers(value)?;
            parsed.transfers = Some((meta.path.span(), items));
            Ok(())
        } else if meta.path.is_ident("organisation") {
            if parsed.organisation.is_some() {
                return Err(meta.error("`organisation` is given twice"));
            }
            parsed.organisation = Some(meta.value()?.parse()?);
            Ok(())
        } else {
            Err(meta.error(format!(
                "unknown `{attr_name}` key: a recipient takes `transfers` and `organisation`"
            )))
        }
    })?;
    Ok(parsed)
}

fn recipient_facts_tokens(parsed: &ParsedRecipient) -> TokenStream2 {
    let transfers: Vec<TokenStream2> = parsed
        .transfers
        .as_ref()
        .map(|(_, items)| {
            items
                .iter()
                .map(|t| {
                    let country = &t.country;
                    let safeguard = t.safeguard.to_string();
                    quote!(::pgorm_gdpr::Transfer {
                        country: #country,
                        safeguard: #safeguard,
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    let org = some_or_none(parsed.organisation.as_ref().map(|ident| {
        let word = ident.to_string();
        quote!(#word)
    }));
    quote!(::pgorm_gdpr::RecipientFacts {
        transfers: &[#( #transfers ),*],
        organisation: #org,
    })
}

fn recipient_reads_alike_under_uk(countries: &[String], parsed: &ParsedRecipient) -> bool {
    if countries.is_empty() {
        return false;
    }
    let transfers = parsed
        .transfers
        .as_ref()
        .map(|(_, items)| items.as_slice())
        .unwrap_or(&[]);
    for (idx, item) in transfers.iter().enumerate() {
        let code = item.country.value();
        if !countries.iter().any(|c| c == &code) {
            return false;
        }
        if transfers[..idx]
            .iter()
            .any(|prev| prev.country.value() == code)
        {
            return false;
        }
        if code == "GB" {
            return false;
        }
        let sg = item.safeguard.to_string();
        if !UK_GDPR_SAFEGUARDS.contains(&sg.as_str()) {
            return false;
        }
    }
    for code in countries {
        if code != "GB" && !transfers.iter().any(|t| t.country.value() == *code) {
            return false;
        }
    }
    if let Some(org) = &parsed.organisation {
        let sg = org.to_string();
        if !UK_GDPR_SAFEGUARDS.contains(&sg.as_str()) {
            return false;
        }
    }
    true
}

fn recipient_check_tokens(
    ident: &Ident,
    span: Span,
    regime_ty: TokenStream2,
    regime_kind: TokenStream2,
) -> TokenStream2 {
    refusal_const(
        span,
        quote!(::pgorm_gdpr::check::recipient(
            ::pgorm_gdpr::RegimeKind::#regime_kind,
            <#ident as ::pgorm_gdpr::pgorm::personal::Recipient>::NAME,
            <#ident as ::pgorm_gdpr::pgorm::personal::Recipient>::COUNTRIES,
            &<#ident as ::pgorm_gdpr::RecipientOf<::pgorm_gdpr::#regime_ty>>::FACTS,
        )),
    )
}

/// Derive GDPR and UK GDPR facts and compile-time checks for a `Recipient`.
// [spec:pgorm:def:gdpr.regime]
// [spec:pgorm:def:gdpr.recipient]
// [spec:pgorm:req:gdpr.checks]
#[proc_macro_derive(Recipient, attributes(gdpr, uk_gdpr))]
pub fn derive_recipient(input: TokenStream) -> TokenStream {
    let input = parse_macro_input!(input as DeriveInput);
    let has_gdpr = has_attr(&input, "gdpr");
    let has_uk = has_attr(&input, "uk_gdpr");
    let ident = &input.ident;

    let mut out = TokenStream2::new();

    if has_gdpr || !has_uk {
        let gdpr = match parse_recipient(&input, "gdpr") {
            Ok(parsed) => parsed,
            Err(err) => return err.to_compile_error().into(),
        };
        let span = gdpr
            .transfers
            .as_ref()
            .map(|(s, _)| *s)
            .or_else(|| gdpr.organisation.as_ref().map(Ident::span))
            .unwrap_or_else(|| ident.span());
        let facts_expr = recipient_facts_tokens(&gdpr);
        out.extend(facts_impls(
            ident,
            quote!(Gdpr),
            quote!(RecipientOf),
            quote!(RecipientFacts<'static>),
            facts_expr.clone(),
        ));
        out.extend(recipient_check_tokens(
            ident,
            span,
            quote!(Gdpr),
            quote!(Gdpr),
        ));

        if !has_uk
            && let Some(countries) = read_pgorm_countries(&input)
            && recipient_reads_alike_under_uk(&countries, &gdpr)
        {
            out.extend(facts_impls(
                ident,
                quote!(UkGdpr),
                quote!(RecipientOf),
                quote!(RecipientFacts<'static>),
                facts_expr,
            ));
            out.extend(recipient_check_tokens(
                ident,
                span,
                quote!(UkGdpr),
                quote!(UkGdpr),
            ));
        }
    }

    if has_uk {
        let uk = match parse_recipient(&input, "uk_gdpr") {
            Ok(parsed) => parsed,
            Err(err) => return err.to_compile_error().into(),
        };
        let span = uk
            .transfers
            .as_ref()
            .map(|(s, _)| *s)
            .or_else(|| uk.organisation.as_ref().map(Ident::span))
            .unwrap_or_else(|| ident.span());
        let facts_expr = recipient_facts_tokens(&uk);
        out.extend(facts_impls(
            ident,
            quote!(UkGdpr),
            quote!(RecipientOf),
            quote!(RecipientFacts<'static>),
            facts_expr,
        ));
        out.extend(recipient_check_tokens(
            ident,
            span,
            quote!(UkGdpr),
            quote!(UkGdpr),
        ));
    }

    out.into()
}

#[derive(Clone)]
struct ParsedGround {
    kind: Ident,
    law: Option<LitStr>,
}

fn parse_ground(value: ParseStream) -> syn::Result<ParsedGround> {
    let kind: Ident = value.parse()?;
    let law = if value.peek(syn::token::Paren) {
        let inner;
        syn::parenthesized!(inner in value);
        let items = Punctuated::<LitStr, Token![,]>::parse_terminated(&inner)?;
        if items.len() != 1 {
            return Err(syn::Error::new(
                kind.span(),
                "expected a single string naming the law: `AuthorisedByLaw(\"..\")`",
            ));
        }
        items.into_iter().next()
    } else {
        None
    };
    Ok(ParsedGround { kind, law })
}

#[derive(Clone, Default)]
struct ParsedActivity {
    basis: Option<Ident>,
    special: Option<Ident>,
    criminal: Option<ParsedGround>,
    direct_marketing: Option<LitBool>,
    automated: Option<ParsedGround>,
    restricted: Option<Ident>,
}

fn parse_activity(input: &DeriveInput, attr_name: &str) -> syn::Result<ParsedActivity> {
    let mut parsed = ParsedActivity::default();
    parse_attr_keys(input, attr_name, |meta| {
        if meta.path.is_ident("basis") {
            if parsed.basis.is_some() {
                return Err(meta.error("`basis` is given twice"));
            }
            parsed.basis = Some(meta.value()?.parse()?);
            Ok(())
        } else if meta.path.is_ident("special") {
            if parsed.special.is_some() {
                return Err(meta.error("`special` is given twice"));
            }
            parsed.special = Some(meta.value()?.parse()?);
            Ok(())
        } else if meta.path.is_ident("criminal") {
            if parsed.criminal.is_some() {
                return Err(meta.error("`criminal` is given twice"));
            }
            parsed.criminal = Some(parse_ground(meta.value()?)?);
            Ok(())
        } else if meta.path.is_ident("direct_marketing") {
            if parsed.direct_marketing.is_some() {
                return Err(meta.error("`direct_marketing` is given twice"));
            }
            let value = meta.value().map_err(|_| {
                meta.error(
                    "`direct_marketing` takes a boolean: `direct_marketing = true` or `false`",
                )
            })?;
            parsed.direct_marketing = Some(value.parse()?);
            Ok(())
        } else if meta.path.is_ident("automated") {
            if parsed.automated.is_some() {
                return Err(meta.error("`automated` is given twice"));
            }
            parsed.automated = Some(parse_ground(meta.value()?)?);
            Ok(())
        } else if meta.path.is_ident("restricted") {
            if parsed.restricted.is_some() {
                return Err(meta.error("`restricted` is given twice"));
            }
            parsed.restricted = Some(meta.value()?.parse()?);
            Ok(())
        } else {
            Err(meta.error(format!(
                "unknown `{attr_name}` key: an activity takes `basis`, `special`, `criminal`, \
                 `direct_marketing`, `automated` and `restricted`"
            )))
        }
    })?;
    Ok(parsed)
}

fn ground_tokens(ground: &Option<ParsedGround>) -> TokenStream2 {
    some_or_none(ground.as_ref().map(|g| {
        let kind = g.kind.to_string();
        let law = some_or_none(g.law.as_ref().map(|l| quote!(#l)));
        quote!(::pgorm_gdpr::Ground { kind: #kind, law: #law })
    }))
}

fn activity_facts_tokens(parsed: &ParsedActivity) -> TokenStream2 {
    let basis = some_or_none(parsed.basis.as_ref().map(|b| {
        let word = b.to_string();
        quote!(#word)
    }));
    let special = some_or_none(parsed.special.as_ref().map(|s| {
        let word = s.to_string();
        quote!(#word)
    }));
    let criminal = ground_tokens(&parsed.criminal);
    let direct_marketing = some_or_none(parsed.direct_marketing.as_ref().map(|b| quote!(#b)));
    let automated = ground_tokens(&parsed.automated);
    let restricted = some_or_none(parsed.restricted.as_ref().map(|r| {
        let word = r.to_string();
        quote!(#word)
    }));
    quote!(::pgorm_gdpr::ActivityFacts {
        basis: #basis,
        special: #special,
        criminal: #criminal,
        direct_marketing: #direct_marketing,
        automated: #automated,
        restricted: #restricted,
    })
}

fn activity_checks_tokens(
    ident: &Ident,
    parsed: &ParsedActivity,
    regime_ty: TokenStream2,
    regime_kind: TokenStream2,
) -> TokenStream2 {
    let basis_span = parsed.basis.as_ref().map_or(ident.span(), Ident::span);
    let special_span = parsed.special.as_ref().map_or(ident.span(), Ident::span);
    let criminal_span = parsed
        .criminal
        .as_ref()
        .map_or(ident.span(), |g| g.kind.span());
    let dm_span = parsed
        .direct_marketing
        .as_ref()
        .map_or(ident.span(), LitBool::span);
    let automated_span = parsed
        .automated
        .as_ref()
        .map_or(ident.span(), |g| g.kind.span());
    let restricted_span = parsed.restricted.as_ref().map_or(ident.span(), Ident::span);

    let name = quote!(<#ident as ::pgorm_gdpr::pgorm::personal::Activity>::NAME);
    let gate = quote!(<#ident as ::pgorm_gdpr::pgorm::personal::Activity>::GATE);
    let auto_len =
        quote!(<#ident as ::pgorm_gdpr::pgorm::personal::Activity>::AUTOMATED_DECISIONS.len());
    let when_restricted =
        quote!(<#ident as ::pgorm_gdpr::pgorm::personal::Activity>::WHEN_RESTRICTED);
    let typed = quote!(&<#ident as ::pgorm_gdpr::ActivityOf<::pgorm_gdpr::#regime_ty>>::FACTS);

    let checks = [
        refusal_const(
            basis_span,
            quote!(::pgorm_gdpr::check::activity_basis(
                ::pgorm_gdpr::RegimeKind::#regime_kind,
                #name,
                #typed,
            )),
        ),
        refusal_const(
            dm_span,
            quote!(::pgorm_gdpr::check::activity_direct_marketing(#name, #typed)),
        ),
        refusal_const(
            basis_span,
            quote!(::pgorm_gdpr::check::activity_consent_gate(#name, #gate, #typed)),
        ),
        refusal_const(
            dm_span,
            quote!(::pgorm_gdpr::check::activity_direct_marketing_gate(#name, #gate, #typed)),
        ),
        refusal_const(
            special_span,
            quote!(::pgorm_gdpr::check::activity_special(#name, #gate, #typed)),
        ),
        refusal_const(
            criminal_span,
            quote!(::pgorm_gdpr::check::activity_criminal(#name, #typed)),
        ),
        refusal_const(
            automated_span,
            quote!(::pgorm_gdpr::check::activity_automated(#name, #auto_len, #gate, #typed)),
        ),
        refusal_const(
            restricted_span,
            quote!(::pgorm_gdpr::check::activity_restricted(
                #name,
                #when_restricted,
                #gate,
                #typed,
            )),
        ),
    ];

    quote!(#( #checks )*)
}

/// Derive GDPR and UK GDPR facts and compile-time checks for an `Activity`.
// [spec:pgorm:def:gdpr.regime]
// [spec:pgorm:def:gdpr.activity]
// [spec:pgorm:req:gdpr.checks]
#[proc_macro_derive(Activity, attributes(gdpr, uk_gdpr))]
pub fn derive_activity(input: TokenStream) -> TokenStream {
    let input = parse_macro_input!(input as DeriveInput);
    let has_gdpr = has_attr(&input, "gdpr");
    let has_uk = has_attr(&input, "uk_gdpr");
    let ident = &input.ident;

    let mut out = TokenStream2::new();

    if has_gdpr || !has_uk {
        let gdpr = match parse_activity(&input, "gdpr") {
            Ok(parsed) => parsed,
            Err(err) => return err.to_compile_error().into(),
        };
        let facts_expr = activity_facts_tokens(&gdpr);
        out.extend(facts_impls(
            ident,
            quote!(Gdpr),
            quote!(ActivityOf),
            quote!(ActivityFacts<'static>),
            facts_expr.clone(),
        ));
        out.extend(activity_checks_tokens(
            ident,
            &gdpr,
            quote!(Gdpr),
            quote!(Gdpr),
        ));
        if !has_uk {
            // Every activity valid under GDPR is valid under UK GDPR too.
            out.extend(facts_impls(
                ident,
                quote!(UkGdpr),
                quote!(ActivityOf),
                quote!(ActivityFacts<'static>),
                facts_expr,
            ));
        }
    }

    if has_uk {
        let uk = match parse_activity(&input, "uk_gdpr") {
            Ok(parsed) => parsed,
            Err(err) => return err.to_compile_error().into(),
        };
        let facts_expr = activity_facts_tokens(&uk);
        out.extend(facts_impls(
            ident,
            quote!(UkGdpr),
            quote!(ActivityOf),
            quote!(ActivityFacts<'static>),
            facts_expr,
        ));
        out.extend(activity_checks_tokens(
            ident,
            &uk,
            quote!(UkGdpr),
            quote!(UkGdpr),
        ));
    }

    out.into()
}

#[derive(Clone, Default)]
struct ParsedCategory {
    special: Option<Ident>,
    criminal: Option<Span>,
}

fn parse_category(input: &DeriveInput, attr_name: &str) -> syn::Result<ParsedCategory> {
    let mut parsed = ParsedCategory::default();
    parse_attr_keys(input, attr_name, |meta| {
        if meta.path.is_ident("special") {
            if parsed.special.is_some() {
                return Err(meta.error("`special` is given twice"));
            }
            parsed.special = Some(meta.value()?.parse()?);
            Ok(())
        } else if meta.path.is_ident("criminal") {
            if !meta.input.is_empty() && !meta.input.peek(Token![,]) {
                return Err(meta.error(format!("`criminal` is a flag: `#[{attr_name}(criminal)]`")));
            }
            if parsed.criminal.is_some() {
                return Err(meta.error("`criminal` is given twice"));
            }
            parsed.criminal = Some(meta.path.span());
            Ok(())
        } else {
            Err(meta.error(format!(
                "unknown `{attr_name}` key: a category takes `special` and `criminal`"
            )))
        }
    })?;
    Ok(parsed)
}

fn category_facts_tokens(parsed: &ParsedCategory) -> TokenStream2 {
    let special = some_or_none(parsed.special.as_ref().map(|s| {
        let word = s.to_string();
        quote!(#word)
    }));
    let criminal = parsed.criminal.is_some();
    quote!(::pgorm_gdpr::CategoryFacts {
        special: #special,
        criminal: #criminal,
    })
}

fn category_refusal_exprs(
    ident: &Ident,
    regime_ty: TokenStream2,
) -> (TokenStream2, TokenStream2, TokenStream2, TokenStream2) {
    let name = quote!(<#ident as ::pgorm_gdpr::pgorm::personal::DataCategory>::NAME);
    let typed = quote!(&<#ident as ::pgorm_gdpr::CategoryOf<::pgorm_gdpr::#regime_ty>>::FACTS);
    let acts = quote!(
        <<#ident as ::pgorm_gdpr::pgorm::personal::PersonalData>::Activities
            as ::pgorm_gdpr::ActivitiesOf<::pgorm_gdpr::#regime_ty>>
    );
    (
        quote!(::pgorm_gdpr::check::category_kind(#name, #typed)),
        quote!(::pgorm_gdpr::check::category_special(#name, #typed, #acts::WITHOUT_SPECIAL)),
        quote!(::pgorm_gdpr::check::category_criminal(#name, #typed, #acts::WITHOUT_CRIMINAL)),
        quote!(::pgorm_gdpr::check::category_automated_special(
            #name,
            #typed,
            #acts::AUTOMATED_SPECIAL_DISALLOWED,
        )),
    )
}

/// Derive GDPR and UK GDPR facts and compile-time checks for a `PersonalData`
/// category.
// [spec:pgorm:def:gdpr.regime]
// [spec:pgorm:def:gdpr.category]
// [spec:pgorm:req:gdpr.checks]
#[proc_macro_derive(Category, attributes(gdpr, uk_gdpr))]
pub fn derive_category(input: TokenStream) -> TokenStream {
    let input = parse_macro_input!(input as DeriveInput);
    let has_gdpr = has_attr(&input, "gdpr");
    let has_uk = has_attr(&input, "uk_gdpr");
    let ident = &input.ident;

    let mut out = TokenStream2::new();

    if has_gdpr || !has_uk {
        let gdpr = match parse_category(&input, "gdpr") {
            Ok(parsed) => parsed,
            Err(err) => return err.to_compile_error().into(),
        };
        let special_span = gdpr.special.as_ref().map_or(ident.span(), Ident::span);
        let criminal_span = gdpr.criminal.unwrap_or_else(|| ident.span());
        let facts_expr = category_facts_tokens(&gdpr);
        out.extend(facts_impls(
            ident,
            quote!(Gdpr),
            quote!(CategoryOf),
            quote!(CategoryFacts<'static>),
            facts_expr.clone(),
        ));
        let (kind_g, special_g, criminal_g, auto_g) = category_refusal_exprs(ident, quote!(Gdpr));
        out.extend(refusal_const(special_span, kind_g));
        out.extend(refusal_const(special_span, special_g.clone()));
        out.extend(refusal_const(criminal_span, criminal_g.clone()));
        out.extend(refusal_const(special_span, auto_g.clone()));

        if !has_uk {
            out.extend(facts_impls(
                ident,
                quote!(UkGdpr),
                quote!(CategoryOf),
                quote!(CategoryFacts<'static>),
                facts_expr,
            ));
            // Check UkGdpr activity facts too when an activity overrides
            // #[uk_gdpr] separately, without duplicating errors already
            // reported under Gdpr.
            let (_, special_u, criminal_u, auto_u) = category_refusal_exprs(ident, quote!(UkGdpr));
            out.extend(secondary_refusal_const(special_span, special_g, special_u));
            out.extend(secondary_refusal_const(
                criminal_span,
                criminal_g,
                criminal_u,
            ));
            out.extend(secondary_refusal_const(special_span, auto_g, auto_u));
        }
    }

    if has_uk {
        let uk = match parse_category(&input, "uk_gdpr") {
            Ok(parsed) => parsed,
            Err(err) => return err.to_compile_error().into(),
        };
        let special_span = uk.special.as_ref().map_or(ident.span(), Ident::span);
        let criminal_span = uk.criminal.unwrap_or_else(|| ident.span());
        let facts_expr = category_facts_tokens(&uk);
        out.extend(facts_impls(
            ident,
            quote!(UkGdpr),
            quote!(CategoryOf),
            quote!(CategoryFacts<'static>),
            facts_expr,
        ));
        let (kind_u, special_u, criminal_u, auto_u) = category_refusal_exprs(ident, quote!(UkGdpr));
        out.extend(refusal_const(special_span, kind_u));
        out.extend(refusal_const(special_span, special_u));
        out.extend(refusal_const(criminal_span, criminal_u));
        out.extend(refusal_const(special_span, auto_u));
    }

    out.into()
}

#[derive(Clone, Default)]
struct ParsedHold {
    ground: Option<Ident>,
}

fn parse_hold(input: &DeriveInput, attr_name: &str) -> syn::Result<ParsedHold> {
    let mut parsed = ParsedHold::default();
    parse_attr_keys(input, attr_name, |meta| {
        if meta.path.is_ident("ground") {
            if parsed.ground.is_some() {
                return Err(meta.error("`ground` is given twice"));
            }
            parsed.ground = Some(meta.value()?.parse()?);
            Ok(())
        } else {
            Err(meta.error(format!("unknown `{attr_name}` key: a hold takes `ground`")))
        }
    })?;
    Ok(parsed)
}

fn hold_facts_tokens(parsed: &ParsedHold) -> TokenStream2 {
    let ground = some_or_none(parsed.ground.as_ref().map(|g| {
        let word = g.to_string();
        quote!(#word)
    }));
    quote!(::pgorm_gdpr::HoldFacts { ground: #ground })
}

fn hold_check_tokens(ident: &Ident, span: Span, regime_ty: TokenStream2) -> TokenStream2 {
    refusal_const(
        span,
        quote!(::pgorm_gdpr::check::hold_ground(
            <#ident as ::pgorm_gdpr::pgorm::personal::Hold>::NAME,
            &<#ident as ::pgorm_gdpr::HoldOf<::pgorm_gdpr::#regime_ty>>::FACTS,
        )),
    )
}

/// Derive GDPR and UK GDPR facts and compile-time checks for a `Hold`.
// [spec:pgorm:def:gdpr.regime]
// [spec:pgorm:def:gdpr.hold]
// [spec:pgorm:req:gdpr.checks]
#[proc_macro_derive(Hold, attributes(gdpr, uk_gdpr))]
pub fn derive_hold(input: TokenStream) -> TokenStream {
    let input = parse_macro_input!(input as DeriveInput);
    let has_gdpr = has_attr(&input, "gdpr");
    let has_uk = has_attr(&input, "uk_gdpr");
    let ident = &input.ident;

    let mut out = TokenStream2::new();

    if has_gdpr || !has_uk {
        let gdpr = match parse_hold(&input, "gdpr") {
            Ok(parsed) => parsed,
            Err(err) => return err.to_compile_error().into(),
        };
        let span = gdpr.ground.as_ref().map_or(ident.span(), Ident::span);
        let facts_expr = hold_facts_tokens(&gdpr);
        out.extend(facts_impls(
            ident,
            quote!(Gdpr),
            quote!(HoldOf),
            quote!(HoldFacts<'static>),
            facts_expr.clone(),
        ));
        out.extend(hold_check_tokens(ident, span, quote!(Gdpr)));
        if !has_uk {
            out.extend(facts_impls(
                ident,
                quote!(UkGdpr),
                quote!(HoldOf),
                quote!(HoldFacts<'static>),
                facts_expr,
            ));
        }
    }

    if has_uk {
        let uk = match parse_hold(&input, "uk_gdpr") {
            Ok(parsed) => parsed,
            Err(err) => return err.to_compile_error().into(),
        };
        let span = uk.ground.as_ref().map_or(ident.span(), Ident::span);
        let facts_expr = hold_facts_tokens(&uk);
        out.extend(facts_impls(
            ident,
            quote!(UkGdpr),
            quote!(HoldOf),
            quote!(HoldFacts<'static>),
            facts_expr,
        ));
        out.extend(hold_check_tokens(ident, span, quote!(UkGdpr)));
    }

    out.into()
}
