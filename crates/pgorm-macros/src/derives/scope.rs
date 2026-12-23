use heck::ToUpperCamelCase;
use proc_macro2::{Ident, TokenStream};
use quote::{format_ident, quote};
use syn::{Data, DeriveInput, Fields, GenericArgument, PathArguments, Type, spanned::Spanned};

/// `#[derive(Scope)]`: the type is a scope, one value of which is a context
/// of its own.
// [spec:pgorm:def:scope.declare+1]
pub fn expand_derive_scope(input: DeriveInput) -> syn::Result<TokenStream> {
    let ident = &input.ident;
    let (impl_generics, ty_generics, where_clause) = input.generics.split_for_impl();
    Ok(quote! {
        #[automatically_derived]
        impl #impl_generics pgorm::Scope for #ident #ty_generics #where_clause {
            fn as_value(&self) -> ::std::option::Option<pgorm::Value> {
                #[allow(unused_imports)]
                use pgorm::personal::Unprobed as _;
                pgorm::personal::Probe::<Self>::SCOPE_VALUE
                    .map(|to_value| to_value(self as &dyn ::std::any::Any))
            }
        }
    })
}

/// The scope a context's field holds: `S` for a field of a scope `S`, and
/// `S` for an `Every<S>`, read from how the field's type is written, since
/// the derive sees no further than that.
fn held_scope(ty: &Type) -> &Type {
    if let Type::Path(path) = ty
        && path.qself.is_none()
        && let Some(last) = path.path.segments.last()
        && last.ident == "Every"
        && let PathArguments::AngleBracketed(args) = &last.arguments
        && let [GenericArgument::Type(scope)] = args.args.iter().collect::<Vec<_>>().as_slice()
    {
        return scope;
    }
    ty
}

