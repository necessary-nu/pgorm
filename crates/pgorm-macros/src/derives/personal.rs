//! The personal-data derives, `Subject`, `Recipient`, `Activity`, `Hold`,
//! `Classification`, `PersonalData` and `ClassifiedData`, and what the
//! composite `Entity` derive writes for a model's personal and classified
//! fields, its subject columns and its clock.
//!
//! A derive sees one declaration, so every refusal reading another, a
//! field's category or a category's scheme, is a `const` the compiler
//! evaluates as the crate compiles: it asks `pgorm::personal::Probe` what a
//! type is, and `pgorm::personal::check` what the facts cannot mean, and
//! panics with the message the check's parts join into. The checks are
//! pgorm's, which refuses a table built as the program runs in the same
//! words. What one derive can see alone, a key missing or written in a form
//! no declaration takes, is refused here at the key.

use heck::{ToSnakeCase, ToUpperCamelCase};
use proc_macro2::{Span, TokenStream};
use quote::{format_ident, quote, quote_spanned};
use syn::{
    Data, DeriveInput, Expr, ExprLit, Fields, Ident, Lit, LitStr, Path, Token, Type, UnOp,
    ext::IdentExt, meta::ParseNestedMeta, parse::ParseStream, punctuated::Punctuated,
    spanned::Spanned, token::Paren,
};

use super::scope::EntityGating;
use super::util::{spell_type, unknown_pgorm_key};

/// A `const` that refuses, with its message, when `refusal`, an expression
/// of `pgorm::personal::check::Refusal`, holds one: spanned at `span`, so the
/// compiler reports it at the declaration it reads.
fn refusal_const(span: Span, refusal: TokenStream) -> TokenStream {
    quote_spanned! {span=>
        const _: () = {
            const REFUSAL: pgorm::personal::check::Refusal<'static> = #refusal;
            const LEN: usize = REFUSAL.len();
            const BYTES: [u8; LEN] = REFUSAL.bytes::<LEN>();
            if REFUSAL.is_refused() {
                ::core::panic!("{}", pgorm::personal::check::text(&BYTES));
            }
        };
    }
}

