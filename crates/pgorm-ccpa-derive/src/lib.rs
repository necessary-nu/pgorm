//! Proc-macro derives for `pgorm-ccpa`'s CCPA/CPRA personal-data regime.
//!
//! Each derive reads `#[ccpa(..)]` on a declaration that already derives the
//! corresponding `pgorm::personal` trait, emits its typed CCPA facts and its
//! `Under<Ccpa>` implementation, and evaluates CCPA's consistency checks as
//! compile-time constants through `pgorm_ccpa::check`.

#![warn(missing_docs)]
#![deny(
    missing_debug_implementations,
    clippy::missing_panics_doc,
    clippy::unwrap_used,
    clippy::print_stderr,
    clippy::print_stdout
)]

mod parse;

use proc_macro::TokenStream;
use quote::quote;
use syn::{DeriveInput, Ident, LitBool, LitStr, parse_macro_input};

use parse::{
    facts_impls, keys, parse_flag_or_bool_once, parse_ident_list, parse_once,
    parse_significant_decisions, parse_string_list, refusal_const, some_or_none,
};

/// Derive CCPA recipient facts from `#[ccpa(kind = ServiceProvider | Contractor | ThirdParty)]`.
///
/// Implements `pgorm_ccpa::CcpaRecipient` and `pgorm::personal::Under<pgorm_ccpa::Ccpa>`,
/// and refuses a missing or unknown `kind` at compile time.
// [spec:pgorm:def:ccpa.regime]
// [spec:pgorm:def:ccpa.recipient]
// [spec:pgorm:req:ccpa.checks]
#[proc_macro_derive(Recipient, attributes(ccpa))]
pub fn derive_recipient(input: TokenStream) -> TokenStream {
    let input = parse_macro_input!(input as DeriveInput);
    let mut kind: Option<Ident> = None;
    let read = keys(&input, |meta| {
        if meta.path.is_ident("kind") {
            parse_once(meta, &mut kind, "kind")
        } else {
            Err(meta.error("unknown `ccpa` key: a recipient takes `kind`"))
        }
    });
    if let Err(error) = read {
        return error.to_compile_error().into();
    }
    let ident = &input.ident;
    let span = kind.as_ref().map_or(ident.span(), Ident::span);
    let kind_tokens = some_or_none(kind.map(|word| {
        let text = word.to_string();
        quote!(#text)
    }));
    let facts = facts_impls(
        ident,
        quote!(CcpaRecipient),
        quote!(RecipientFacts<'static>),
        quote!(::pgorm_ccpa::RecipientFacts { kind: #kind_tokens }),
    );
    let check = refusal_const(
        span,
        quote!(::pgorm_ccpa::check::recipient_kind(
            <#ident as ::pgorm_ccpa::pgorm::personal::Recipient>::NAME,
            &<#ident as ::pgorm_ccpa::CcpaRecipient>::FACTS,
        )),
    );
    quote!(#facts #check).into()
}

/// Derive CCPA activity facts from `#[ccpa(..)]`.
///
/// Recognised keys:
/// - `business_purposes = [PerformingServices, Security, ..]`
/// - `commercial_purposes = ["..", ..]`
/// - `sold = true | false` (required)
/// - `shared = true | false` (required)
/// - `sensitive_use = Permitted | NotInferring | Beyond`
/// - `significant_decisions = [("..", Employment), ..]`
/// - `appeal` (flag, or `appeal = true | false`)
///
/// Implements `pgorm_ccpa::CcpaActivity` and `pgorm::personal::Under<pgorm_ccpa::Ccpa>`,
/// and evaluates CCPA's activity checks at compile time against the declaration's
/// `#[pgorm(..)]` gate and automated decisions.
// [spec:pgorm:def:ccpa.regime]
// [spec:pgorm:def:ccpa.activity]
// [spec:pgorm:req:ccpa.checks]
#[proc_macro_derive(Activity, attributes(ccpa))]
pub fn derive_activity(input: TokenStream) -> TokenStream {
    let input = parse_macro_input!(input as DeriveInput);
    let mut business_purposes: Option<Vec<Ident>> = None;
    let mut commercial_purposes: Option<Vec<LitStr>> = None;
    let mut sold: Option<LitBool> = None;
    let mut shared: Option<LitBool> = None;
    let mut sensitive_use: Option<Ident> = None;
    let mut significant_decisions: Option<Vec<(LitStr, Ident)>> = None;
    let mut appeal: Option<bool> = None;

    let read = keys(&input, |meta| {
        if meta.path.is_ident("business_purposes") {
            if business_purposes.is_some() {
                return Err(meta.error("`business_purposes` is given twice"));
            }
            business_purposes = Some(parse_ident_list(meta.value()?, "business_purposes")?);
            Ok(())
        } else if meta.path.is_ident("commercial_purposes") {
            if commercial_purposes.is_some() {
                return Err(meta.error("`commercial_purposes` is given twice"));
            }
            commercial_purposes = Some(parse_string_list(meta.value()?, "commercial_purposes")?);
            Ok(())
        } else if meta.path.is_ident("sold") {
            parse_once(meta, &mut sold, "sold")
        } else if meta.path.is_ident("shared") {
            parse_once(meta, &mut shared, "shared")
        } else if meta.path.is_ident("sensitive_use") {
            parse_once(meta, &mut sensitive_use, "sensitive_use")
        } else if meta.path.is_ident("significant_decisions") {
            if significant_decisions.is_some() {
                return Err(meta.error("`significant_decisions` is given twice"));
            }
            significant_decisions = Some(parse_significant_decisions(meta.value()?)?);
            Ok(())
        } else if meta.path.is_ident("appeal") {
            parse_flag_or_bool_once(meta, &mut appeal, "appeal")
        } else {
            Err(meta.error(
                "unknown `ccpa` key: an activity takes `business_purposes`, \
                 `commercial_purposes`, `sold`, `shared`, `sensitive_use`, \
                 `significant_decisions` and `appeal`",
            ))
        }
    });
    if let Err(error) = read {
        return error.to_compile_error().into();
    }

    let ident = &input.ident;
    let business_list = business_purposes.unwrap_or_default();
    let business_span = business_list.first().map_or(ident.span(), Ident::span);
    let business_strs: Vec<String> = business_list.iter().map(ToString::to_string).collect();
    let commercial_list = commercial_purposes.unwrap_or_default();
    let sold_span = sold.as_ref().map_or(ident.span(), LitBool::span);
    let shared_span = shared.as_ref().map_or(ident.span(), LitBool::span);
    let gate_span = match (&sold, &shared) {
        (Some(s), _) if s.value => s.span(),
        (_, Some(s)) if s.value => s.span(),
        _ => ident.span(),
    };
    let sold_tokens = some_or_none(sold.map(|lit| quote!(#lit)));
    let shared_tokens = some_or_none(shared.map(|lit| quote!(#lit)));
    let sensitive_span = sensitive_use.as_ref().map_or(ident.span(), Ident::span);
    let sensitive_tokens = some_or_none(sensitive_use.map(|word| {
        let text = word.to_string();
        quote!(#text)
    }));
    let decision_pairs = significant_decisions.unwrap_or_default();
    let decision_span = decision_pairs
        .first()
        .map_or(ident.span(), |(_, kind)| kind.span());
    let decision_entries = decision_pairs.iter().map(|(decision, kind)| {
        let kind_str = kind.to_string();
        quote!((#decision, #kind_str))
    });
    let appeal_value = appeal.unwrap_or(false);

    let facts = facts_impls(
        ident,
        quote!(CcpaActivity),
        quote!(ActivityFacts<'static>),
        quote!(::pgorm_ccpa::ActivityFacts {
            business_purposes: &[#( #business_strs ),*],
            commercial_purposes: &[#( #commercial_list ),*],
            sold: #sold_tokens,
            shared: #shared_tokens,
            sensitive_use: #sensitive_tokens,
            significant_decisions: &[#( #decision_entries ),*],
            appeal: #appeal_value,
        }),
    );

    let name = quote!(<#ident as ::pgorm_ccpa::pgorm::personal::Activity>::NAME);
    let gate = quote!(<#ident as ::pgorm_ccpa::pgorm::personal::Activity>::GATE);
    let automated =
        quote!(<#ident as ::pgorm_ccpa::pgorm::personal::Activity>::AUTOMATED_DECISIONS);
    let typed = quote!(&<#ident as ::pgorm_ccpa::CcpaActivity>::FACTS);

    let checks = [
        refusal_const(
            business_span,
            quote!(::pgorm_ccpa::check::purposes(#name, #typed)),
        ),
        refusal_const(sold_span, quote!(::pgorm_ccpa::check::sold(#name, #typed))),
        refusal_const(
            shared_span,
            quote!(::pgorm_ccpa::check::shared(#name, #typed)),
        ),
        refusal_const(
            gate_span,
            quote!(::pgorm_ccpa::check::sale_or_sharing_gate(#name, #gate, #typed)),
        ),
        refusal_const(
            sensitive_span,
            quote!(::pgorm_ccpa::check::sensitive_use_kind(#name, #typed)),
        ),
        refusal_const(
            decision_span,
            quote!(::pgorm_ccpa::check::significant_decisions(#name, #automated, #typed)),
        ),
        refusal_const(
            decision_span,
            quote!(::pgorm_ccpa::check::significant_decision_gate(#name, #gate, #typed)),
        ),
    ];

    quote!(#facts #( #checks )*).into()
}

/// Derive CCPA personal-category facts from `#[ccpa(..)]`.
///
/// Recognised keys:
/// - `category = Identifiers | CustomerRecords | ..` (required, §1798.140(v)(1)(A)-(K))
/// - `sensitive = GovernmentIdentifier | Health | ..` (§1798.140(ae))
/// - `retention_criteria = ".."` (required for categories retained `until_erasure`)
///
/// Implements `pgorm_ccpa::CcpaCategory` and `pgorm::personal::Under<pgorm_ccpa::Ccpa>`,
/// and evaluates CCPA's category and cross-declaration checks as compile-time constants.
// [spec:pgorm:def:ccpa.regime]
// [spec:pgorm:def:ccpa.category]
// [spec:pgorm:req:ccpa.checks]
#[proc_macro_derive(Category, attributes(ccpa))]
pub fn derive_category(input: TokenStream) -> TokenStream {
    let input = parse_macro_input!(input as DeriveInput);
    let mut category: Option<Ident> = None;
    let mut sensitive: Option<Ident> = None;
    let mut retention_criteria: Option<LitStr> = None;

    let read = keys(&input, |meta| {
        if meta.path.is_ident("category") {
            parse_once(meta, &mut category, "category")
        } else if meta.path.is_ident("sensitive") {
            parse_once(meta, &mut sensitive, "sensitive")
        } else if meta.path.is_ident("retention_criteria") {
            parse_once(meta, &mut retention_criteria, "retention_criteria")
        } else {
            Err(meta.error(
                "unknown `ccpa` key: a category takes `category`, `sensitive` and \
                 `retention_criteria`",
            ))
        }
    });
    if let Err(error) = read {
        return error.to_compile_error().into();
    }

    let ident = &input.ident;
    let category_span = category.as_ref().map_or(ident.span(), Ident::span);
    let sensitive_span = sensitive.as_ref().map_or(ident.span(), Ident::span);
    let criteria_span = retention_criteria
        .as_ref()
        .map_or(ident.span(), LitStr::span);

    let category_tokens = some_or_none(category.map(|word| {
        let text = word.to_string();
        quote!(#text)
    }));
    let sensitive_tokens = some_or_none(sensitive.map(|word| {
        let text = word.to_string();
        quote!(#text)
    }));
    let criteria_tokens = some_or_none(retention_criteria.map(|lit| quote!(#lit)));

    let facts = facts_impls(
        ident,
        quote!(CcpaCategory),
        quote!(CategoryFacts<'static>),
        quote!(::pgorm_ccpa::CategoryFacts {
            category: #category_tokens,
            sensitive: #sensitive_tokens,
            retention_criteria: #criteria_tokens,
        }),
    );

    let name = quote!(<#ident as ::pgorm_ccpa::pgorm::personal::DataCategory>::NAME);
    let timed = quote!(<#ident as ::pgorm_ccpa::pgorm::personal::DataCategory>::FACTS.timed);
    let typed = quote!(&<#ident as ::pgorm_ccpa::CcpaCategory>::FACTS);
    let activities = quote!(<#ident as ::pgorm_ccpa::pgorm::personal::PersonalData>::Activities);

    let checks = [
        refusal_const(
            category_span,
            quote!(::pgorm_ccpa::check::personal_category(#name, #typed)),
        ),
        refusal_const(
            sensitive_span,
            quote!(::pgorm_ccpa::check::sensitive_kind(#name, #typed)),
        ),
        refusal_const(
            sensitive_span,
            quote!(::pgorm_ccpa::check::sensitive_activity_missing_use(
                #name,
                #typed,
                <#activities as ::pgorm_ccpa::CcpaActivities>::MISSING_SENSITIVE_USE,
            )),
        ),
        refusal_const(
            sensitive_span,
            quote!(::pgorm_ccpa::check::sensitive_activity_beyond_ungated(
                #name,
                #typed,
                <#activities as ::pgorm_ccpa::CcpaActivities>::UNGATED_BEYOND_SENSITIVE_USE,
            )),
        ),
        refusal_const(
            criteria_span,
            quote!(::pgorm_ccpa::check::retention_criteria(#name, #timed, #typed)),
        ),
    ];

    quote!(#facts #( #checks )*).into()
}

/// Derive CCPA hold facts from `#[ccpa(exception = Transaction | Security | ..)]`.
///
/// Implements `pgorm_ccpa::CcpaHold` and `pgorm::personal::Under<pgorm_ccpa::Ccpa>`,
/// and refuses a missing or unknown §1798.105(d) deletion exception at compile time.
// [spec:pgorm:def:ccpa.regime]
// [spec:pgorm:def:ccpa.hold]
// [spec:pgorm:req:ccpa.checks]
#[proc_macro_derive(Hold, attributes(ccpa))]
pub fn derive_hold(input: TokenStream) -> TokenStream {
    let input = parse_macro_input!(input as DeriveInput);
    let mut exception: Option<Ident> = None;
    let read = keys(&input, |meta| {
        if meta.path.is_ident("exception") {
            parse_once(meta, &mut exception, "exception")
        } else {
            Err(meta.error("unknown `ccpa` key: a hold takes `exception`"))
        }
    });
    if let Err(error) = read {
        return error.to_compile_error().into();
    }
    let ident = &input.ident;
    let span = exception.as_ref().map_or(ident.span(), Ident::span);
    let exception_tokens = some_or_none(exception.map(|word| {
        let text = word.to_string();
        quote!(#text)
    }));
    let facts = facts_impls(
        ident,
        quote!(CcpaHold),
        quote!(HoldFacts<'static>),
        quote!(::pgorm_ccpa::HoldFacts {
            exception: #exception_tokens,
        }),
    );
    let check = refusal_const(
        span,
        quote!(::pgorm_ccpa::check::deletion_exception(
            <#ident as ::pgorm_ccpa::pgorm::personal::Hold>::NAME,
            &<#ident as ::pgorm_ccpa::CcpaHold>::FACTS,
        )),
    );
    quote!(#facts #check).into()
}
