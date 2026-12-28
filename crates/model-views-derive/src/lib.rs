//! Procedural macro for deriving view types from models.
//!
//! This crate provides the `#[derive(Views)]` macro that automatically generates
//! specialized view types for different access modes (Get, Create, Patch) from a
//! base model struct.
//!
//! # Overview
//!
//! The `Views` derive macro generates up to three view types for a model:
//!
//! - **`{Model}Get`**: A read-only view for retrieving data
//! - **`{Model}Create`**: A view for creating new instances
//! - **`{Model}Patch`**: A view for partial updates using the `Patch<T>` wrapper
//!
//! Each generated type only includes fields relevant to its access mode, based on
//! field-level attributes that specify visibility policies.
//!
//! # Field Policies
//!
//! Control field visibility in each view using these attributes:
//!
//! - `#[views(get = "policy")]`: Controls field visibility in the Get view
//!   - `"required"` (default): Field is always present
//!   - `"optional"`: Field is wrapped in `Option<T>`
//!   - `"forbidden"`: Field is excluded from this view
//!
//! - `#[views(create = "policy")]`: Controls field visibility in the Create view
//!   - `"required"` (default): Field must be provided
//!   - `"optional"`: Field is wrapped in `Option<T>`
//!   - `"forbidden"`: Field is excluded from this view
//!
//! - `#[views(patch = "policy")]`: Controls field visibility in the Patch view
//!   - `"required"` (default): Field is wrapped in `Patch<T>`
//!   - `"optional"`: Field is wrapped in `Patch<Option<T>>`
//!   - `"forbidden"`: Field is excluded from this view
//!
//! # Container Attributes
//!
//! - `#[views(crate = "path")]`: Override the path to the `model_views` crate
//! - `#[views(serde)]`: Automatically derive `Serialize`/`Deserialize` for generated types
//!
//! # Example
//!
//! ```rust
//! use model_views::Views;
//!
//! #[derive(Views)]
//! #[views(serde)]
//! struct User {
//!     #[views(get = "required", create = "forbidden", patch = "forbidden")]
//!     id: i64,
//!     
//!     #[views(get = "required", create = "required", patch = "required")]
//!     name: String,
//!     
//!     #[views(get = "optional", create = "optional", patch = "optional")]
//!     email: String,
//! }
//! ```
//!
//! This generates:
//! - `UserGet` with `id: i64`, `name: String`, `email: Option<String>`
//! - `UserCreate` with `name: String`, `email: Option<String>`
//! - `UserPatch` with `name: Patch<String>`, `email: Patch<Option<String>>`

// Triggered by code that darling's derives generate.
#![allow(clippy::needless_continue, clippy::option_if_let_else)]

use darling::{FromDeriveInput, FromField, FromMeta, util::Ignored};
use proc_macro::TokenStream;
use quote::{format_ident, quote};
use syn::{Attribute, DeriveInput, Meta, Token, Type, parse_macro_input, punctuated::Punctuated};

#[derive(FromDeriveInput)]
#[darling(attributes(views), supports(struct_named))]
struct ViewsInput {
    ident: syn::Ident,
    vis: syn::Visibility,
    generics: syn::Generics,
    data: darling::ast::Data<Ignored, ViewsField>,
    /// Path to base crate, e.g. "`model_views`"
    #[darling(default, rename = "crate")]
    crate_: Option<syn::Path>,
    /// Whether to derive serde traits for the generated types
    #[darling(default)]
    serde: bool,
}

#[derive(FromField)]
#[darling(attributes(views), forward_attrs(serde, doc))]
struct ViewsField {
    ident: Option<syn::Ident>,
    ty: Type,
    attrs: Vec<Attribute>,
    #[darling(default)]
    get: Policy,
    #[darling(default)]
    create: Policy,
    #[darling(default)]
    patch: Policy,
}

/// How a field appears in one view mode
#[derive(FromMeta, Clone, Copy, Default)]
enum Policy {
    #[default]
    Required,
    Optional,
    Forbidden,
}

/// Parses the comma-separated entries of a `#[serde(...)]` attribute.
fn serde_entries(attr: &Attribute) -> syn::Result<Punctuated<Meta, Token![,]>> {
    attr.parse_args_with(Punctuated::parse_terminated)
}

/// Whether one of the `#[serde(...)]` attributes has the given entry.
fn has_serde_entry(attrs: &[Attribute], name: &str) -> bool {
    attrs
        .iter()
        .filter(|a| a.path().is_ident("serde"))
        .filter_map(|a| serde_entries(a).ok())
        .flatten()
        .any(|m| m.path().is_ident(name))
}