/// `#[derive(ScopeContext)]` on a struct of scopes, `Every`s of them, and at
/// most one `#[pgorm(activity)]` field of an `Activity` type: the struct is a
/// context holding each, with a `Provides<S>` for each scope `S` a field
/// holds. A struct of generic parameters, a field holding a scope another
/// field holds, two `#[pgorm(activity)]` fields, and anything but a struct
/// are refused.
// [spec:pgorm:def:scope.context]
// [spec:pgorm:req:personal.gated]
pub fn expand_derive_scope_context(input: DeriveInput) -> syn::Result<TokenStream> {
    let ident = &input.ident;
    if let Some(param) = input.generics.params.first() {
        return Err(syn::Error::new(
            param.span(),
            "a scope context names its scopes' types; it has no generic parameters",
        ));
    }
    if let Some(attr) = input.attrs.iter().find(|a| a.path().is_ident("pgorm")) {
        return Err(syn::Error::new(
            attr.span(),
            "`#[pgorm(activity)]` goes on the field holding the activity, not on the struct",
        ));
    }
    let Data::Struct(data) = &input.data else {
        return Err(syn::Error::new(
            ident.span(),
            "a scope context is a struct of scopes, each field a scope or an `Every` of one",
        ));
    };
    let raw_fields: Vec<(TokenStream, &syn::Field)> = match &data.fields {
        Fields::Named(named) => named
            .named
            .iter()
            .map(|field| {
                let name = &field.ident;
                (quote!(#name), field)
            })
            .collect(),
        Fields::Unnamed(unnamed) => unnamed
            .unnamed
            .iter()
            .enumerate()
            .map(|(index, field)| {
                let index = syn::Index::from(index);
                (quote!(#index), field)
            })
            .collect(),
        Fields::Unit => Vec::new(),
    };
    let mut scope_fields: Vec<(TokenStream, &Type)> = Vec::new();
    let mut activity_field: Option<(TokenStream, &Type)> = None;
    for (name, field) in raw_fields {
        let mut is_activity = false;
        for attr in field.attrs.iter().filter(|a| a.path().is_ident("pgorm")) {
            attr.parse_nested_meta(|meta| {
                if meta.path.is_ident("activity") {
                    if is_activity {
                        return Err(meta.error("`activity` is given twice on one field"));
                    }
                    is_activity = true;
                    Ok(())
                } else {
                    Err(meta.error(
                        "unknown `ScopeContext` field key: a field takes `#[pgorm(activity)]` alone",
                    ))
                }
            })?;
        }
        if is_activity {
            if activity_field.is_some() {
                return Err(syn::Error::new(
                    field.span(),
                    "this context already holds an activity; a context holds at most one \
                     `#[pgorm(activity)]` field",
                ));
            }
            activity_field = Some((name, &field.ty));
        } else {
            scope_fields.push((name, &field.ty));
        }
    }
    let mut held: Vec<(String, &Type)> = Vec::new();
    for (_, ty) in &scope_fields {
        let scope = held_scope(ty);
        let spelled = quote!(#scope).to_string();
        if held.iter().any(|(seen, _)| *seen == spelled) {
            return Err(syn::Error::new(
                ty.span(),
                format!(
                    "this context already holds `{}`; a context holds each scope once, as \
                     one value of it or as every value of it",
                    scope_label(scope)
                ),
            ));
        }
        held.push((spelled, scope));
    }
    let lookups = scope_fields.iter().map(|(name, _)| {
        quote! { .or_else(|| pgorm::ScopeContext::held(&self.#name, scope)) }
    });
    let listed = scope_fields.iter().map(|(_, ty)| {
        quote! { .chain(<#ty as pgorm::ScopeContext>::held_scopes()) }
    });
    let scope_vals = scope_fields.iter().map(|(name, _)| {
        quote! { .chain(pgorm::ScopeContext::scope_values(&self.#name)) }
    });
    let provides = held.iter().map(|(_, scope)| {
        quote! {
            #[automatically_derived]
            impl pgorm::Provides<#scope> for #ident {}
        }
    });
    let (activity_type, activity_method) = match activity_field {
        Some((name, ty)) => (
            quote!(#ty),
            quote! {
                fn activity(&self) -> ::std::option::Option<pgorm::personal::ActivityDef> {
                    let _ = &self.#name;
                    ::std::option::Option::Some(<#ty as pgorm::personal::Activity>::def())
                }
            },
        ),
        None => (quote!(pgorm::personal::NoActivity), TokenStream::new()),
    };
    let scopes: Vec<&Type> = held.iter().map(|(_, scope)| *scope).collect();
    let calls = inventory_calls(ident, &scopes);
    Ok(quote! {
        #[automatically_derived]
        impl pgorm::ScopeContext for #ident {
            type Activity = #activity_type;

            fn held(
                &self,
                scope: ::std::any::TypeId,
            ) -> ::std::option::Option<pgorm::Held<'_, dyn ::std::any::Any>> {
                ::std::option::Option::None #( #lookups )*
            }

            #activity_method

            fn scope_values(
                &self,
            ) -> ::std::vec::Vec<(::std::string::String, ::std::option::Option<pgorm::Value>)> {
                ::std::iter::empty() #( #scope_vals )* .collect()
            }

            fn held_scopes() -> ::std::vec::Vec<pgorm::ScopeId> {
                ::std::iter::empty() #( #listed )* .collect()
            }
        }

        #( #provides )*

        #calls
    })
}

/// What an inventory under the context `ident`, holding `scopes`, asks of
/// it: `CoveredBy<C>` for each context `C` holding every one of them, and
/// `HoldsNoScope` under a bound of a trait of its own no type implements,
/// whose message names the scopes, so a call taking no context on such an
/// inventory is refused in words naming them. A context of no scope takes
/// the calls taking none.
// [spec:pgorm:req:personal.calls-for]
fn inventory_calls(ident: &Ident, scopes: &[&Type]) -> TokenStream {
    let covered = quote! {
        #[automatically_derived]
        #[diagnostic::do_not_recommend]
        impl<C: ?Sized #( + pgorm::Provides<#scopes> )*> pgorm::CoveredBy<C> for #ident {}
    };
    if scopes.is_empty() {
        return quote! {
            #covered

            #[automatically_derived]
            impl<T: ?Sized> pgorm::HoldsNoScope<T> for #ident {}
        };
    }
    let labels: Vec<String> = scopes.iter().map(|scope| scope_label(scope)).collect();
    let message = format!(
        "the inventory's context `{ident}` holds {}, so each of its calls is given a context \
         holding them",
        listed(&labels)
    );
    let note = "call the `_for` form, given a context first: `inventory.export_for(&db, &cx, \
                &subject)`, `inventory.erase_for(&db, &cx, &subject)`";
    quote! {
        #covered

        const _: () = {
            #[diagnostic::on_unimplemented(
                message = #message,
                label = "this call takes no context",
                note = #note
            )]
            pub trait HoldsScopes {}

            #[automatically_derived]
            impl<T: ?Sized + HoldsScopes> pgorm::HoldsNoScope<T> for #ident {}
        };
    }
}

/// How a scope is named in a message: the last segment of the path its type
/// is written as, or the type as written.
pub(crate) fn scope_label(ty: &Type) -> String {
    match ty {
        Type::Path(path) if path.qself.is_none() => path
            .path
            .segments
            .last()
            .map(|segment| segment.ident.to_string())
            .unwrap_or_else(|| quote!(#ty).to_string()),
        _ => quote!(#ty).to_string(),
    }
}

/// `` `A` ``, `` `A` and `B` ``, `` `A`, `B` and `C` ``.
fn listed(labels: &[String]) -> String {
    let quoted: Vec<String> = labels.iter().map(|label| format!("`{label}`")).collect();
    match quoted.split_last() {
        Some((last, [])) => last.clone(),
        Some((last, rest)) => format!("{} and {last}", rest.join(", ")),
        None => String::new(),
    }
}

/// The scopes an entity declares: each column `#[pgorm(scope)]` marks, by its
/// `Column` variant and the field's type, which is the scope; and each type
/// the container's `scope(..)` names, whose `ScopeOn` the program writes.
#[derive(Default)]
pub(crate) struct DeclaredScopes {
    pub(crate) columns: Vec<(Ident, Type)>,
    pub(crate) written: Vec<Type>,
}

/// The name of the trait an entity's scopes are checked through: the table's
/// in UpperCamelCase, or `Model`'s for an entity whose names are computed, so
/// that no two entities of a crate share one by default.
fn checking_trait(table_name: Option<&str>) -> Ident {
    let base: String = table_name
        .map(|table| {
            table
                .to_upper_camel_case()
                .chars()
                .filter(|c| c.is_ascii_alphanumeric() || *c == '_')
                .collect()
        })
        .unwrap_or_default();
    match base.chars().next() {
        Some(first) if first.is_ascii_alphabetic() => format_ident!("{base}Scopes"),
        Some(_) => format_ident!("Table{base}Scopes"),
        None => format_ident!("ModelScopes"),
    }
}

/// Whether an entity can be gated by personal-data choices.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum EntityGating {
    /// No `#[pgorm(gated)]` and no personal fields.
    None,
    /// Explicitly marked `#[pgorm(gated)]`.
    Explicit,
    /// Holds personal fields; gated if any category's activities declare an
    /// `opt_out` or `opt_in` gate (checked through `CategoriesGated`).
    FromCategories,
}

/// The name of the trait an entity's personal-data gate is checked through.
fn gating_trait(table_name: Option<&str>) -> Ident {
    let base: String = table_name
        .map(|table| {
            table
                .to_upper_camel_case()
                .chars()
                .filter(|c| c.is_ascii_alphanumeric() || *c == '_')
                .collect()
        })
        .unwrap_or_default();
    match base.chars().next() {
        Some(first) if first.is_ascii_alphabetic() => format_ident!("{base}Gated"),
        Some(_) => format_ident!("Table{base}Gated"),
        None => format_ident!("ModelGated"),
    }
}

/// `EntityScopes` and `ScopedIn` for the entity `Entity`, and for a scoped or
/// gated one the traits of its own its statements' contexts are checked
/// through, whose messages name the entity and its scopes or gate.
///
/// An unscoped, ungated entity's `ScopedIn` holds under every context, and is
/// marked `do_not_recommend` so that rustc does not offer it where a scoped or
/// gated one's is missing. `ScopedIn<Cx, InventoryContext>` checks scopes
/// alone, since inventory calls are not statements under an activity;
/// `ScopedIn<Cx, StatementContext>` (the default `ScopedIn<Cx>`) checks both
/// scopes and personal-data gating.
// [spec:pgorm:req:scope.compile+1]
// [spec:pgorm:def:scope.declare+1]
// [spec:pgorm:req:personal.gated]
pub(crate) fn expand_entity_scopes(
    scopes: &DeclaredScopes,
    table_name: Option<&str>,
    gating: EntityGating,
) -> TokenStream {
    let has_scopes = !(scopes.columns.is_empty() && scopes.written.is_empty());
    let gate_items = match gating {
        EntityGating::None => None,
        EntityGating::Explicit | EntityGating::FromCategories => {
            let gated_trait = gating_trait(table_name);
            let message = "`{E}` holds data whose processing a subject's choice gates, so a \
                           statement on it names the activity it runs for, which `{Self}` does \
                           not";
            let label = "`{E}` needs a context holding an activity";
            let note = "a statement on `{E}` starts from a `_for` form, given an activity or a \
                        `ScopeContext` with a `#[pgorm(activity)]` field: `{E}::find_for(&Activity)`";
            let doc = " The contexts the statements of this module's `Entity` are built under \
                       when its categories' activities gate processing.";
            let flag_ty = match gating {
                EntityGating::Explicit => quote!(pgorm::personal::Gated),
                EntityGating::FromCategories => {
                    quote!(<<Entity as pgorm::personal::EntityPersonal>::Categories as pgorm::personal::CategoriesGated>::IsGated)
                }
                EntityGating::None => unreachable!(),
            };
            let where_cats = match gating {
                EntityGating::FromCategories => {
                    quote!(<Entity as pgorm::personal::EntityPersonal>::Categories: pgorm::personal::CategoriesGated,)
                }
                _ => TokenStream::new(),
            };
            let def = quote! {
                #[doc = #doc]
                #[diagnostic::on_unimplemented(message = #message, label = #label, note = #note)]
                pub trait #gated_trait<E, G> {}

                #[automatically_derived]
                #[diagnostic::do_not_recommend]
                impl<Cx: ?Sized> #gated_trait<Entity, pgorm::personal::Ungated> for Cx {}

                #[automatically_derived]
                #[diagnostic::do_not_recommend]
                impl<Cx: ?Sized + pgorm::ScopeContext> #gated_trait<Entity, pgorm::personal::Gated> for Cx
                where
                    Cx::Activity: pgorm::personal::HasActivity,
                {}
            };
            Some((def, gated_trait, flag_ty, where_cats))
        }
    };

    if !has_scopes {
        let scoped_in = match gate_items {
            None => quote! {
                #[automatically_derived]
                #[diagnostic::do_not_recommend]
                impl<Cx: pgorm::ScopeContext + ?Sized, Mode> pgorm::ScopedIn<Cx, Mode> for Entity {}
            },
            Some((gate_def, gated_trait, flag_ty, where_cats)) => quote! {
                #gate_def

                #[automatically_derived]
                #[diagnostic::do_not_recommend]
                impl<Cx: pgorm::ScopeContext + ?Sized> pgorm::ScopedIn<Cx, pgorm::InventoryContext> for Entity {}

                #[automatically_derived]
                impl<Cx: ?Sized + pgorm::ScopeContext> pgorm::ScopedIn<Cx, pgorm::StatementContext> for Entity
                where
                    #where_cats
                    Cx: #gated_trait<Entity, #flag_ty>,
                {}
            },
        };
        return quote! {
            #[automatically_derived]
            impl pgorm::EntityScopes for Entity {}

            #scoped_in
        };
    }

    let mut types: Vec<&Type> = Vec::new();
    let mut labels: Vec<String> = Vec::new();
    for ty in scopes
        .columns
        .iter()
        .map(|(_, ty)| ty)
        .chain(scopes.written.iter())
    {
        let label = scope_label(ty);
        if !labels.contains(&label) {
            labels.push(label);
            types.push(ty);
        }
    }
    let names = labels.clone();
    let list = listed(&labels);
    let message = format!("`{{E}}` is scoped by {list}, which `{{Self}}` does not hold");
    let label = format!("`{{E}}` needs a context holding {list}");
    let note = "a statement on `{E}` uses a `_for` form, given a context holding its scopes \
                first: `{E}::find_for(&cx)`, `find_by_id_for`, `graph_for`, `delete_by_id_for`; \
                `Insert::one_for`, `many_for`, `add_for`, `add_many_for` (and `TryInsert`'s); \
                `Update::one_for`, `many_for`, `from_for`, `from_as_for`; \
                `Delete::one_for`, `many_for`, `using_for`, `using_as_for`; \
                `insert_for`, `update_for`, `delete_for`, `find_related_for`, `find_linked_for`; \
                `left_join_for`, `right_join_for`, `inner_join_for`, `reverse_join_for`, \
                `join_for`, `join_rev_for`, `join_as_for`, `join_as_rev_for`; \
                `change_kind_for`, `load_for`, and `Pipeline::from_for`";
    let checking = checking_trait(table_name);
    let column_conditions = scopes.columns.iter().map(|(variant, ty)| {
        let name = scope_label(ty);
        quote! { .column::<#ty, _>(#name, Column::#variant)? }
    });
    let written_conditions: Vec<TokenStream> = scopes
        .written
        .iter()
        .map(|ty| {
            let name = scope_label(ty);
            quote! { .written::<#ty>(#name)? }
        })
        .collect();
    let column_conditions: Vec<TokenStream> = column_conditions.collect();
    let column_fills = scopes.columns.iter().map(|(variant, ty)| {
        let name = scope_label(ty);
        quote! { .column::<#ty>(#name, Column::#variant)? }
    });
    let written_fills = scopes.written.iter().map(|ty| {
        let name = scope_label(ty);
        quote! { .written::<#ty>(#name)? }
    });
    let declared = scopes
        .columns
        .iter()
        .map(|(variant, ty)| {
            quote! {
                pgorm::TableScope::column::<#ty>(pgorm::StaticName::as_str(&Column::#variant))
            }
        })
        .chain(
            scopes
                .written
                .iter()
                .map(|ty| quote! { pgorm::TableScope::written::<#ty>() }),
        );
    let doc = format!(
        " The contexts the statements of this module's `Entity` are built under: those \
         holding {list}."
    );
    let scoped_in = match gate_items {
        None => quote! {
            #[automatically_derived]
            impl<Cx: ?Sized + pgorm::ScopeContext + #checking<Entity>, Mode> pgorm::ScopedIn<Cx, Mode> for Entity {}
        },
        Some((gate_def, gated_trait, flag_ty, where_cats)) => quote! {
            #gate_def

            #[automatically_derived]
            impl<Cx: ?Sized + pgorm::ScopeContext + #checking<Entity>> pgorm::ScopedIn<Cx, pgorm::InventoryContext> for Entity {}

            #[automatically_derived]
            impl<Cx: ?Sized + pgorm::ScopeContext + #checking<Entity>> pgorm::ScopedIn<Cx, pgorm::StatementContext> for Entity
            where
                #where_cats
                Cx: #gated_trait<Entity, #flag_ty>,
            {}
        },
    };
    quote! {
        #[doc = #doc]
        #[diagnostic::on_unimplemented(message = #message, label = #label, note = #note)]
        pub trait #checking<E> {}

        #[automatically_derived]
        #[diagnostic::do_not_recommend]
        impl<Cx: ?Sized #( + pgorm::Provides<#types> )*> #checking<Entity> for Cx {}

        #scoped_in

        #[automatically_derived]
        impl pgorm::EntityScopes for Entity {
            fn scopes() -> ::std::option::Option<pgorm::Scopes> {
                fn condition(
                    cx: &dyn pgorm::DynScopeContext,
                    table: pgorm::pgorm_query::Name,
                ) -> ::std::result::Result<
                    ::std::option::Option<pgorm::Condition>,
                    pgorm::ScopeError,
                > {
                    ::std::result::Result::Ok(
                        pgorm::ScopeConditions::<Entity>::new(cx, table)
                            #( #column_conditions )*
                            #( #written_conditions )*
                            .finish(),
                    )
                }
                fn piped<'brand>(
                    cx: &dyn pgorm::DynScopeContext,
                    qualifier: ::std::string::String,
                    binder: &mut pgorm::pipeline::Binder<'brand>,
                ) -> ::std::result::Result<
                    ::std::option::Option<pgorm::pipeline::Expr<'brand>>,
                    pgorm::ScopeError,
                > {
                    ::std::result::Result::Ok(
                        pgorm::pipeline::ScopeFilters::<Entity>::new(cx, qualifier, binder)
                            #( #column_conditions )*
                            #( #written_conditions )*
                            .finish(),
                    )
                }
                fn declared() -> ::std::vec::Vec<pgorm::TableScope> {
                    ::std::vec![#( #declared ),*]
                }
                ::std::option::Option::Some(pgorm::Scopes::new(
                    &[#( #names ),*],
                    condition,
                    piped,
                    declared,
                ))
            }

            fn fill_scopes(
                cx: &dyn pgorm::DynScopeContext,
                row: &mut <Self as pgorm::Entity>::ActiveModel,
            ) -> ::std::result::Result<(), pgorm::ScopeError>
            where
                Self: pgorm::Entity,
            {
                pgorm::ScopeFill::<Self>::new(cx, row)
                    #( #column_fills )*
                    #( #written_fills )*;
                ::std::result::Result::Ok(())
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scope_diagnostic_lists_every_for_form() -> Result<(), String> {
        struct Emitted {
            tokens: String,
        }

        fn produce() -> Emitted {
            let scopes = DeclaredScopes {
                columns: vec![(format_ident!("CompanyId"), syn::parse_quote!(CompanyId))],
                written: Vec::new(),
            };
            let tokens =
                expand_entity_scopes(&scopes, Some("note"), EntityGating::None).to_string();
            Emitted { tokens }
        }

        fn verify(Emitted { tokens }: Emitted) -> Result<(), String> {
            for form in [
                "find_for",
                "find_by_id_for",
                "graph_for",
                "delete_by_id_for",
                "Insert::one_for",
                "many_for",
                "add_for",
                "add_many_for",
                "Update::one_for",
                "from_for",
                "from_as_for",
                "Delete::one_for",
                "using_for",
                "using_as_for",
                "insert_for",
                "update_for",
                "delete_for",
                "find_related_for",
                "find_linked_for",
                "left_join_for",
                "right_join_for",
                "inner_join_for",
                "reverse_join_for",
                "join_for",
                "join_rev_for",
                "join_as_for",
                "join_as_rev_for",
                "change_kind_for",
                "load_for",
                "Pipeline::from_for",
            ] {
                if !tokens.contains(form) {
                    return Err(format!("missing `{form}` in diagnostic:\n{tokens}"));
                }
            }
            Ok(())
        }

        verify(produce())
    }
}
