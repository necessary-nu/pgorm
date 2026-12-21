//! Derive macros for [`pgorm_app`](https://docs.rs/pgorm-app)'s Australian
//! Privacy Principles (`Apps`) regime.
//!
//! Each derive reads `#[app(..)]` on a declaration that also derives the core
//! `pgorm::personal` trait (`Recipient`, `Activity`, `PersonalData`, or
//! `Hold`), writes its typed facts constant and `Under<Apps>` JSON
//! implementation, and emits compile-time constant checks over
//! `pgorm_app::check` so that invalid declarations fail to compile in the
//! regime's own words.

#![warn(missing_docs)]
#![deny(
    missing_debug_implementations,
    clippy::missing_panics_doc,
    clippy::unwrap_used,
    clippy::print_stderr,
    clippy::print_stdout
)]

use proc_macro::TokenStream;
use proc_macro2::{Span, TokenStream as TokenStream2};
use quote::{quote, quote_spanned};
use syn::meta::ParseNestedMeta;
use syn::spanned::Spanned;
use syn::{
    DeriveInput, Expr, ExprArray, ExprCall, ExprLit, ExprPath, ExprTuple, Ident, Lit, LitBool,
    LitStr, Token, parse_macro_input,
};

/// Emit a `const` item that panics at compile time with `refusal`'s message
/// whenever `refusal.is_refused()` is true, spanned at `span`.
fn refusal_const(span: Span, refusal: TokenStream2) -> TokenStream2 {
    quote_spanned! {span=>
        const _: () = {
            const REFUSAL: ::pgorm_app::pgorm::personal::check::Refusal<'static> = #refusal;
            const LEN: usize = REFUSAL.len();
            const BYTES: [u8; LEN] = REFUSAL.bytes::<LEN>();
            if REFUSAL.is_refused() {
                ::core::panic!("{}", ::pgorm_app::pgorm::personal::check::text(&BYTES));
            }
        };
    }
}