/// `path` as written, without the spaces tokenising leaves.
fn spell_path(path: &Path) -> String {
    spell_type(&syn::parse_quote!(#path))
}

/// Refuse generic parameters on a declaration, which names its type.
fn no_generics(input: &DeriveInput, what: &str) -> syn::Result<()> {
    match input.generics.params.first() {
        Some(param) => Err(syn::Error::new(
            param.span(),
            format!("{what} is a type of its own; it has no generic parameters"),
        )),
        None => Ok(()),
    }
}

fn unit_struct(input: &DeriveInput, what: &str) -> syn::Result<()> {
    match &input.data {
        Data::Struct(data) if matches!(data.fields, Fields::Unit) => Ok(()),
        _ => Err(syn::Error::new(
            input.ident.span(),
            format!("{what} is a unit struct, `pub struct {};`", input.ident),
        )),
    }
}

fn string(meta: &ParseNestedMeta, slot: &mut Option<LitStr>, key: &str) -> syn::Result<()> {
    if slot.is_some() {
        return Err(meta.error(format!("`{key}` is given twice")));
    }
    *slot = Some(meta.value()?.parse()?);
    Ok(())
}

fn strings(value: ParseStream, key: &str) -> syn::Result<Vec<LitStr>> {
    let array: syn::ExprArray = value.parse()?;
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

fn paths(value: ParseStream) -> syn::Result<Vec<Path>> {
    if value.peek(LitStr) {
        let lit: LitStr = value.parse()?;
        return Err(syn::Error::new(
            lit.span(),
            "this key names types, which are Rust code written bare: remove the quotes",
        ));
    }
    if !value.peek(Paren) {
        return Ok(vec![value.call(Path::parse_mod_style)?]);
    }
    let content;
    syn::parenthesized!(content in value);
    let list =
        Punctuated::<Path, Token![,]>::parse_terminated_with(&content, Path::parse_mod_style)?;
    Ok(list.into_iter().collect())
}

/// A key's bare identifier value: `gate = opt_in`, `when_restricted =
/// continue`, keywords included.
fn word(meta: &ParseNestedMeta) -> syn::Result<Ident> {
    meta.value()?.call(Ident::parse_any)
}

/// A declaration's name: the one written, or the type's in snake_case, and
/// where a refusal of it is reported.
fn declared_name(written: &Option<LitStr>, ident: &Ident) -> (String, Span) {
    match written {
        Some(name) => (name.value(), name.span()),
        None => (ident.to_string().to_snake_case(), ident.span()),
    }
}

/// The types `paths` name as a list, `(First, (Second, ()))`, which the
/// bounds of an inventory's regimes walk however long it is.
fn type_list<'a>(paths: impl DoubleEndedIterator<Item = &'a Path>) -> TokenStream {
    paths
        .rev()
        .fold(quote!(()), |rest, path| quote!((#path, #rest)))
}

fn shared(ident: &Ident, trait_path: TokenStream, def: TokenStream) -> TokenStream {
    quote! {
        fn shared() -> ::std::sync::Arc<#def> {
            static SHARED: ::std::sync::LazyLock<::std::sync::Arc<#def>> =
                ::std::sync::LazyLock::new(|| {
                    ::std::sync::Arc::new(<#ident as #trait_path>::def())
                });
            ::std::sync::Arc::clone(&SHARED)
        }
    }
}

/// `#[derive(Subject)]` on a `ValueType` newtype: the type identifies a kind
/// of data subject, named, labelled and given a layer by
/// `#[pgorm(subject(name = "..", label = "..", layer = ".."))]`.
/// `ValueType`'s own keys are passed over.
// [spec:pgorm:def:personal.subject]
// [spec:pgorm:req:personal.checks]
pub fn expand_derive_subject(input: DeriveInput) -> syn::Result<TokenStream> {
    no_generics(&input, "a subject")?;
    let ident = &input.ident;
    let (mut name, mut label, mut layer) = (None, None, None);
    for attr in input.attrs.iter().filter(|a| a.path().is_ident("pgorm")) {
        attr.parse_nested_meta(|meta| {
            if meta.path.is_ident("subject") {
                meta.parse_nested_meta(|item| {
                    if item.path.is_ident("name") {
                        string(&item, &mut name, "name")
                    } else if item.path.is_ident("label") {
                        string(&item, &mut label, "label")
                    } else if item.path.is_ident("layer") {
                        string(&item, &mut layer, "layer")
                    } else {
                        Err(item.error(
                            "unknown `subject` key: a subject takes `name`, `label` and `layer`",
                        ))
                    }
                })
            } else if meta.path.is_ident("column_type") || meta.path.is_ident("array_type") {
                let _: Expr = meta.value()?.parse()?;
                Ok(())
            } else {
                Err(unknown_pgorm_key(&meta))
            }
        })?;
    }
    let (name, name_span) = declared_name(&name, ident);
    let label = label.map(|l| l.value()).unwrap_or_else(|| name.clone());
    let (layer, layer_span) = match layer {
        Some(layer) => (layer.value(), layer.span()),
        None => ("pgorm_personal".to_owned(), ident.span()),
    };
    let name_check = refusal_const(
        name_span,
        quote!(pgorm::personal::check::name(pgorm::personal::check::NameOf::Subject, #name)),
    );
    let layer_check = refusal_const(
        layer_span,
        quote!(pgorm::personal::check::layer(#name, #layer)),
    );
    let shared = shared(
        ident,
        quote!(pgorm::personal::Subject),
        quote!(pgorm::personal::SubjectDef),
    );
    Ok(quote! {
        #[automatically_derived]
        impl pgorm::personal::Subject for #ident {
            const NAME: &'static str = #name;

            fn def() -> pgorm::personal::SubjectDef {
                pgorm::personal::SubjectDef::new(
                    #name,
                    <Self as pgorm::pgorm_query::ValueType>::column_type(),
                )
                .with_label(#label)
                .with_layer(#layer)
            }

            #shared
        }

        #name_check
        #layer_check
    })
}

/// `#[derive(Recipient)]` on a unit struct: a recipient of the data, its
/// `kind` and `countries` required.
// [spec:pgorm:def:personal.recipient]
// [spec:pgorm:req:personal.checks]
// [spec:pgorm:req:personal.regime-checks]
pub fn expand_derive_recipient(input: DeriveInput) -> syn::Result<TokenStream> {
    no_generics(&input, "a recipient")?;
    unit_struct(&input, "a recipient")?;
    let ident = &input.ident;
    let (mut name, mut label) = (None, None);
    let mut kind: Option<Ident> = None;
    let mut countries: Option<Vec<LitStr>> = None;
    for attr in input.attrs.iter().filter(|a| a.path().is_ident("pgorm")) {
        attr.parse_nested_meta(|meta| {
            if meta.path.is_ident("name") {
                string(&meta, &mut name, "name")
            } else if meta.path.is_ident("label") {
                string(&meta, &mut label, "label")
            } else if meta.path.is_ident("kind") {
                if kind.is_some() {
                    return Err(meta.error("`kind` is given twice"));
                }
                let word = word(&meta)?;
                if !["Processor", "Controller", "ThirdParty"].contains(&word.to_string().as_str()) {
                    return Err(syn::Error::new(
                        word.span(),
                        "a recipient's `kind` is `Processor`, `Controller` or `ThirdParty`",
                    ));
                }
                kind = Some(word);
                Ok(())
            } else if meta.path.is_ident("countries") {
                if countries.is_some() {
                    return Err(meta.error("`countries` is given twice"));
                }
                countries = Some(strings(meta.value()?, "countries")?);
                Ok(())
            } else {
                Err(meta.error(
                    "unknown `Recipient` key: a recipient takes `name`, `label`, `kind` and \
                     `countries`",
                ))
            }
        })?;
    }
    let Some(kind) = kind else {
        return Err(syn::Error::new(
            ident.span(),
            "a recipient names its `kind`: `Processor`, `Controller` or `ThirdParty`",
        ));
    };
    let Some(countries) = countries else {
        return Err(syn::Error::new(
            ident.span(),
            "a recipient names its `countries`, each the ISO 3166-1 alpha-2 code of a country \
             it receives or holds the data in: `countries = [\"AU\"]`",
        ));
    };
    let (name, name_span) = declared_name(&name, ident);
    let label = label.map(|l| l.value()).unwrap_or_else(|| name.clone());
    let mut checks = vec![
        refusal_const(
            name_span,
            quote!(pgorm::personal::check::name(pgorm::personal::check::NameOf::Recipient, #name)),
        ),
        refusal_const(ident.span(), {
            let count = countries.len();
            quote!(pgorm::personal::check::countries(#name, #count))
        }),
    ];
    for code in &countries {
        checks.push(refusal_const(
            code.span(),
            quote!(pgorm::personal::check::country(#name, #code)),
        ));
    }
    Ok(quote! {
        #[automatically_derived]
        impl pgorm::personal::Recipient for #ident {
            const NAME: &'static str = #name;
            const COUNTRIES: &'static [&'static str] = &[#( #countries ),*];

            fn def() -> pgorm::personal::RecipientDef {
                pgorm::personal::RecipientDef::new(
                    #name,
                    pgorm::personal::RecipientKind::#kind,
                    ::std::vec::Vec::<&'static str>::from([#( #countries ),*]),
                )
                .with_label(#label)
            }
        }

        #( #checks )*
    })
}

/// `#[derive(Activity)]` on a unit struct: a processing activity, its
/// `purposes`, `gate` and `automated_decisions` required, and a context
/// holding itself and no scope.
// [spec:pgorm:def:personal.activity]
// [spec:pgorm:def:personal.gate]
// [spec:pgorm:req:personal.checks]
// [spec:pgorm:req:personal.regime-checks]
pub fn expand_derive_activity(input: DeriveInput) -> syn::Result<TokenStream> {
    no_generics(&input, "an activity")?;
    unit_struct(&input, "an activity")?;
    let ident = &input.ident;
    let (mut name, mut label) = (None, None);
    let mut purposes: Option<Vec<LitStr>> = None;
    let mut recipients: Option<Vec<Path>> = None;
    let mut gate: Option<Ident> = None;
    let mut automated: Option<Vec<LitStr>> = None;
    let mut when_restricted: Option<Ident> = None;
    let mut processor = false;
    for attr in input.attrs.iter().filter(|a| a.path().is_ident("pgorm")) {
        attr.parse_nested_meta(|meta| {
            let twice = |key: &str| meta.error(format!("`{key}` is given twice"));
            if meta.path.is_ident("name") {
                string(&meta, &mut name, "name")
            } else if meta.path.is_ident("label") {
                string(&meta, &mut label, "label")
            } else if meta.path.is_ident("purposes") {
                if purposes.is_some() {
                    return Err(twice("purposes"));
                }
                purposes = Some(strings(meta.value()?, "purposes")?);
                Ok(())
            } else if meta.path.is_ident("recipients") {
                if recipients.is_some() {
                    return Err(twice("recipients"));
                }
                recipients = Some(paths(meta.value()?)?);
                Ok(())
            } else if meta.path.is_ident("gate") {
                if gate.is_some() {
                    return Err(twice("gate"));
                }
                let word = word(&meta)?;
                let variant = match word.to_string().as_str() {
                    "opt_out" => "OptOut",
                    "opt_in" => "OptIn",
                    "none" => "None",
                    _ => {
                        return Err(syn::Error::new(
                            word.span(),
                            "an activity's `gate` is `opt_out`, `opt_in` or `none`",
                        ));
                    }
                };
                gate = Some(Ident::new(variant, word.span()));
                Ok(())
            } else if meta.path.is_ident("automated_decisions") {
                if automated.is_some() {
                    return Err(twice("automated_decisions"));
                }
                automated = Some(strings(meta.value()?, "automated_decisions")?);
                Ok(())
            } else if meta.path.is_ident("when_restricted") {
                if when_restricted.is_some() {
                    return Err(twice("when_restricted"));
                }
                let word = word(&meta)?;
                let variant = match word.to_string().as_str() {
                    "continue" => "Continue",
                    "stop" => "Stop",
                    _ => {
                        return Err(syn::Error::new(
                            word.span(),
                            "`when_restricted` is `continue`, or `stop`, the default",
                        ));
                    }
                };
                when_restricted = Some(Ident::new(variant, word.span()));
                Ok(())
            } else if meta.path.is_ident("processor") {
                if processor {
                    return Err(twice("processor"));
                }
                processor = true;
                Ok(())
            } else {
                Err(meta.error(
                    "unknown `Activity` key: an activity takes `name`, `label`, `purposes`, \
                     `recipients`, `gate`, `automated_decisions`, `when_restricted` and \
                     `processor`",
                ))
            }
        })?;
    }
    let required = |what: &str| {
        syn::Error::new(
            ident.span(),
            format!(
                "an activity names its {what}: each is a choice about the data, and a default \
                 would be a choice the program did not make"
            ),
        )
    };
    let Some(purposes) = purposes else {
        return Err(required("`purposes`, at least one"));
    };
    let Some(gate) = gate else {
        return Err(required("`gate`, `opt_out`, `opt_in` or `none`"));
    };
    let Some(automated) = automated else {
        return Err(required(
            "`automated_decisions`, the kinds of decision it makes or substantially informs \
             that could significantly affect a person, `[]` for none",
        ));
    };
    let recipients = recipients.unwrap_or_default();
    let (name, name_span) = declared_name(&name, ident);
    let label = label.map(|l| l.value()).unwrap_or_else(|| name.clone());
    let when_restricted = when_restricted.unwrap_or_else(|| Ident::new("Stop", ident.span()));
    let processor = processor.then(|| quote!(.as_processor()));
    let recipient_list = type_list(recipients.iter());
    let count = purposes.len();
    let checks = [
        refusal_const(
            name_span,
            quote!(pgorm::personal::check::name(pgorm::personal::check::NameOf::Activity, #name)),
        ),
        refusal_const(
            ident.span(),
            quote!(pgorm::personal::check::purposes(#name, #count)),
        ),
    ];
    let gate_type = match gate.to_string().as_str() {
        "OptOut" => quote!(pgorm::personal::GateOptOut),
        "OptIn" => quote!(pgorm::personal::GateOptIn),
        _ => quote!(pgorm::personal::GateNone),
    };
    Ok(quote! {
        #[automatically_derived]
        impl pgorm::personal::Activity for #ident {
            const NAME: &'static str = #name;
            const GATE: pgorm::personal::Gate = pgorm::personal::Gate::#gate;
            const AUTOMATED_DECISIONS: &'static [&'static str] = &[#( #automated ),*];
            const WHEN_RESTRICTED: pgorm::personal::WhenRestricted =
                pgorm::personal::WhenRestricted::#when_restricted;
            type GateType = #gate_type;
            type Recipients = #recipient_list;

            fn def() -> pgorm::personal::ActivityDef {
                pgorm::personal::ActivityDef::new(
                    #name,
                    ::std::vec::Vec::<&'static str>::from([#( #purposes ),*]),
                    pgorm::personal::Gate::#gate,
                    ::std::vec::Vec::<&'static str>::from([#( #automated ),*]),
                )
                .with_label(#label)
                .with_when_restricted(pgorm::personal::WhenRestricted::#when_restricted)
                #processor
                #( .with_recipient(<#recipients as pgorm::personal::Recipient>::def()) )*
            }
        }

        #[automatically_derived]
        impl pgorm::ScopeContext for #ident {
            type Activity = Self;

            fn held(
                &self,
                _scope: ::std::any::TypeId,
            ) -> ::std::option::Option<pgorm::Held<'_, dyn ::std::any::Any>> {
                ::std::option::Option::None
            }

            fn activity(&self) -> ::std::option::Option<pgorm::personal::ActivityDef> {
                ::std::option::Option::Some(<Self as pgorm::personal::Activity>::def())
            }
        }

        #( #checks )*
    })
}

/// `#[derive(Hold)]` on a unit struct: a reason a category's fields are
/// kept past a subject's erasure.
// [spec:pgorm:def:personal.hold]
// [spec:pgorm:req:personal.checks]
pub fn expand_derive_hold(input: DeriveInput) -> syn::Result<TokenStream> {
    no_generics(&input, "a hold")?;
    unit_struct(&input, "a hold")?;
    let ident = &input.ident;
    let (mut name, mut label) = (None, None);
    for attr in input.attrs.iter().filter(|a| a.path().is_ident("pgorm")) {
        attr.parse_nested_meta(|meta| {
            if meta.path.is_ident("name") {
                string(&meta, &mut name, "name")
            } else if meta.path.is_ident("label") {
                string(&meta, &mut label, "label")
            } else {
                Err(meta.error("unknown `Hold` key: a hold takes `name` and `label`"))
            }
        })?;
    }
    let (name, name_span) = declared_name(&name, ident);
    let label = label.map(|l| l.value()).unwrap_or_else(|| name.clone());
    let check = refusal_const(
        name_span,
        quote!(pgorm::personal::check::name(pgorm::personal::check::NameOf::Hold, #name)),
    );
    Ok(quote! {
        #[automatically_derived]
        impl pgorm::personal::Hold for #ident {
            const NAME: &'static str = #name;

            fn def() -> pgorm::personal::HoldDef {
                pgorm::personal::HoldDef::new(#name).with_label(#label)
            }
        }

        #check
    })
}

/// `#[derive(Classification)]` on a fieldless enum: the program's
/// classification scheme, each variant a level, lowest first.
// [spec:pgorm:def:personal.classification]
// [spec:pgorm:req:personal.checks]
pub fn expand_derive_classification(input: DeriveInput) -> syn::Result<TokenStream> {
    no_generics(&input, "a classification scheme")?;
    let ident = &input.ident;
    let Data::Enum(data) = &input.data else {
        return Err(syn::Error::new(
            ident.span(),
            "a classification scheme is a fieldless enum, each variant one of its levels",
        ));
    };
    if data.variants.is_empty() {
        return Err(syn::Error::new(
            ident.span(),
            "a classification scheme has a level or more, each a variant",
        ));
    }
    let mut name = None;
    for attr in input.attrs.iter().filter(|a| a.path().is_ident("pgorm")) {
        attr.parse_nested_meta(|meta| {
            if meta.path.is_ident("name") {
                string(&meta, &mut name, "name")
            } else {
                Err(meta.error("unknown `Classification` key: a scheme takes `name`"))
            }
        })?;
    }
    let (name, name_span) = declared_name(&name, ident);
    let mut checks = vec![refusal_const(
        name_span,
        quote!(pgorm::personal::check::name(pgorm::personal::check::NameOf::Scheme, #name)),
    )];
    let mut variants = Vec::new();
    let mut levels = Vec::new();
    for variant in &data.variants {
        if !matches!(variant.fields, Fields::Unit) {
            return Err(syn::Error::new(
                variant.span(),
                "a level of a classification scheme is a variant without fields",
            ));
        }
        let (mut level_name, mut level_label) = (None, None);
        for attr in variant.attrs.iter().filter(|a| a.path().is_ident("pgorm")) {
            attr.parse_nested_meta(|meta| {
                if meta.path.is_ident("name") {
                    string(&meta, &mut level_name, "name")
                } else if meta.path.is_ident("label") {
                    string(&meta, &mut level_label, "label")
                } else {
                    Err(meta.error("unknown level key: a level takes `name` and `label`"))
                }
            })?;
        }
        let (level_name, level_span) = declared_name(&level_name, &variant.ident);
        let level_label = level_label
            .map(|l| l.value())
            .unwrap_or_else(|| level_name.clone());
        checks.push(refusal_const(
            level_span,
            quote!(pgorm::personal::check::name(pgorm::personal::check::NameOf::Level, #level_name)),
        ));
        variants.push(variant.ident.clone());
        levels.push((level_name, level_label));
    }
    let spelled: Vec<String> = variants.iter().map(ToString::to_string).collect();
    let ranks = (0..variants.len()).collect::<Vec<usize>>();
    let level_names = levels.iter().map(|(name, _)| name);
    let level_labels = levels.iter().map(|(_, label)| label);
    Ok(quote! {
        #[automatically_derived]
        impl pgorm::personal::Classification for #ident {
            const NAME: &'static str = #name;
            const VARIANTS: &'static [&'static str] = &[#( #spelled ),*];

            fn rank(&self) -> usize {
                match self {
                    #( Self::#variants => #ranks, )*
                }
            }

            fn def() -> pgorm::personal::ClassificationDef {
                pgorm::personal::ClassificationDef::new(#name)
                    #( .with_level(#level_names, #level_labels) )*
            }
        }

        #( #checks )*
    })
}

/// How long a category's fields are kept, as written.
enum Retained {
    UntilErasure,
    UntilDeleted,
    For {
        unit: Ident,
        amount: syn::LitInt,
        from: Option<Ident>,
    },
}

/// What erasing a category's field does, as written.
enum Erased {
    Null,
    Replace(TokenStream, TokenStream),
    Pseudonymise,
    DeleteRow,
}

/// `retain = until_erasure`, `retain = until_deleted` or `retain(for =
/// <period>, from = <column>)`.
fn retained(meta: &ParseNestedMeta) -> syn::Result<Retained> {
    if meta.input.peek(Token![=]) {
        let word = word(meta)?;
        return match word.to_string().as_str() {
            "until_erasure" => Ok(Retained::UntilErasure),
            "until_deleted" => Ok(Retained::UntilDeleted),
            _ => Err(syn::Error::new(
                word.span(),
                "`retain` is `until_erasure`, `until_deleted` or `retain(for = <period>, from \
                 = <column>)`",
            )),
        };
    }
    let mut period: Option<(Ident, syn::LitInt)> = None;
    let mut from: Option<Ident> = None;
    meta.parse_nested_meta(|item| {
        if item.path.is_ident("for") {
            if period.is_some() {
                return Err(item.error("`for` is given twice"));
            }
            let expr: Expr = item.value()?.parse()?;
            let refusal = || {
                syn::Error::new(
                    expr.span(),
                    "a period is `days(n)`, `months(n)` or `years(n)`, `n` a positive integer",
                )
            };
            let Expr::Call(call) = &expr else {
                return Err(refusal());
            };
            let unit = match &*call.func {
                Expr::Path(path) => path.path.get_ident().cloned(),
                _ => None,
            };
            let unit = match unit {
                Some(unit) if ["days", "months", "years"].contains(&unit.to_string().as_str()) => {
                    unit
                }
                _ => return Err(refusal()),
            };
            let amount = match call.args.iter().collect::<Vec<_>>().as_slice() {
                [
                    Expr::Lit(ExprLit {
                        lit: Lit::Int(amount),
                        ..
                    }),
                ] => amount.clone(),
                _ => return Err(refusal()),
            };
            period = Some((unit, amount));
            Ok(())
        } else if item.path.is_ident("from") {
            if from.is_some() {
                return Err(item.error("`from` is given twice"));
            }
            from = Some(item.value()?.call(Ident::parse_any)?);
            Ok(())
        } else {
            Err(item.error("`retain(..)` takes `for = <period>` and `from = <column>`"))
        }
    })?;
    let Some((unit, amount)) = period else {
        return Err(
            meta.error("`retain(..)` names its period: `retain(for = years(6), from = ..)`")
        );
    };
    Ok(Retained::For { unit, amount, from })
}

/// `erase = null`, `replace(<literal>)`, `pseudonymise` or `delete_row`.
fn erased(meta: &ParseNestedMeta) -> syn::Result<Erased> {
    let expr: Expr = meta.value()?.parse()?;
    let refusal = || {
        syn::Error::new(
            expr.span(),
            "`erase` is `null`, `replace(<literal>)`, `pseudonymise` or `delete_row`",
        )
    };
    match &expr {
        Expr::Path(path) => match path.path.get_ident().map(ToString::to_string).as_deref() {
            Some("null") => Ok(Erased::Null),
            Some("pseudonymise") => Ok(Erased::Pseudonymise),
            Some("delete_row") => Ok(Erased::DeleteRow),
            _ => Err(refusal()),
        },
        Expr::Call(call) if matches!(&*call.func, Expr::Path(p) if p.path.is_ident("replace")) => {
            let [literal] = call.args.iter().collect::<Vec<_>>()[..] else {
                return Err(refusal());
            };
            let (value, ty) = replacement(literal)?;
            Ok(Erased::Replace(value, ty))
        }
        _ => Err(refusal()),
    }
}

/// A `replace` literal as the value written and its type: a string's
/// `&'static str`, a number's suffix or else `i32` or `f64`, a boolean's
/// `bool`.
fn replacement(literal: &Expr) -> syn::Result<(TokenStream, TokenStream)> {
    let refusal = || {
        syn::Error::new(
            literal.span(),
            "`replace` takes a literal: a string, a number or a boolean",
        )
    };
    let (negative, lit) = match literal {
        Expr::Lit(ExprLit { lit, .. }) => (false, lit),
        Expr::Unary(unary) if matches!(unary.op, UnOp::Neg(_)) => match &*unary.expr {
            Expr::Lit(ExprLit { lit, .. }) => (true, lit),
            _ => return Err(refusal()),
        },
        _ => return Err(refusal()),
    };
    let sign = negative.then(|| quote!(-));
    match lit {
        Lit::Str(s) if !negative => Ok((quote!(#s), quote!(&'static str))),
        Lit::Bool(b) if !negative => Ok((quote!(#b), quote!(bool))),
        Lit::Int(int) => {
            let ty = match int.suffix() {
                "" => "i32",
                suffix => suffix,
            };
            let typed = syn::LitInt::new(&format!("{}{ty}", int.base10_digits()), int.span());
            let ty = Ident::new(ty, int.span());
            Ok((quote!(#sign #typed), quote!(#ty)))
        }
        Lit::Float(float) => {
            let ty = match float.suffix() {
                "" => "f64",
                suffix => suffix,
            };
            let typed = syn::LitFloat::new(&format!("{}{ty}", float.base10_digits()), float.span());
            let ty = Ident::new(ty, float.span());
            Ok((quote!(#sign #typed), quote!(#ty)))
        }
        _ => Err(refusal()),
    }
}

/// `#[derive(PersonalData)]` and `#[derive(ClassifiedData)]` on a unit
/// struct: a category of personal data, or of classified data relating to
/// no subject.
// [spec:pgorm:def:personal.category]
// [spec:pgorm:def:personal.classified]
// [spec:pgorm:req:personal.checks]
// [spec:pgorm:req:personal.regime-checks]
pub fn expand_derive_category(input: DeriveInput, personal: bool) -> syn::Result<TokenStream> {
    let what = if personal {
        "a personal category"
    } else {
        "a classified category"
    };
    no_generics(&input, what)?;
    unit_struct(&input, what)?;
    let ident = &input.ident;
    let CategoryKeys {
        name,
        label,
        anon,
        activities,
        retain,
        erase,
        hold,
        level,
        source,
    } = CategoryKeys::parse(&input, personal)?;
    let required = |what: &str| {
        syn::Error::new(
            ident.span(),
            format!(
                "a category names {what}: each is a choice about the data, and a default would \
                 be a choice the program did not make"
            ),
        )
    };
    let activities = match (personal, activities) {
        (true, None) => return Err(required("the `activity` processing it")),
        (_, activities) => activities.unwrap_or_default(),
    };
    let Some((retain, retain_span)) = retain else {
        return Err(required(if personal {
            "how long it is kept, `retain = until_erasure` or `retain(for = .., from = ..)`"
        } else {
            "how long it is kept, `retain = until_deleted` or `retain(for = .., from = ..)`"
        }));
    };
    let Some(erase) = erase else {
        return Err(required(
            "what erasing one of its fields does, `erase = null`, `replace(..)`, \
             `pseudonymise` or `delete_row`",
        ));
    };
    let (name, name_span) = declared_name(&name, ident);
    let label = label.map(|l| l.value()).unwrap_or_else(|| name.clone());
    let mut checks = vec![refusal_const(
        name_span,
        quote!(pgorm::personal::check::name(pgorm::personal::check::NameOf::Category, #name)),
    )];
    if personal {
        let count = activities.len();
        checks.push(refusal_const(
            activities.first().map_or(ident.span(), Spanned::span),
            quote!(pgorm::personal::check::activities(#name, #count)),
        ));
    }
    let timed = matches!(retain, Retained::For { .. });
    let held = hold.is_some();
    checks.push(refusal_const(
        hold.as_ref().map_or(retain_span, Spanned::span),
        quote!(pgorm::personal::check::hold(#name, #held, #timed)),
    ));
    let (retain_expr, from) = match &retain {
        Retained::UntilErasure => (quote!(pgorm::personal::Retain::UntilErasure), quote!(None)),
        Retained::UntilDeleted => (quote!(pgorm::personal::Retain::UntilDeleted), quote!(None)),
        Retained::For { unit, amount, from } => {
            let variant = match unit.to_string().as_str() {
                "days" => quote!(Days),
                "months" => quote!(Months),
                _ => quote!(Years),
            };
            let amount_value: u32 = amount.base10_parse().map_err(|_| {
                syn::Error::new(amount.span(), "a period's `n` is a positive integer")
            })?;
            checks.push(refusal_const(
                amount.span(),
                quote!(pgorm::personal::check::period(#name, #amount_value)),
            ));
            let from_name = from.as_ref().map(ToString::to_string);
            let from_expr = match &from_name {
                Some(from) => {
                    quote!(::std::option::Option::Some(::std::string::String::from(#from)))
                }
                None => quote!(::std::option::Option::None),
            };
            let from_facts = match &from_name {
                Some(from) => quote!(::std::option::Option::Some(#from)),
                None => quote!(::std::option::Option::None),
            };
            (
                quote!(pgorm::personal::Retain::For {
                    period: pgorm::personal::Period::#variant(#amount_value),
                    from: #from_expr,
                }),
                from_facts,
            )
        }
    };
    let (erase_expr, erase_facts, erasure_into) = match &erase {
        Erased::Null => (quote!(Null), quote!(Null), None),
        Erased::Pseudonymise => (quote!(Pseudonymise), quote!(Pseudonymise), None),
        Erased::DeleteRow => (quote!(DeleteRow), quote!(DeleteRow), None),
        Erased::Replace(value, ty) => (
            quote!(Replace(pgorm::Value::from(#value))),
            quote!(Replace),
            Some(ty.clone()),
        ),
    };
    let erasure_into = match erasure_into {
        Some(ty) => quote! {
            #[automatically_derived]
            impl<T> pgorm::personal::ErasureInto<T> for #ident where #ty: ::core::convert::Into<T> {}
        },
        None => quote! {
            #[automatically_derived]
            impl<T> pgorm::personal::ErasureInto<T> for #ident {}
        },
    };
    let level_def = match &level {
        Some(level) => {
            let mut scheme = level.clone();
            let variant = scheme
                .segments
                .pop()
                .map(|segment| segment.ident.to_string())
                .unwrap_or_default();
            scheme.segments.pop_punct();
            let written = spell_path(level);
            let scheme_written = spell_path(&scheme);
            let not_scheme = format!(
                "the category `{name}` is classified at `{written}`, and `{scheme_written}` is \
                 not a `Classification`: derive `Classification` on it"
            );
            let not_level = format!(
                "the category `{name}` is classified at `{written}`, and `{variant}` is not a \
                 level of `{scheme_written}`"
            );
            checks.push(quote_spanned! {level.span()=>
                const _: () = {
                    #[allow(unused_imports)]
                    use pgorm::personal::Unprobed as _;
                    match pgorm::personal::Probe::<#scheme>::CLASSIFICATION {
                        ::std::option::Option::None => ::core::panic!(#not_scheme),
                        ::std::option::Option::Some(scheme) => {
                            if pgorm::personal::check::position(scheme.variants, #variant).is_none() {
                                ::core::panic!(#not_level);
                            }
                        }
                    }
                };
            });
            quote! {
                let category = {
                    #[allow(unused_imports)]
                    use pgorm::personal::Unprobed as _;
                    let level = pgorm::personal::Probe::<#scheme>::CLASSIFICATION.and_then(|scheme| {
                        pgorm::personal::check::position(scheme.variants, #variant)
                            .and_then(|rank| (scheme.def)().level_at(rank))
                    });
                    match level {
                        ::std::option::Option::Some(level) => category.with_level(level),
                        ::std::option::Option::None => category,
                    }
                };
            }
        }
        None => TokenStream::new(),
    };
    let anon = anon.map(|anon| quote!(.with_anon(#anon)));
    let constructor = if personal {
        quote! {
            pgorm::personal::CategoryDef::personal(
                #name,
                [#( <#activities as pgorm::personal::Activity>::def() ),*],
                #retain_expr,
                pgorm::personal::Erase::#erase_expr,
            )
        }
    } else {
        quote! {
            pgorm::personal::CategoryDef::classified(
                #name,
                #retain_expr,
                pgorm::personal::Erase::#erase_expr,
            )
        }
    };
    let hold_def = hold
        .as_ref()
        .map(|hold| quote!(.with_hold(<#hold as pgorm::personal::Hold>::def())));
    let source = source.map(|source| quote!(.with_source(#source)));
    let shared = shared(
        ident,
        quote!(pgorm::personal::DataCategory),
        quote!(pgorm::personal::CategoryDef),
    );
    let personal_impl = personal.then(|| {
        let hold = match &hold {
            Some(hold) => quote!(#hold),
            None => quote!(()),
        };
        let activity_list = type_list(activities.iter());
        let mut distinct_activities: Vec<(&Path, String)> = Vec::new();
        for act in &activities {
            let spelled = spell_path(act);
            if !distinct_activities.iter().any(|(_, s)| *s == spelled) {
                distinct_activities.push((act, spelled));
            }
        }
        let serves = distinct_activities.iter().map(|(act, _)| {
            quote! {
                #[automatically_derived]
                impl pgorm::personal::Serves<#act> for #ident {}
            }
        });
        quote! {
            #[automatically_derived]
            impl pgorm::personal::PersonalData for #ident {
                type Activities = #activity_list;
                type Hold = #hold;
            }

            #( #serves )*
        }
    });
    Ok(quote! {
        #[automatically_derived]
        impl pgorm::personal::DataCategory for #ident {
            const NAME: &'static str = #name;
            const FACTS: pgorm::personal::check::CategoryFacts<'static> =
                pgorm::personal::check::CategoryFacts {
                    name: #name,
                    personal: #personal,
                    erase: pgorm::personal::check::EraseFacts::#erase_facts,
                    timed: #timed,
                    from: #from,
                };

            fn def() -> pgorm::personal::CategoryDef {
                let category = #constructor
                    .with_label(#label)
                    #hold_def
                    #source
                    #anon;
                #level_def
                category
            }

            #shared
        }

        #personal_impl

        #erasure_into

        #( #checks )*
    })
}

/// A category derive's keys as written, each given once.
#[derive(Default)]
struct CategoryKeys {
    name: Option<LitStr>,
    label: Option<LitStr>,
    anon: Option<LitStr>,
    activities: Option<Vec<Path>>,
    retain: Option<(Retained, Span)>,
    erase: Option<Erased>,
    hold: Option<Path>,
    level: Option<Path>,
    source: Option<TokenStream>,
}

impl CategoryKeys {
    /// Read the keys of a personal category, or of a classified one, which
    /// takes no `activity`, `hold` or `source`.
    fn parse(input: &DeriveInput, personal: bool) -> syn::Result<Self> {
        let mut keys = Self::default();
        for attr in input.attrs.iter().filter(|a| a.path().is_ident("pgorm")) {
            attr.parse_nested_meta(|meta| {
                let twice = |key: &str| meta.error(format!("`{key}` is given twice"));
                if meta.path.is_ident("name") {
                    string(&meta, &mut keys.name, "name")
                } else if meta.path.is_ident("label") {
                    string(&meta, &mut keys.label, "label")
                } else if meta.path.is_ident("anon") {
                    string(&meta, &mut keys.anon, "anon")
                } else if personal && meta.path.is_ident("activity") {
                    if keys.activities.is_some() {
                        return Err(twice("activity"));
                    }
                    keys.activities = Some(paths(meta.value()?)?);
                    Ok(())
                } else if meta.path.is_ident("retain") {
                    if keys.retain.is_some() {
                        return Err(twice("retain"));
                    }
                    keys.retain = Some(retained_by(&meta, personal)?);
                    Ok(())
                } else if meta.path.is_ident("erase") {
                    if keys.erase.is_some() {
                        return Err(twice("erase"));
                    }
                    keys.erase = Some(erased(&meta)?);
                    Ok(())
                } else if personal && meta.path.is_ident("hold") {
                    if keys.hold.is_some() {
                        return Err(twice("hold"));
                    }
                    keys.hold = Some(meta.value()?.call(Path::parse_mod_style)?);
                    Ok(())
                } else if meta.path.is_ident("level") {
                    if keys.level.is_some() {
                        return Err(twice("level"));
                    }
                    let path: Path = meta.value()?.call(Path::parse_mod_style)?;
                    if path.segments.len() < 2 {
                        return Err(syn::Error::new(
                            path.span(),
                            "a category's `level` is written as its path, the scheme and the \
                             level: `Level::Restricted`",
                        ));
                    }
                    keys.level = Some(path);
                    Ok(())
                } else if personal && meta.path.is_ident("source") {
                    if keys.source.is_some() {
                        return Err(twice("source"));
                    }
                    keys.source = Some(sourced(meta.value()?)?);
                    Ok(())
                } else if personal {
                    Err(meta.error(
                        "unknown `PersonalData` key: a personal category takes `name`, `label`, \
                         `activity`, `retain`, `erase`, `hold`, `level`, `source` and `anon`",
                    ))
                } else {
                    Err(meta.error(
                        "unknown `ClassifiedData` key: a classified category takes `name`, `label`, \
                         `retain`, `erase`, `level` and `anon`",
                    ))
                }
            })?;
        }
        Ok(keys)
    }
}

/// A category's `retain`, refused where it is the other kind of category's:
/// a personal category is not kept `until_deleted`, nor a classified one
/// `until_erasure`.
fn retained_by(meta: &ParseNestedMeta, personal: bool) -> syn::Result<(Retained, Span)> {
    let span = meta.path.span();
    let retained = retained(meta)?;
    match (&retained, personal) {
        (Retained::UntilDeleted, true) => Err(syn::Error::new(
            span,
            "a personal category is kept `until_erasure` or for a period; `until_deleted` is a \
             classified category's",
        )),
        (Retained::UntilErasure, false) => Err(syn::Error::new(
            span,
            "a classified category relates to no subject, so it is kept `until_deleted` or for a \
             period, not `until_erasure`",
        )),
        _ => Ok((retained, span)),
    }
}

/// `source = subject`, `derived` or `third_party("..")`.
fn sourced(value: ParseStream) -> syn::Result<TokenStream> {
    let expr: Expr = value.parse()?;
    let refusal = || {
        syn::Error::new(
            expr.span(),
            "`source` is `subject`, `derived` or `third_party(\"..\")`, naming the source",
        )
    };
    match &expr {
        Expr::Path(path) if path.path.is_ident("subject") => {
            Ok(quote!(pgorm::personal::Source::Subject))
        }
        Expr::Path(path) if path.path.is_ident("derived") => {
            Ok(quote!(pgorm::personal::Source::Derived))
        }
        Expr::Call(call) if matches!(&*call.func, Expr::Path(p) if p.path.is_ident("third_party")) => {
            match call.args.iter().collect::<Vec<_>>()[..] {
                [
                    Expr::Lit(ExprLit {
                        lit: Lit::Str(named),
                        ..
                    }),
                ] => Ok(quote!(pgorm::personal::Source::ThirdParty(
                    ::std::string::String::from(#named)
                ))),
                _ => Err(refusal()),
            }
        }
        _ => Err(refusal()),
    }
}

/// An `of`, as written: a subject column of the row, `via(E)`, or `any` or
/// `all` of several.
#[derive(Clone)]
pub(crate) enum LinkSyntax {
    Field(Ident),
    Via(Path),
    Any(Vec<LinkSyntax>),
    All(Vec<Ident>),
}

// [spec:pgorm:def:personal.field]
pub(crate) fn parse_link(meta: &ParseNestedMeta) -> syn::Result<LinkSyntax> {
    let value = meta.value()?;
    if value.peek(LitStr) {
        let lit: LitStr = value.parse()?;
        return Err(syn::Error::new(
            lit.span(),
            "`of` is Rust code, written bare: remove the quotes",
        ));
    }
    let expr: Expr = value.parse()?;
    link_of(&expr, false)
}

fn link_of(expr: &Expr, nested: bool) -> syn::Result<LinkSyntax> {
    let refusal = || {
        syn::Error::new(
            expr.span(),
            "`of` names a subject column of the row, `via(path::Entity)`, `any(<link>, ..)` or \
             `all(<column>, ..)`",
        )
    };
    match expr {
        Expr::Path(path) => match path.path.get_ident() {
            Some(field) => Ok(LinkSyntax::Field(field.clone())),
            None => Err(refusal()),
        },
        Expr::Call(call) => {
            let Expr::Path(func) = &*call.func else {
                return Err(refusal());
            };
            let form = func.path.get_ident().map(ToString::to_string);
            match form.as_deref() {
                Some("via") => match call.args.iter().collect::<Vec<_>>()[..] {
                    [Expr::Path(target)] => Ok(LinkSyntax::Via(target.path.clone())),
                    _ => Err(syn::Error::new(
                        call.span(),
                        "`via` names the entity a belongs-to relation reaches: \
                         `via(path::Entity)`",
                    )),
                },
                Some(form @ ("any" | "all")) if nested => Err(syn::Error::new(
                    func.span(),
                    format!(
                        "an `any` or an `all` takes links, a subject column or a `via`; \
                         `{form}` is not one"
                    ),
                )),
                Some("any") => Ok(LinkSyntax::Any(
                    call.args
                        .iter()
                        .map(|arg| link_of(arg, true))
                        .collect::<syn::Result<_>>()?,
                )),
                Some("all") => Ok(LinkSyntax::All(
                    call.args
                        .iter()
                        .map(|arg| match link_of(arg, true)? {
                            LinkSyntax::Field(field) => Ok(field),
                            _ => Err(syn::Error::new(
                                arg.span(),
                                "an `all` takes subject columns of its own row: a `via` \
                                 link's subject is detached on another row, by another \
                                 table's erasure, in an order this row's does not control",
                            )),
                        })
                        .collect::<syn::Result<_>>()?,
                )),
                _ => Err(refusal()),
            }
        }
        _ => Err(refusal()),
    }
}

/// What a model's field declares of personal data, and what its checks read
/// of the field.
pub(crate) struct PersonalField {
    /// The field's Rust identifier, as written (`r#type` kept).
    pub(crate) ident: Ident,
    /// The field's name, raw prefix trimmed, which a default label names.
    pub(crate) field: String,
    pub(crate) column: String,
    /// The `Column` enum variant for this field (`None` when `ignore`d).
    pub(crate) variant: Option<Ident>,
    pub(crate) ty: Type,
    /// Its type, `Option` unwrapped: what a `replace` literal converts into.
    pub(crate) inner: Type,
    pub(crate) span: Span,
    /// `personal = <path>` (true) or `classified = <path>` (false).
    pub(crate) data: Option<(bool, Path)>,
    pub(crate) of: Option<LinkSyntax>,
    pub(crate) label: Option<LitStr>,
    pub(crate) retain_from: bool,
    pub(crate) nullable: bool,
    pub(crate) unique: bool,
    pub(crate) ignored: bool,
    pub(crate) generated: bool,
    pub(crate) immutable: bool,
    pub(crate) primary_key: bool,
}

/// What the composite derive's container declares of personal data.
#[derive(Default)]
pub(crate) struct PersonalContainer {
    pub(crate) of: Option<LinkSyntax>,
    pub(crate) no_personal_data: Option<Span>,
    pub(crate) gated: Option<Span>,
}

/// What a model's personal declarations expand to: the items written beside
/// the entity, and each column's builder calls on its `ColumnDef`, by the
/// field's position.
pub(crate) struct PersonalExpansion {
    pub(crate) items: TokenStream,
    pub(crate) column_parts: Vec<TokenStream>,
    pub(crate) gating: EntityGating,
}

const FACTS: &str = "__PGORM_PERSONAL_FACTS";

fn column_of(fields: &[PersonalField], field: &Ident) -> String {
    let name = field.to_string();
    let name = name.trim_start_matches("r#");
    fields
        .iter()
        .find(|f| f.field == name)
        .map(|f| f.column.clone())
        .unwrap_or_else(|| name.to_owned())
}

fn link_facts(fields: &[PersonalField], link: &LinkSyntax) -> TokenStream {
    let item = |link: &LinkSyntax| match link {
        LinkSyntax::Field(field) => {
            let column = column_of(fields, field);
            quote!(pgorm::personal::check::LinkItem::Column(#column))
        }
        LinkSyntax::Via(target) => {
            let written = spell_path(target);
            quote!(pgorm::personal::check::LinkItem::Via {
                target: #written,
                related: pgorm::personal::Probe2::<Entity, #target>::RELATED,
            })
        }
        LinkSyntax::Any(_) | LinkSyntax::All(_) => {
            quote!(pgorm::personal::check::LinkItem::Column(""))
        }
    };
    match link {
        LinkSyntax::Field(_) | LinkSyntax::Via(_) => {
            let item = item(link);
            quote!(pgorm::personal::check::LinkFacts::One(#item))
        }
        LinkSyntax::Any(links) => {
            let items = links.iter().map(item);
            quote!(pgorm::personal::check::LinkFacts::Any(&[#( #items ),*]))
        }
        LinkSyntax::All(columns) => {
            let columns = columns.iter().map(|field| column_of(fields, field));
            quote!(pgorm::personal::check::LinkFacts::All(&[#( #columns ),*]))
        }
    }
}

fn link_expr(fields: &[PersonalField], link: &LinkSyntax) -> TokenStream {
    match link {
        LinkSyntax::Field(field) => {
            let column = column_of(fields, field);
            quote!(pgorm::personal::Link::Column(::std::string::String::from(#column)))
        }
        LinkSyntax::Via(target) => {
            quote!(pgorm::personal::Link::via_probe(pgorm::personal::Probe::<#target>::TABLE))
        }
        LinkSyntax::Any(links) => {
            let links = links.iter().map(|link| link_expr(fields, link));
            quote!(pgorm::personal::Link::Any(::std::vec![#( #links ),*]))
        }
        LinkSyntax::All(columns) => {
            let columns = columns.iter().map(|field| column_of(fields, field));
            quote!(pgorm::personal::Link::All(
                ::std::vec![#( ::std::string::String::from(#columns) ),*]
            ))
        }
    }
}

fn some_or_none(value: Option<TokenStream>) -> TokenStream {
    match value {
        Some(value) => quote!(::std::option::Option::Some(#value)),
        None => quote!(::std::option::Option::None),
    }
}

/// Masked `Debug` implementation for a `Model` holding any personal or
/// classified field: plain Rust field types are preserved while `Debug`
/// prints `<personal>`, `<classified>`, or `<redacted>`.
// [spec:pgorm:req:personal.mask-debug]
fn expand_model_debug(model_ident: &Ident, fields: &[PersonalField]) -> TokenStream {
    if !fields.iter().any(|field| field.data.is_some()) {
        return TokenStream::new();
    }
    let debug_fields = fields.iter().map(|field| {
        let name = &field.field;
        if let Some((personal, _)) = &field.data {
            let ty = &field.ty;
            let mask = if *personal {
                quote!(pgorm::pgorm_query::Mask::Personal)
            } else {
                quote!(pgorm::pgorm_query::Mask::Classified)
            };
            quote! {
                .field(#name, &pgorm::redacted::__private::MaskedDebug(
                    if pgorm::redacted::__private::RedactedProbe::<#ty>::IS_REDACTED {
                        pgorm::pgorm_query::Mask::Redacted
                    } else {
                        #mask
                    }
                ))
            }
        } else {
            let ident = &field.ident;
            quote! {
                .field(#name, &self.#ident)
            }
        }
    });
    quote! {
        #[automatically_derived]
        impl ::std::fmt::Debug for #model_ident {
            fn fmt(&self, f: &mut ::std::fmt::Formatter<'_>) -> ::std::fmt::Result {
                #[allow(unused_imports)]
                use pgorm::redacted::__private::NotRedacted as _;
                f.debug_struct(stringify!(#model_ident))
                    #( #debug_fields )*
                    .finish()
            }
        }
    }
}

/// What the composite derive writes for a model's personal declarations:
/// the entity's `EntityPersonal`; each column's subject, category and clock,
/// its subject found by its type's `Subject` however the type is spelled;
/// and, where the model declares any, the facts its checks read and a
/// `const` per declaring field refusing what they cannot mean.
// [spec:pgorm:def:personal.field]
// [spec:pgorm:def:personal.subject]
// [spec:pgorm:def:personal.as-data]
// [spec:pgorm:req:personal.checks]
// [spec:pgorm:req:personal.retention-clock]
// [spec:pgorm:req:personal.no-personal-data]
// [spec:pgorm:def:personal.gate]
// [spec:pgorm:req:personal.regime-checks]
// [spec:pgorm:def:personal.not-secret]
// [spec:pgorm:req:personal.mask-debug]
pub(crate) fn expand_entity_personal(
    model_ident: &Ident,
    model: &str,
    fields: &[PersonalField],
    container: &PersonalContainer,
) -> PersonalExpansion {
    let facts = Ident::new(FACTS, Span::call_site());
    let no_personal_data = container.no_personal_data.is_some();
    let gated = container.gated.is_some();
    let declares = container.of.is_some()
        || no_personal_data
        || fields.iter().any(|f| f.data.is_some() || f.retain_from);
    let column_parts = fields
        .iter()
        .map(|field| {
            let ty = &field.ty;
            let mut part = quote!(.subject_probe(pgorm::personal::Probe::<#ty>::SUBJECT_DEF));
            if let Some((personal, category)) = &field.data {
                let label = some_or_none(field.label.as_ref().map(|label| quote!(#label)));
                let name = &field.field;
                if *personal {
                    let link = match &field.of {
                        Some(of) => link_expr(fields, of),
                        None => {
                            let own = &field.column;
                            let otherwise = match &container.of {
                                Some(of) => link_expr(fields, of),
                                None => quote! {
                                    pgorm::personal::Link::Column(::std::string::String::from(
                                        pgorm::personal::check::row_subject(&#facts),
                                    ))
                                },
                            };
                            quote! {
                                if pgorm::personal::Probe::<#ty>::SUBJECT.is_some() {
                                    pgorm::personal::Link::Column(::std::string::String::from(#own))
                                } else {
                                    #otherwise
                                }
                            }
                        }
                    };
                    part.extend(quote! {
                        .personal_probe(
                            pgorm::personal::Probe::<#category>::CATEGORY_DEF,
                            #link,
                            #label,
                            #name,
                        )
                    });
                } else {
                    part.extend(quote! {
                        .classified_probe(
                            pgorm::personal::Probe::<#category>::CATEGORY_DEF,
                            #label,
                            #name,
                        )
                    });
                }
            }
            if field.retain_from {
                part.extend(quote!(.retain_from()));
            }
            part
        })
        .collect();
    let mut categories: Vec<(&Path, String)> = Vec::new();
    for field in fields {
        if let Some((true, category)) = &field.data {
            let written = spell_path(category);
            if !categories.iter().any(|(_, seen)| *seen == written) {
                categories.push((category, written));
            }
        }
    }
    let category_list = type_list(categories.iter().map(|(path, _)| *path));
    let mut via_paths: Vec<(&Path, String)> = Vec::new();
    fn collect_vias<'a>(link: &'a LinkSyntax, out: &mut Vec<(&'a Path, String)>) {
        match link {
            LinkSyntax::Via(path) => {
                let spelled = spell_path(path);
                if !out.iter().any(|(_, s)| *s == spelled) {
                    out.push((path, spelled));
                }
            }
            LinkSyntax::Any(links) => {
                for l in links {
                    collect_vias(l, out);
                }
            }
            LinkSyntax::Field(_) | LinkSyntax::All(_) => {}
        }
    }
    if let Some(of) = &container.of {
        collect_vias(of, &mut via_paths);
    }
    for field in fields {
        if let Some(of) = &field.of {
            collect_vias(of, &mut via_paths);
        }
    }
    let via_targets_impl = (!via_paths.is_empty()).then(|| {
        let targets = via_paths.iter().map(|(path, _)| {
            quote! {
                if let ::std::option::Option::Some(target) =
                    pgorm::personal::Probe::<#path>::VIA_TARGET.and_then(|f| f())
                {
                    targets.push(target);
                }
            }
        });
        quote! {
            fn via_targets() -> ::std::vec::Vec<pgorm::personal::ViaTarget> {
                #[allow(unused_imports)]
                use pgorm::personal::Unprobed as _;
                let mut targets = ::std::vec::Vec::new();
                #( #targets )*
                targets
            }
        }
    });
    let entity_personal = quote! {
        #[automatically_derived]
        impl pgorm::personal::EntityPersonal for Entity {
            const NO_PERSONAL_DATA: bool = #no_personal_data;
            const GATED: bool = #gated;
            type Categories = #category_list;
            #via_targets_impl
        }
    };
    let model_debug = expand_model_debug(model_ident, fields);

    // Compile-time purpose limitation traits (`PurposeAllowed` and `ColumnPurpose`).
    // [spec:pgorm:req:personal.purpose]
    let personal_non_ignored: Vec<(&PersonalField, &Ident, &Path)> = fields
        .iter()
        .filter_map(|field| {
            let variant = field.variant.as_ref()?;
            let (true, cat) = field.data.as_ref()? else {
                return None;
            };
            Some((field, variant, cat))
        })
        .collect();
    let purpose_items = if personal_non_ignored.is_empty() {
        quote! {
            #[automatically_derived]
            impl<Act: ?Sized> pgorm::personal::PurposeAllowed<Act> for Entity {}

            #[automatically_derived]
            impl<const COLUMN: usize, Act: ?Sized> pgorm::personal::ColumnPurpose<COLUMN, Act> for Entity {}
        }
    } else {
        let mut field_traits = TokenStream::new();
        let mut model_bounds: Vec<TokenStream> = Vec::new();
        let mut col_impls = TokenStream::new();
        for field in fields {
            let Some(variant) = &field.variant else {
                continue;
            };
            if let Some((true, cat)) = &field.data {
                let trait_name =
                    format_ident!("__PgormPurposeField{}", field.field.to_upper_camel_case());
                let field_label = format!("{model}.{}", field.field);
                let message = format!(
                    "`{field_label}`, personal in `{{C}}`, does not serve the activity `{{A}}`"
                );
                let label = "`{C}` does not serve `{A}`";
                let note = "read only the fields whose categories serve `{A}`, through a \
                            `PartialModel`, or run under an activity serving `{C}`";
                field_traits.extend(quote! {
                    #[doc(hidden)]
                    #[diagnostic::on_unimplemented(message = #message, label = #label, note = #note)]
                    pub trait #trait_name<C: ?Sized, A: ?Sized> {}

                    #[automatically_derived]
                    #[diagnostic::do_not_recommend]
                    impl<C: ?Sized, A: ?Sized> #trait_name<C, A> for Entity
                    where
                        C: pgorm::personal::Serves<A>,
                    {}
                });
                model_bounds.push(quote!(Entity: #trait_name<#cat, Act>));
                col_impls.extend(quote! {
                    #[automatically_derived]
                    impl<Act: ?Sized> pgorm::personal::ColumnPurpose<{ Column::#variant as usize }, Act> for Entity
                    where
                        Entity: #trait_name<#cat, Act>,
                    {}
                });
            } else {
                col_impls.extend(quote! {
                    #[automatically_derived]
                    impl<Act: ?Sized> pgorm::personal::ColumnPurpose<{ Column::#variant as usize }, Act> for Entity {}
                });
            }
        }
        quote! {
            #field_traits

            #[automatically_derived]
            impl<Act: ?Sized> pgorm::personal::PurposeAllowed<Act> for Entity
            where
                #( #model_bounds ),*
            {}

            #col_impls
        }
    };

    let gating = if gated {
        EntityGating::Explicit
    } else if !categories.is_empty() {
        EntityGating::FromCategories
    } else {
        EntityGating::None
    };
    if !declares {
        return PersonalExpansion {
            items: quote! {
                #entity_personal
                #model_debug
                #purpose_items
            },
            column_parts,
            gating,
        };
    }
    let columns = fields.iter().map(|field| {
        let PersonalField {
            column,
            ty,
            inner,
            nullable,
            unique,
            ignored,
            generated,
            immutable,
            primary_key,
            retain_from,
            ..
        } = field;
        let (data, fits) = match &field.data {
            None => (
                quote!(pgorm::personal::check::DataFacts::None),
                quote!(true),
            ),
            Some((personal, category)) => {
                let written = spell_path(category);
                let variant = if *personal {
                    quote!(Personal)
                } else {
                    quote!(Classified)
                };
                (
                    quote!(pgorm::personal::check::DataFacts::#variant {
                        written: #written,
                        category: pgorm::personal::Probe::<#category>::CATEGORY,
                    }),
                    quote!(pgorm::personal::Probe2::<#category, #inner>::WRITES),
                )
            }
        };
        let of = some_or_none(field.of.as_ref().map(|of| link_facts(fields, of)));
        quote! {
            pgorm::personal::check::ColumnFacts {
                name: #column,
                subject: pgorm::personal::Probe::<#ty>::SUBJECT,
                data: #data,
                of: #of,
                nullable: #nullable,
                unique: #unique,
                ignored: #ignored,
                generated: #generated,
                immutable: #immutable,
                primary_key: #primary_key,
                text: pgorm::personal::Probe::<#ty>::TEXT,
                clock: pgorm::personal::Probe::<#ty>::CLOCK,
                retain_from: #retain_from,
                replacement_fits: #fits,
            }
        }
    });
    let container_of = some_or_none(container.of.as_ref().map(|of| link_facts(fields, of)));
    let checks = fields
        .iter()
        .enumerate()
        .filter(|(_, field)| field.data.is_some() || field.retain_from)
        .map(|(index, field)| {
            refusal_const(
                field.span,
                quote!(pgorm::personal::check::column(&#facts, #index)),
            )
        });
    PersonalExpansion {
        items: quote! {
            #entity_personal
            #model_debug
            #purpose_items

            #[doc(hidden)]
            const #facts: pgorm::personal::check::TableFacts<'static> = {
                #[allow(unused_imports)]
                use pgorm::personal::Unprobed as _;
                pgorm::personal::check::TableFacts {
                    model: #model,
                    columns: &[#( #columns ),*],
                    of: #container_of,
                    no_personal_data: #no_personal_data,
                }
            };

            #( #checks )*
        },
        column_parts,
        gating,
    }
}
