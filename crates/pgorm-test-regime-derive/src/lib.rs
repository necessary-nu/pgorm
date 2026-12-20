//! The ledger's derives: each reads `#[ledger(..)]` on a declaration the
//! core's derive declares, writes its facts as the ledger's typed constant
//! and as `Under<Ledger>`'s JSON, and refuses what they cannot mean in
//! constants over `pgorm_test_regime::check`, so the words are the
//! regime's, and the same at compile time and as an inventory is built. A
//! key no declaration of the kind takes is refused here, at the key.

use proc_macro::TokenStream;
use proc_macro2::{Span, TokenStream as TokenStream2};
use quote::{quote, quote_spanned};
use syn::meta::ParseNestedMeta;
use syn::spanned::Spanned;
use syn::{DeriveInput, Ident, LitBool, LitInt, parse_macro_input};

/// A `const` panicking with `refusal`'s message where it holds one, spanned
/// at `span`.
fn refusal_const(span: Span, refusal: TokenStream2) -> TokenStream2 {
    quote_spanned! {span=>
        const _: () = {
            const REFUSAL: ::pgorm_test_regime::pgorm::personal::check::Refusal<'static> = #refusal;
            const LEN: usize = REFUSAL.len();
            const BYTES: [u8; LEN] = REFUSAL.bytes::<LEN>();
            if REFUSAL.is_refused() {
                ::core::panic!("{}", ::pgorm_test_regime::pgorm::personal::check::text(&BYTES));
            }
        };
    }
}

fn keys(
    input: &DeriveInput,
    mut key: impl FnMut(&ParseNestedMeta) -> syn::Result<()>,
) -> syn::Result<()> {
    for attr in input.attrs.iter().filter(|a| a.path().is_ident("ledger")) {
        attr.parse_nested_meta(|meta| key(&meta))?;
    }
    Ok(())
}

fn facts_impls(
    ident: &Ident,
    ledger_trait: TokenStream2,
    facts_type: TokenStream2,
    facts: TokenStream2,
) -> TokenStream2 {
    quote! {
        #[automatically_derived]
        impl ::pgorm_test_regime::#ledger_trait for #ident {
            const FACTS: ::pgorm_test_regime::#facts_type = #facts;
        }

        #[automatically_derived]
        impl ::pgorm_test_regime::pgorm::personal::Under<::pgorm_test_regime::Ledger> for #ident {
            fn facts() -> ::std::string::String {
                ::pgorm_test_regime::serde_json::to_string(
                    &<Self as ::pgorm_test_regime::#ledger_trait>::FACTS,
                )
                .unwrap_or_default()
            }
        }
    }
}