fn app_keys(
    input: &DeriveInput,
    mut key: impl FnMut(&ParseNestedMeta<'_>) -> syn::Result<()>,
) -> syn::Result<()> {
    for attr in input.attrs.iter().filter(|a| a.path().is_ident("app")) {
        attr.parse_nested_meta(|meta| key(&meta))?;
    }
    Ok(())
}

fn some_or_none(value: Option<TokenStream2>) -> TokenStream2 {
    match value {
        Some(value) => quote!(::core::option::Option::Some(#value)),
        None => quote!(::core::option::Option::None),
    }
}

fn parse_overseas_ground(ident: &Ident) -> syn::Result<TokenStream2> {
    match ident.to_string().as_str() {
        "ReasonableSteps" => Ok(quote!(::pgorm_app::OverseasGround::ReasonableSteps)),
        "SimilarLaw" => Ok(quote!(::pgorm_app::OverseasGround::SimilarLaw)),
        "Consent" => Ok(quote!(::pgorm_app::OverseasGround::Consent)),
        "AuthorisedByLaw" => Ok(quote!(::pgorm_app::OverseasGround::AuthorisedByLaw)),
        "PermittedGeneralSituation" => Ok(quote!(
            ::pgorm_app::OverseasGround::PermittedGeneralSituation
        )),
        "InternationalAgreement" => Ok(quote!(::pgorm_app::OverseasGround::InternationalAgreement)),
        "Enforcement" => Ok(quote!(::pgorm_app::OverseasGround::Enforcement)),
        other => Err(syn::Error::new(
            ident.span(),
            format!(
                "unknown `overseas` ground `{other}`: APP 8 takes `ReasonableSteps`, \
                 `SimilarLaw`, `Consent`, `AuthorisedByLaw`, `PermittedGeneralSituation`, \
                 `InternationalAgreement` or `Enforcement`"
            ),
        )),
    }
}

fn parse_overseas_list(meta: &ParseNestedMeta<'_>) -> syn::Result<Vec<(LitStr, TokenStream2)>> {
    let array: ExprArray = meta.value()?.parse()?;
    let mut entries = Vec::with_capacity(array.elems.len());
    for elem in &array.elems {
        let Expr::Tuple(ExprTuple { elems, .. }) = elem else {
            return Err(syn::Error::new(
                elem.span(),
                "`overseas` entries are `(\"CC\", Ground)` pairs, e.g. `(\"US\", ReasonableSteps)`",
            ));
        };
        let mut iter = elems.iter();
        let (Some(first), Some(second), None) = (iter.next(), iter.next(), iter.next()) else {
            return Err(syn::Error::new(
                elem.span(),
                "`overseas` entries are 2-tuples `(\"CC\", Ground)`",
            ));
        };
        let Expr::Lit(ExprLit {
            lit: Lit::Str(code),
            ..
        }) = first
        else {
            return Err(syn::Error::new(
                first.span(),
                "the first element of an `overseas` entry is a country code string, e.g. `\"US\"`",
            ));
        };
        let Expr::Path(ExprPath { path, .. }) = second else {
            return Err(syn::Error::new(
                second.span(),
                "the second element of an `overseas` entry is an APP 8 ground identifier",
            ));
        };
        let Some(ground_ident) = path.get_ident() else {
            return Err(syn::Error::new(
                second.span(),
                "the second element of an `overseas` entry is an APP 8 ground identifier",
            ));
        };
        let ground = parse_overseas_ground(ground_ident)?;
        entries.push((code.clone(), ground));
    }
    Ok(entries)
}

/// Derive `Under<Apps>` and `AppRecipient` on a `#[derive(Recipient)]` unit
/// struct.
///
/// Reads `#[app(overseas = [("US", ReasonableSteps), ..])]` for recipients
/// disclosing outside Australia. An Australia-only recipient takes no key.
// [spec:pgorm:def:app.regime]
// [spec:pgorm:def:app.recipient]
// [spec:pgorm:req:app.checks]
#[proc_macro_derive(Recipient, attributes(app))]
pub fn derive_recipient(input: TokenStream) -> TokenStream {
    let input = parse_macro_input!(input as DeriveInput);
    let mut overseas: Option<Vec<(LitStr, TokenStream2)>> = None;
    let read = app_keys(&input, |meta| {
        if meta.path.is_ident("overseas") {
            if overseas.is_some() {
                return Err(meta.error("`overseas` is given twice"));
            }
            overseas = Some(parse_overseas_list(meta)?);
            Ok(())
        } else {
            Err(meta.error("unknown `app` key: a recipient takes `overseas`"))
        }
    });
    if let Err(error) = read {
        return error.to_compile_error().into();
    }
    let ident = &input.ident;
    let entries = overseas.unwrap_or_default();
    let codes: Vec<&LitStr> = entries.iter().map(|(code, _)| code).collect();
    let pairs: Vec<TokenStream2> = entries
        .iter()
        .map(|(code, ground)| quote!((#code, #ground)))
        .collect();

    let name = quote!(<#ident as ::pgorm_app::pgorm::personal::Recipient>::NAME);
    let countries = quote!(<#ident as ::pgorm_app::pgorm::personal::Recipient>::COUNTRIES);

    let mut checks = Vec::with_capacity(entries.len() + 1);
    for (index, code) in codes.iter().enumerate() {
        checks.push(refusal_const(
            code.span(),
            quote!(::pgorm_app::check::overseas_entry(
                #name,
                #countries,
                &[#( #codes ),*],
                #index,
            )),
        ));
    }
    checks.push(refusal_const(
        ident.span(),
        quote!(::pgorm_app::check::overseas_missing(
            #name,
            #countries,
            &[#( #codes ),*],
        )),
    ));

    quote! {
        #[automatically_derived]
        impl ::pgorm_app::AppRecipient for #ident {
            const OVERSEAS: &'static [(&'static str, ::pgorm_app::OverseasGround)] = &[#( #pairs ),*];
        }

        #[automatically_derived]
        impl ::pgorm_app::pgorm::personal::Under<::pgorm_app::Apps> for #ident {
            fn facts() -> ::std::string::String {
                let facts = ::pgorm_app::RecipientFacts::from_pairs(
                    <Self as ::pgorm_app::AppRecipient>::OVERSEAS,
                );
                ::pgorm_app::serde_json::to_string(&facts).unwrap_or_default()
            }
        }

        #( #checks )*
    }
    .into()
}

fn parse_purpose(expr: &Expr) -> syn::Result<TokenStream2> {
    match expr {
        Expr::Path(ExprPath { path, .. }) => {
            let Some(ident) = path.get_ident() else {
                return Err(syn::Error::new(
                    expr.span(),
                    "unknown `purpose`: APP 6 takes `Primary`, `Consent`, `Expected(Related)`, \
                     `Expected(DirectlyRelated)`, `AuthorisedByLaw`, `PermittedGeneralSituation`, \
                     `PermittedHealthSituation` or `Enforcement`",
                ));
            };
            match ident.to_string().as_str() {
                "Primary" => Ok(quote!(::pgorm_app::Purpose::Primary)),
                "Consent" => Ok(quote!(::pgorm_app::Purpose::Consent)),
                "AuthorisedByLaw" => Ok(quote!(::pgorm_app::Purpose::AuthorisedByLaw)),
                "PermittedGeneralSituation" => {
                    Ok(quote!(::pgorm_app::Purpose::PermittedGeneralSituation))
                }
                "PermittedHealthSituation" => {
                    Ok(quote!(::pgorm_app::Purpose::PermittedHealthSituation))
                }
                "Enforcement" => Ok(quote!(::pgorm_app::Purpose::Enforcement)),
                "Expected" => Err(syn::Error::new(
                    ident.span(),
                    "`Expected` takes `Related` or `DirectlyRelated`: `Expected(Related)` or \
                     `Expected(DirectlyRelated)`",
                )),
                other => Err(syn::Error::new(
                    ident.span(),
                    format!(
                        "unknown `purpose` `{other}`: APP 6 takes `Primary`, `Consent`, \
                         `Expected(Related)`, `Expected(DirectlyRelated)`, `AuthorisedByLaw`, \
                         `PermittedGeneralSituation`, `PermittedHealthSituation` or `Enforcement`"
                    ),
                )),
            }
        }
        Expr::Call(ExprCall { func, args, .. }) => {
            let Expr::Path(ExprPath { path, .. }) = &**func else {
                return Err(syn::Error::new(
                    expr.span(),
                    "unknown `purpose`: expected `Expected(Related)` or \
                     `Expected(DirectlyRelated)`",
                ));
            };
            if !path.is_ident("Expected") {
                return Err(syn::Error::new(
                    path.span(),
                    "only `Expected(..)` takes an argument: `Expected(Related)` or \
                     `Expected(DirectlyRelated)`",
                ));
            }
            let mut iter = args.iter();
            let (Some(arg), None) = (iter.next(), iter.next()) else {
                return Err(syn::Error::new(
                    expr.span(),
                    "`Expected` takes one argument: `Expected(Related)` or \
                     `Expected(DirectlyRelated)`",
                ));
            };
            let Expr::Path(ExprPath { path: arg_path, .. }) = arg else {
                return Err(syn::Error::new(
                    arg.span(),
                    "`Expected` takes `Related` or `DirectlyRelated`",
                ));
            };
            match arg_path.get_ident().map(ToString::to_string).as_deref() {
                Some("Related") => Ok(quote!(::pgorm_app::Purpose::Expected(
                    ::pgorm_app::Relation::Related
                ))),
                Some("DirectlyRelated") => Ok(quote!(::pgorm_app::Purpose::Expected(
                    ::pgorm_app::Relation::DirectlyRelated
                ))),
                _ => Err(syn::Error::new(
                    arg.span(),
                    "`Expected` takes `Related` or `DirectlyRelated`",
                )),
            }
        }
        _ => Err(syn::Error::new(
            expr.span(),
            "unknown `purpose`: APP 6 takes `Primary`, `Consent`, `Expected(Related)`, \
             `Expected(DirectlyRelated)`, `AuthorisedByLaw`, `PermittedGeneralSituation`, \
             `PermittedHealthSituation` or `Enforcement`",
        )),
    }
}

/// Derive `Under<Apps>` and `AppActivity` on a `#[derive(Activity)]` unit
/// struct.
///
/// Reads `#[app(purpose = .., direct_marketing = true | false)]`; both keys
/// are required.
// [spec:pgorm:def:app.regime]
// [spec:pgorm:def:app.activity]
// [spec:pgorm:req:app.checks]
#[proc_macro_derive(Activity, attributes(app))]
pub fn derive_activity(input: TokenStream) -> TokenStream {
    let input = parse_macro_input!(input as DeriveInput);
    let mut purpose: Option<(TokenStream2, Span)> = None;
    let mut direct_marketing: Option<LitBool> = None;

    let read = app_keys(&input, |meta| {
        if meta.path.is_ident("purpose") {
            if purpose.is_some() {
                return Err(meta.error("`purpose` is given twice"));
            }
            let expr: Expr = meta.value()?.parse()?;
            let span = expr.span();
            let parsed = parse_purpose(&expr)?;
            purpose = Some((parsed, span));
            Ok(())
        } else if meta.path.is_ident("direct_marketing") {
            if direct_marketing.is_some() {
                return Err(meta.error("`direct_marketing` is given twice"));
            }
            direct_marketing = Some(meta.value()?.parse()?);
            Ok(())
        } else {
            Err(meta.error("unknown `app` key: an activity takes `purpose` and `direct_marketing`"))
        }
    });
    if let Err(error) = read {
        return error.to_compile_error().into();
    }

    let ident = &input.ident;
    let purpose_span = purpose.as_ref().map_or(ident.span(), |(_, span)| *span);
    let dm_span = direct_marketing
        .as_ref()
        .map_or(ident.span(), LitBool::span);
    let purpose_tokens = some_or_none(purpose.map(|(tokens, _)| tokens));
    let dm_tokens = some_or_none(direct_marketing.map(|lit| quote!(#lit)));

    let name = quote!(<#ident as ::pgorm_app::pgorm::personal::Activity>::NAME);
    let gate = quote!(<#ident as ::pgorm_app::pgorm::personal::Activity>::GATE);
    let typed = quote!(&<#ident as ::pgorm_app::AppActivity>::FACTS);

    let checks = [
        refusal_const(
            ident.span(),
            quote!(::pgorm_app::check::purpose(#name, #typed)),
        ),
        refusal_const(
            ident.span(),
            quote!(::pgorm_app::check::direct_marketing(#name, #typed)),
        ),
        refusal_const(
            purpose_span,
            quote!(::pgorm_app::check::consent_gate(#name, #gate, #typed)),
        ),
        refusal_const(
            dm_span,
            quote!(::pgorm_app::check::direct_marketing_gate(#name, #gate, #typed)),
        ),
    ];

    quote! {
        #[automatically_derived]
        impl ::pgorm_app::AppActivity for #ident {
            const FACTS: ::pgorm_app::ActivityFacts = ::pgorm_app::ActivityFacts {
                purpose: #purpose_tokens,
                direct_marketing: #dm_tokens,
            };
        }

        #[automatically_derived]
        impl ::pgorm_app::pgorm::personal::Under<::pgorm_app::Apps> for #ident {
            fn facts() -> ::std::string::String {
                ::pgorm_app::serde_json::to_string(
                    &<Self as ::pgorm_app::AppActivity>::FACTS,
                )
                .unwrap_or_default()
            }
        }

        #( #checks )*
    }
    .into()
}

fn parse_sensitive_kind(ident: &Ident) -> syn::Result<TokenStream2> {
    match ident.to_string().as_str() {
        "RacialOrEthnicOrigin" => Ok(quote!(::pgorm_app::SensitiveKind::RacialOrEthnicOrigin)),
        "PoliticalOpinions" => Ok(quote!(::pgorm_app::SensitiveKind::PoliticalOpinions)),
        "PoliticalAssociation" => Ok(quote!(::pgorm_app::SensitiveKind::PoliticalAssociation)),
        "ReligiousBeliefs" => Ok(quote!(::pgorm_app::SensitiveKind::ReligiousBeliefs)),
        "PhilosophicalBeliefs" => Ok(quote!(::pgorm_app::SensitiveKind::PhilosophicalBeliefs)),
        "ProfessionalOrTradeAssociation" => Ok(quote!(
            ::pgorm_app::SensitiveKind::ProfessionalOrTradeAssociation
        )),
        "TradeUnion" => Ok(quote!(::pgorm_app::SensitiveKind::TradeUnion)),
        "SexualOrientationOrPractices" => Ok(quote!(
            ::pgorm_app::SensitiveKind::SexualOrientationOrPractices
        )),
        "CriminalRecord" => Ok(quote!(::pgorm_app::SensitiveKind::CriminalRecord)),
        "Health" => Ok(quote!(::pgorm_app::SensitiveKind::Health)),
        "Genetic" => Ok(quote!(::pgorm_app::SensitiveKind::Genetic)),
        "BiometricForVerification" => {
            Ok(quote!(::pgorm_app::SensitiveKind::BiometricForVerification))
        }
        "BiometricTemplate" => Ok(quote!(::pgorm_app::SensitiveKind::BiometricTemplate)),
        other => Err(syn::Error::new(
            ident.span(),
            format!(
                "unknown `sensitive` kind `{other}`: s 6(1) takes `RacialOrEthnicOrigin`, \
                 `PoliticalOpinions`, `PoliticalAssociation`, `ReligiousBeliefs`, \
                 `PhilosophicalBeliefs`, `ProfessionalOrTradeAssociation`, `TradeUnion`, \
                 `SexualOrientationOrPractices`, `CriminalRecord`, `Health`, `Genetic`, \
                 `BiometricForVerification` or `BiometricTemplate`"
            ),
        )),
    }
}

fn parse_sensitive_collection(expr: &Expr) -> syn::Result<(TokenStream2, bool)> {
    match expr {
        Expr::Path(ExprPath { path, .. }) if path.is_ident("Consent") => {
            Ok((quote!(::pgorm_app::SensitiveCollection::Consent), false))
        }
        Expr::Path(ExprPath { path, .. }) if path.is_ident("Exception") => Err(syn::Error::new(
            path.span(),
            "`Exception` names the APP 3.4 exception as a string: `Exception(\"..\")`",
        )),
        Expr::Call(ExprCall { func, args, .. }) => {
            let Expr::Path(ExprPath { path, .. }) = &**func else {
                return Err(syn::Error::new(
                    expr.span(),
                    "`sensitive_collection` takes `Consent` or `Exception(\"..\")`",
                ));
            };
            if !path.is_ident("Exception") {
                return Err(syn::Error::new(
                    path.span(),
                    "`sensitive_collection` takes `Consent` or `Exception(\"..\")`",
                ));
            }
            let mut iter = args.iter();
            let (Some(arg), None) = (iter.next(), iter.next()) else {
                return Err(syn::Error::new(
                    expr.span(),
                    "`Exception` takes one string argument: `Exception(\"..\")`",
                ));
            };
            let Expr::Lit(ExprLit {
                lit: Lit::Str(lit), ..
            }) = arg
            else {
                return Err(syn::Error::new(
                    arg.span(),
                    "`Exception` takes a string literal naming the APP 3.4 exception",
                ));
            };
            let is_empty = lit.value().trim().is_empty();
            Ok((
                quote!(::pgorm_app::SensitiveCollection::Exception(
                    ::std::string::String::from(#lit)
                )),
                is_empty,
            ))
        }
        _ => Err(syn::Error::new(
            expr.span(),
            "`sensitive_collection` takes `Consent` or `Exception(\"..\")`",
        )),
    }
}

fn parse_collected_from(ident: &Ident) -> syn::Result<TokenStream2> {
    match ident.to_string().as_str() {
        "Consent" => Ok(quote!(::pgorm_app::CollectedFrom::Consent)),
        "AuthorisedByLaw" => Ok(quote!(::pgorm_app::CollectedFrom::AuthorisedByLaw)),
        "Impracticable" => Ok(quote!(::pgorm_app::CollectedFrom::Impracticable)),
        other => Err(syn::Error::new(
            ident.span(),
            format!(
                "unknown `collected_from` ground `{other}`: APP 3.6 takes `Consent`, \
                 `AuthorisedByLaw` or `Impracticable`"
            ),
        )),
    }
}

/// Inspect `#[pgorm(..)]` attributes on a `PersonalData` declaration to check
/// whether `source = third_party(..)` was declared.
fn pgorm_source_is_third_party(input: &DeriveInput) -> Option<Span> {
    let mut found = None;
    for attr in input.attrs.iter().filter(|a| a.path().is_ident("pgorm")) {
        let _ = attr.parse_nested_meta(|meta| {
            if meta.path.is_ident("source") {
                if let Ok(value) = meta.value()
                    && let Ok(expr) = value.parse::<Expr>()
                    && let Expr::Call(call) = &expr
                    && let Expr::Path(p) = &*call.func
                    && p.path.is_ident("third_party")
                {
                    found = Some(expr.span());
                }
            } else if meta.input.peek(Token![=]) {
                let _: Expr = meta.value()?.parse()?;
            } else if meta.input.peek(syn::token::Paren) {
                let content;
                syn::parenthesized!(content in meta.input);
                let _: TokenStream2 = content.parse()?;
            }
            Ok(())
        });
    }
    found
}

/// Derive `Under<Apps>` and `AppCategory` on a `#[derive(PersonalData)]` unit
/// struct.
///
/// Reads optional `#[app(sensitive = .., sensitive_collection = ..,
/// collected_from = ..)]` and checks `#[pgorm(source = third_party(..))]` on
/// the same declaration as well as its activities' `app::Activity` facts.
// [spec:pgorm:def:app.regime]
// [spec:pgorm:def:app.category]
// [spec:pgorm:req:app.checks]
#[proc_macro_derive(Category, attributes(app))]
pub fn derive_category(input: TokenStream) -> TokenStream {
    let input = parse_macro_input!(input as DeriveInput);
    let mut sensitive: Option<(TokenStream2, Span)> = None;
    let mut sensitive_collection: Option<(TokenStream2, bool, Span)> = None;
    let mut collected_from: Option<(TokenStream2, Span)> = None;

    let read = app_keys(&input, |meta| {
        if meta.path.is_ident("sensitive") {
            if sensitive.is_some() {
                return Err(meta.error("`sensitive` is given twice"));
            }
            let ident: Ident = meta.value()?.parse()?;
            let span = ident.span();
            let parsed = parse_sensitive_kind(&ident)?;
            sensitive = Some((parsed, span));
            Ok(())
        } else if meta.path.is_ident("sensitive_collection") {
            if sensitive_collection.is_some() {
                return Err(meta.error("`sensitive_collection` is given twice"));
            }
            let expr: Expr = meta.value()?.parse()?;
            let span = expr.span();
            let (parsed, is_empty) = parse_sensitive_collection(&expr)?;
            sensitive_collection = Some((parsed, is_empty, span));
            Ok(())
        } else if meta.path.is_ident("collected_from") {
            if collected_from.is_some() {
                return Err(meta.error("`collected_from` is given twice"));
            }
            let ident: Ident = meta.value()?.parse()?;
            let span = ident.span();
            let parsed = parse_collected_from(&ident)?;
            collected_from = Some((parsed, span));
            Ok(())
        } else {
            Err(meta.error(
                "unknown `app` key: a category takes `sensitive`, `sensitive_collection` and \
                 `collected_from`",
            ))
        }
    });
    if let Err(error) = read {
        return error.to_compile_error().into();
    }

    let ident = &input.ident;
    let sensitive_span = sensitive.as_ref().map(|(_, span)| *span);
    let sc_span = sensitive_collection
        .as_ref()
        .map(|(_, _, span)| *span)
        .or(sensitive_span)
        .unwrap_or_else(|| ident.span());
    let third_party_span = pgorm_source_is_third_party(&input);
    let is_third_party = third_party_span.is_some();
    let cf_span = third_party_span
        .or_else(|| collected_from.as_ref().map(|(_, span)| *span))
        .unwrap_or_else(|| ident.span());

    let has_sensitive_collection = sensitive_collection.is_some();
    let empty_sensitive_exception = sensitive_collection
        .as_ref()
        .is_some_and(|(_, is_empty, _)| *is_empty);

    let sensitive_tokens = some_or_none(sensitive.map(|(t, _)| t));
    let sc_tokens = some_or_none(sensitive_collection.map(|(t, _, _)| t));
    let cf_tokens = some_or_none(collected_from.map(|(t, _)| t));

    let name = quote!(<#ident as ::pgorm_app::pgorm::personal::DataCategory>::NAME);
    let typed = quote!(&<#ident as ::pgorm_app::AppCategory>::FACTS);
    let activities = quote!(
        <#ident as ::pgorm_app::pgorm::personal::PersonalData>::Activities
    );

    let checks = [
        refusal_const(
            sc_span,
            quote!(::pgorm_app::check::sensitive_collection(#name, #typed)),
        ),
        refusal_const(
            cf_span,
            quote!(::pgorm_app::check::collected_from(#name, #is_third_party, #typed)),
        ),
        refusal_const(
            sensitive_span.unwrap_or_else(|| ident.span()),
            quote!(::pgorm_app::check::sensitive_expected_related(
                #name,
                #typed,
                <#activities as ::pgorm_app::AppActivities>::EXPECTED_RELATED,
            )),
        ),
        refusal_const(
            sensitive_span.unwrap_or_else(|| ident.span()),
            quote!(::pgorm_app::check::sensitive_direct_marketing(
                #name,
                #typed,
                <#activities as ::pgorm_app::AppActivities>::UNCONSENTED_DIRECT_MARKETING,
            )),
        ),
    ];

    quote! {
        #[automatically_derived]
        impl ::pgorm_app::AppCategory for #ident {
            const FACTS: ::pgorm_app::CategoryCheckFacts = ::pgorm_app::CategoryCheckFacts {
                sensitive: #sensitive_tokens,
                has_sensitive_collection: #has_sensitive_collection,
                empty_sensitive_exception: #empty_sensitive_exception,
                collected_from: #cf_tokens,
            };
        }

        #[automatically_derived]
        impl ::pgorm_app::pgorm::personal::Under<::pgorm_app::Apps> for #ident {
            fn facts() -> ::std::string::String {
                let facts = ::pgorm_app::CategoryFacts {
                    sensitive: #sensitive_tokens,
                    sensitive_collection: #sc_tokens,
                    collected_from: #cf_tokens,
                };
                ::pgorm_app::serde_json::to_string(&facts).unwrap_or_default()
            }
        }

        #( #checks )*
    }
    .into()
}

fn parse_hold_reason(ident: &Ident) -> syn::Result<TokenStream2> {
    match ident.to_string().as_str() {
        "RequiredByLaw" => Ok(quote!(::pgorm_app::HoldReason::RequiredByLaw)),
        "CommonwealthRecord" => Ok(quote!(::pgorm_app::HoldReason::CommonwealthRecord)),
        other => Err(syn::Error::new(
            ident.span(),
            format!(
                "unknown `reason` `{other}`: APP 11.2 takes `RequiredByLaw` or \
                 `CommonwealthRecord`"
            ),
        )),
    }
}

/// Derive `Under<Apps>` and `AppHold` on a `#[derive(Hold)]` unit struct.
///
/// Reads `#[app(reason = RequiredByLaw | CommonwealthRecord)]`; `reason` is
/// required.
// [spec:pgorm:def:app.regime]
// [spec:pgorm:def:app.hold]
// [spec:pgorm:req:app.checks]
#[proc_macro_derive(Hold, attributes(app))]
pub fn derive_hold(input: TokenStream) -> TokenStream {
    let input = parse_macro_input!(input as DeriveInput);
    let mut reason: Option<(TokenStream2, Span)> = None;

    let read = app_keys(&input, |meta| {
        if meta.path.is_ident("reason") {
            if reason.is_some() {
                return Err(meta.error("`reason` is given twice"));
            }
            let ident: Ident = meta.value()?.parse()?;
            let span = ident.span();
            let parsed = parse_hold_reason(&ident)?;
            reason = Some((parsed, span));
            Ok(())
        } else {
            Err(meta.error("unknown `app` key: a hold takes `reason`"))
        }
    });
    if let Err(error) = read {
        return error.to_compile_error().into();
    }

    let ident = &input.ident;
    let span = reason.as_ref().map_or(ident.span(), |(_, span)| *span);
    let reason_tokens = some_or_none(reason.map(|(t, _)| t));

    let check = refusal_const(
        span,
        quote!(::pgorm_app::check::hold_reason(
            <#ident as ::pgorm_app::pgorm::personal::Hold>::NAME,
            &<#ident as ::pgorm_app::AppHold>::FACTS,
        )),
    );

    quote! {
        #[automatically_derived]
        impl ::pgorm_app::AppHold for #ident {
            const FACTS: ::pgorm_app::HoldFacts = ::pgorm_app::HoldFacts {
                reason: #reason_tokens,
            };
        }

        #[automatically_derived]
        impl ::pgorm_app::pgorm::personal::Under<::pgorm_app::Apps> for #ident {
            fn facts() -> ::std::string::String {
                ::pgorm_app::serde_json::to_string(
                    &<Self as ::pgorm_app::AppHold>::FACTS,
                )
                .unwrap_or_default()
            }
        }

        #check
    }
    .into()
}