/// Whether a type uses the given type parameter.
fn mentions(ty: proc_macro2::TokenStream, param: &syn::Ident) -> bool {
    ty.into_iter().any(|token| match token {
        proc_macro2::TokenTree::Ident(ident) => ident == *param,
        proc_macro2::TokenTree::Group(group) => mentions(group.stream(), param),
        _ => false,
    })
}

/// Whether a field uses a type parameter and does not bring its own serde bound.
fn needs_bound(field: &ViewsField, generics: &syn::Generics) -> bool {
    let ty = &field.ty;
    generics
        .type_params()
        .any(|p| mentions(quote!(#ty), &p.ident))
        && !has_serde_entry(&field.attrs, "bound")
}

/// Requires the views of the given field types to implement a serde trait, because serde
/// cannot infer bounds for `<T as View<_>>::Type`. This goes on the struct: with bounds on
/// the fields, serde would also require `T: Default` for `#[serde(default)]`.
fn serde_bound<'a>(
    types: impl Iterator<Item = &'a Type>,
    krate: &syn::Path,
    mode: &str,
    serde_trait: &str,
) -> Option<proc_macro2::TokenStream> {
    let mode = format_ident!("{mode}");
    let bounds: Vec<_> = types
        .map(|ty| {
            let view = quote!(<#ty as #krate::View<#krate::#mode>>::Type);
            format!("{view}: {serde_trait}")
        })
        .collect();
    let bounds = bounds.join(", ");
    (!bounds.is_empty()).then(|| quote!(#[serde(bound = #bounds)]))
}

/// Copies a model field's attributes. With `reset_default`, a plain `#[serde(default)]`
/// replaces the model's own default, which has the unwrapped type and would turn a
/// missing field into a value.
fn field_attrs(
    attrs: &[Attribute],
    with_serde: bool,
    reset_default: bool,
) -> proc_macro2::TokenStream {
    let mut out = proc_macro2::TokenStream::new();
    for attr in attrs {
        if !attr.path().is_ident("serde") {
            out.extend(quote!(#attr));
        } else if with_serde {
            match serde_entries(attr) {
                Ok(entries) if reset_default => {
                    let kept = entries.iter().filter(|m| !m.path().is_ident("default"));
                    out.extend(quote!(#[serde(#(#kept),*)]));
                }
                // On a parse error, serde itself reports the problem.
                _ => out.extend(quote!(#attr)),
            }
        }
    }
    if with_serde && reset_default {
        out.extend(quote!(#[serde(default)]));
    }
    out
}

/// Derives view types for different access modes from a model struct.
///
/// This procedural macro generates up to three specialized view types based on the
/// annotated model:
///
/// - `{Model}Get`: For read/retrieval operations
/// - `{Model}Create`: For creation operations
/// - `{Model}Patch`: For update/modification operations
///
/// # Generated Types
///
/// For a struct named `User`, the macro generates:
/// - `UserGet` with appropriate `Serialize` derives (if serde enabled)
/// - `UserCreate` with appropriate `Deserialize` derives (if serde enabled)
/// - `UserPatch` with `Default` and `Deserialize` derives (if serde enabled)
///
/// Each generated type implements `View<ViewMode{Get,Create,Patch}>` for the original type,
/// allowing generic code to work with different view modes.
///
/// # Container Attributes
///
/// The `#[views(...)]` attribute on the struct itself accepts:
///
/// - `crate = "path"`: Override the path to the `model_views` crate. Useful when
///   re-exporting or when the crate is available under a different name.
///   
///   ```rust,ignore
///   #[derive(Views)]
///   #[views(crate = "my_models::views")]
///   struct User { /* ... */ }
///   ```
///
/// - `serde` or `serde = true`: Automatically derive `Serialize` for Get views and
///   `Deserialize` for Create and Patch views, which also get `deny_unknown_fields`.
///   The generated code refers to `::serde`, so your crate must depend on `serde`
///   with its `derive` feature.
///   
///   ```rust,ignore
///   #[derive(Views)]
///   #[views(serde)]
///   struct User { /* ... */ }
///   ```
///
/// # Field Attributes
///
/// Each field can be independently configured for each view mode using `#[views(...)]`:
///
/// ## Get Mode (`get = "policy"`)
///
/// Controls how the field appears in the `{Model}Get` type:
/// - `"required"` (default): Field is always present with its view type
/// - `"optional"`: Field is wrapped in `Option<T>`
/// - `"forbidden"`: Field is excluded from the Get view
///
/// ## Create Mode (`create = "policy"`)
///
/// Controls how the field appears in the `{Model}Create` type:
/// - `"required"` (default): Field must be provided during creation
/// - `"optional"`: Field is wrapped in `Option<T>`, with serde's `default` attribute
///   when serde is enabled
/// - `"forbidden"`: Field is excluded from the Create view
///
/// ## Patch Mode (`patch = "policy"`)
///
/// Controls how the field appears in the `{Model}Patch` type:
/// - `"required"` (default): Field is wrapped in `Patch<T>`, allowing explicit ignore/update
/// - `"optional"`: Field is wrapped in `Patch<Option<T>>`
/// - `"forbidden"`: Field is excluded from the Patch view
///
/// # Examples
///
/// ## Basic Usage
///
/// ```rust
/// use model_views::Views;
///
/// #[derive(Views)]
/// struct Article {
///     // ID only appears in Get view (auto-generated, can't be set)
///     #[views(get = "required", create = "forbidden", patch = "forbidden")]
///     id: u64,
///     
///     // Title is required everywhere
///     #[views(get = "required", create = "required", patch = "required")]
///     title: String,
///     
///     // Published status can be patched
///     #[views(get = "required", create = "optional", patch = "required")]
///     published: bool,
/// }
/// ```
///
/// This generates:
/// - `ArticleGet { id: u64, title: String, published: bool }`
/// - `ArticleCreate { title: String, published: Option<bool> }`
/// - `ArticlePatch { title: Patch<String>, published: Patch<bool> }`
///
/// ## With Serde Support
///
/// ```rust
/// # use model_views::Views;
/// #[derive(Views)]
/// #[views(serde)]
/// struct User {
///     #[views(get = "required", create = "forbidden", patch = "forbidden")]
///     id: u64,
///     #[views(get = "required", create = "required", patch = "required")]
///     name: String,
/// }
/// ```
///
/// The generated types will have appropriate `Serialize`/`Deserialize` derives.
///
/// ## Generic Types
///
/// The macro supports generic parameters. A type parameter used in a field needs a
/// `View` bound for each mode the field appears in:
///
/// ```rust
/// # use model_views::{View, ViewModeCreate, ViewModeGet, ViewModePatch, Views};
/// #[derive(Views)]
/// struct Container<T: View<ViewModeGet> + View<ViewModeCreate> + View<ViewModePatch>> {
///     #[views(get = "required", create = "required", patch = "required")]
///     value: T,
/// }
/// ```
///
/// With `#[views(serde)]`, a view implements its serde trait if the views of its generic
/// fields do:
///
/// ```rust
/// # use model_views::{View, ViewModeCreate, ViewModeGet, ViewModePatch, Views};
/// #[derive(Views)]
/// #[views(serde)]
/// struct Page<T: View<ViewModeGet> + View<ViewModeCreate> + View<ViewModePatch>> {
///     total: u64,
///     items: Vec<T>,
/// }
/// ```
///
/// A `#[serde(bound(...))]` on the model or on a field replaces the generated bounds for
/// it. You need one if a required create field of a generic type has its own
/// `#[serde(default)]`, because the macro does not add a `Default` bound.
///
/// # Errors
///
/// The macro reports a compile error if:
/// - Applied to anything but a struct with named fields
/// - An unknown policy value is used (e.g., `get = "invalid"`)
/// - The `crate` attribute contains an invalid path
///
/// # Implementation Details
///
/// - View types only include fields that have at least one non-forbidden policy
/// - If all fields are forbidden for a view mode, that view type is still generated
///   (as an empty struct), unless the model is generic: an empty struct cannot use
///   the parameters
/// - Generated types preserve the original struct's visibility and generic parameters
/// - Non-`#[views(...)]` attributes from the original struct are copied to generated types
/// - Doc comments and `#[serde(...)]` attributes on fields are copied to the generated fields
/// - `#[serde(...)]` attributes are only copied when `#[views(serde)]` is enabled. Rust only
///   accepts them if the model itself also derives `Serialize` or `Deserialize`
/// - Optional create fields and all patch fields get a plain `#[serde(default)]`, replacing
///   the model's own `default`: a missing field means `None` or `Patch::Ignore`
#[proc_macro_derive(Views, attributes(views))]
pub fn derive_views(input: TokenStream) -> TokenStream {
    let input = parse_macro_input!(input as DeriveInput);
    match ViewsInput::from_derive_input(&input) {
        Ok(meta) => expand(&input.attrs, meta).into(),
        Err(e) => e.write_errors().into(),
    }
}

/// Generates the view types and their `View` impls.
fn expand(attrs: &[Attribute], meta: ViewsInput) -> proc_macro2::TokenStream {
    let ViewsInput {
        ident: name,
        vis,
        generics,
        data,
        crate_,
        serde: with_serde,
    } = meta;
    let krate = crate_.unwrap_or_else(|| syn::parse_quote!(model_views));
    let (impl_generics, ty_generics, where_clause) = generics.split_for_impl();

    let mut create_fields = Vec::new();
    let mut get_fields = Vec::new();
    let mut patch_fields = Vec::new();

    let fields = data.take_struct().expect("darling only accepts structs");
    for f in &fields.fields {
        let ident = &f.ident;
        let fty = &f.ty;
        let copied = field_attrs(&f.attrs, with_serde, false);
        let defaulted = field_attrs(&f.attrs, with_serde, true);

        let ty = quote!(<#fty as #krate::View<#krate::ViewModeGet>>::Type);
        match f.get {
            Policy::Required => get_fields.push(quote!(#copied pub #ident: #ty)),
            Policy::Optional => {
                get_fields.push(quote!(#copied pub #ident: ::core::option::Option<#ty>));
            }
            Policy::Forbidden => {}
        }

        let ty = quote!(<#fty as #krate::View<#krate::ViewModeCreate>>::Type);
        match f.create {
            Policy::Required => create_fields.push(quote!(#copied pub #ident: #ty)),
            Policy::Optional => {
                create_fields.push(quote!(#defaulted pub #ident: ::core::option::Option<#ty>));
            }
            Policy::Forbidden => {}
        }

        let ty = quote!(<#fty as #krate::View<#krate::ViewModePatch>>::Type);
        match f.patch {
            Policy::Required => {
                patch_fields.push(quote!(#defaulted pub #ident: #krate::Patch<#ty>));
            }
            Policy::Optional => patch_fields
                .push(quote!(#defaulted pub #ident: #krate::Patch<::core::option::Option<#ty>>)),
            Policy::Forbidden => {}
        }
    }

    let struct_attrs: Vec<_> = attrs
        .iter()
        .filter(|a| !a.path().is_ident("views") && (with_serde || !a.path().is_ident("serde")))
        .collect();

    let infer_bounds = with_serde && !has_serde_entry(attrs, "bound");
    let generic_fields: Vec<_> = fields
        .iter()
        .filter(|f| infer_bounds && needs_bound(f, &generics))
        .collect();
    let bound = |mode, policy: fn(&ViewsField) -> Policy, serde_trait| {
        let used = generic_fields
            .iter()
            .filter(|f| !matches!(policy(f), Policy::Forbidden));
        serde_bound(used.map(|f| &f.ty), &krate, mode, serde_trait)
    };
    let get_bound = bound("ViewModeGet", |f| f.get, "::serde::Serialize");
    let create_bound = bound("ViewModeCreate", |f| f.create, "::serde::Deserialize<'de>");
    let patch_bound = bound("ViewModePatch", |f| f.patch, "::serde::Deserialize<'de>");

    let serialize = with_serde.then(|| quote!(#[derive(::serde::Serialize)]));
    let deserialize = with_serde.then(|| {
        // serde rejects a duplicate `deny_unknown_fields`
        let already_denied = has_serde_entry(attrs, "deny_unknown_fields");
        let deny = (!already_denied).then(|| quote!(#[serde(deny_unknown_fields)]));
        quote!(#[derive(::serde::Deserialize)] #deny)
    });

    let view = |suffix: &str, derives, fields: &[proc_macro2::TokenStream]| {
        // An empty struct cannot use the model's generic parameters.
        if fields.is_empty() && !generics.params.is_empty() {
            return quote!();
        }
        let view_ident = format_ident!("{name}{suffix}");
        let mode = format_ident!("ViewMode{suffix}");
        quote! {
            #derives
            #(#struct_attrs)*
            #vis struct #view_ident #generics #where_clause {
                #(#fields,)*
            }

            impl #impl_generics #krate::View<#krate::#mode> for #name #ty_generics #where_clause {
                type Type = #view_ident #ty_generics;
            }
        }
    };

    let create = view("Create", quote!(#deserialize #create_bound), &create_fields);
    let get = view("Get", quote!(#serialize #get_bound), &get_fields);
    let patch = view(
        "Patch",
        quote!(#[derive(::core::default::Default)] #deserialize #patch_bound),
        &patch_fields,
    );
    quote!(#create #get #patch)
}