fn some_or_none(value: Option<TokenStream2>) -> TokenStream2 {
    match value {
        Some(value) => quote!(::core::option::Option::Some(#value)),
        None => quote!(::core::option::Option::None),
    }
}

#[proc_macro_derive(Recipient, attributes(ledger))]
pub fn derive_recipient(input: TokenStream) -> TokenStream {
    let input = parse_macro_input!(input as DeriveInput);
    let mut vetted: Option<LitBool> = None;
    let read = keys(&input, |meta| {
        if meta.path.is_ident("vetted") {
            vetted = Some(meta.value()?.parse()?);
            Ok(())
        } else {
            Err(meta.error("unknown `ledger` key: a recipient takes `vetted`"))
        }
    });
    if let Err(error) = read {
        return error.to_compile_error().into();
    }
    let ident = &input.ident;
    let facts = facts_impls(ident, quote!(LedgerRecipient), quote!(RecipientFacts), {
        let vetted = some_or_none(vetted.map(|vetted| quote!(#vetted)));
        quote!(::pgorm_test_regime::RecipientFacts { vetted: #vetted })
    });
    let check = refusal_const(
        ident.span(),
        quote!(::pgorm_test_regime::check::vetted(
            <#ident as ::pgorm_test_regime::pgorm::personal::Recipient>::NAME,
            &<#ident as ::pgorm_test_regime::LedgerRecipient>::FACTS,
        )),
    );
    quote!(#facts #check).into()
}

/// `#[derive(ledger::Activity)]`: `#[ledger(basis = Consent, entry = 1,
/// reviewed)]`, its basis and entry required.
#[proc_macro_derive(Activity, attributes(ledger))]
pub fn derive_activity(input: TokenStream) -> TokenStream {
    let input = parse_macro_input!(input as DeriveInput);
    let mut basis: Option<Ident> = None;
    let mut entry: Option<LitInt> = None;
    let mut reviewed = false;
    let read = keys(&input, |meta| {
        if meta.path.is_ident("basis") {
            basis = Some(meta.value()?.parse()?);
            Ok(())
        } else if meta.path.is_ident("entry") {
            entry = Some(meta.value()?.parse()?);
            Ok(())
        } else if meta.path.is_ident("reviewed") {
            if !meta.input.is_empty() && !meta.input.peek(syn::Token![,]) {
                return Err(meta.error("`reviewed` is a flag: `#[ledger(reviewed)]`"));
            }
            reviewed = true;
            Ok(())
        } else {
            Err(meta
                .error("unknown `ledger` key: an activity takes `basis`, `entry` and `reviewed`"))
        }
    });
    if let Err(error) = read {
        return error.to_compile_error().into();
    }
    let ident = &input.ident;
    let span = basis.as_ref().map_or(ident.span(), Ident::span);
    let basis = some_or_none(basis.map(|basis| {
        let word = basis.to_string();
        quote!(#word)
    }));
    let entry = some_or_none(entry.map(|entry| quote!(#entry)));
    let facts = facts_impls(
        ident,
        quote!(LedgerActivity),
        quote!(ActivityFacts<'static>),
        quote!(::pgorm_test_regime::ActivityFacts {
            basis: #basis,
            entry: #entry,
            reviewed: #reviewed,
        }),
    );
    let name = quote!(<#ident as ::pgorm_test_regime::pgorm::personal::Activity>::NAME);
    let typed = quote!(&<#ident as ::pgorm_test_regime::LedgerActivity>::FACTS);
    let checks = [
        refusal_const(
            span,
            quote!(::pgorm_test_regime::check::basis(#name, #typed)),
        ),
        refusal_const(
            ident.span(),
            quote!(::pgorm_test_regime::check::entry(#name, #typed)),
        ),
        refusal_const(
            span,
            quote!(::pgorm_test_regime::check::consent_gate(
                #name,
                <#ident as ::pgorm_test_regime::pgorm::personal::Activity>::GATE,
                #typed,
            )),
        ),
        refusal_const(
            ident.span(),
            quote!(::pgorm_test_regime::check::reviewed(
                #name,
                <#ident as ::pgorm_test_regime::pgorm::personal::Activity>::AUTOMATED_DECISIONS
                    .len(),
                #typed,
            )),
        ),
    ];
    quote!(#facts #( #checks )*).into()
}

#[proc_macro_derive(Category, attributes(ledger))]
pub fn derive_category(input: TokenStream) -> TokenStream {
    let input = parse_macro_input!(input as DeriveInput);
    let mut sensitive = None;
    let read = keys(&input, |meta| {
        if meta.path.is_ident("sensitive") {
            if !meta.input.is_empty() && !meta.input.peek(syn::Token![,]) {
                return Err(meta.error("`sensitive` is a flag: `#[ledger(sensitive)]`"));
            }
            sensitive = Some(meta.path.span());
            Ok(())
        } else {
            Err(meta.error("unknown `ledger` key: a category takes `sensitive`"))
        }
    });
    if let Err(error) = read {
        return error.to_compile_error().into();
    }
    let ident = &input.ident;
    let is_sensitive = sensitive.is_some();
    let facts = facts_impls(
        ident,
        quote!(LedgerCategory),
        quote!(CategoryFacts),
        quote!(::pgorm_test_regime::CategoryFacts { sensitive: #is_sensitive }),
    );
    let check = refusal_const(
        sensitive.unwrap_or_else(|| ident.span()),
        quote!(::pgorm_test_regime::check::sensitive(
            <#ident as ::pgorm_test_regime::pgorm::personal::DataCategory>::NAME,
            &<#ident as ::pgorm_test_regime::LedgerCategory>::FACTS,
            <<#ident as ::pgorm_test_regime::pgorm::personal::PersonalData>::Activities
                as ::pgorm_test_regime::LedgerActivities>::UNCONSENTED,
        )),
    );
    quote!(#facts #check).into()
}

/// `#[derive(ledger::Hold)]`: `#[ledger(ground = Law)]` or `Claims`,
/// required.
#[proc_macro_derive(Hold, attributes(ledger))]
pub fn derive_hold(input: TokenStream) -> TokenStream {
    let input = parse_macro_input!(input as DeriveInput);
    let mut ground: Option<Ident> = None;
    let read = keys(&input, |meta| {
        if meta.path.is_ident("ground") {
            ground = Some(meta.value()?.parse()?);
            Ok(())
        } else {
            Err(meta.error("unknown `ledger` key: a hold takes `ground`"))
        }
    });
    if let Err(error) = read {
        return error.to_compile_error().into();
    }
    let ident = &input.ident;
    let span = ground.as_ref().map_or(ident.span(), Ident::span);
    let ground = some_or_none(ground.map(|ground| {
        let word = ground.to_string();
        quote!(#word)
    }));
    let facts = facts_impls(
        ident,
        quote!(LedgerHold),
        quote!(HoldFacts<'static>),
        quote!(::pgorm_test_regime::HoldFacts { ground: #ground }),
    );
    let check = refusal_const(
        span,
        quote!(::pgorm_test_regime::check::ground(
            <#ident as ::pgorm_test_regime::pgorm::personal::Hold>::NAME,
            &<#ident as ::pgorm_test_regime::LedgerHold>::FACTS,
        )),
    );
    quote!(#facts #check).into()
}
