use proc_macro2::{Span, TokenStream};
use quote::quote;
use syn::{
    parse::{Parse, ParseStream},
    spanned::Spanned,
    FnArg, ItemFn, LitStr, Pat, Result, Token,
};

/// How the values of an attribute combine, the way Shiro's `Logical` enum does.
///
/// Shiro's `@RequiresRoles` and `@RequiresPermissions` take
/// `logical = Logical.AND` or `logical = Logical.OR`, defaulting to `AND`: the
/// identity must hold every value, unless the annotation says that holding one
/// of them is enough.
pub(crate) enum Logical {
    /// Every value must be held. The default, as in Shiro.
    And,
    /// At least one value must be held.
    Or,
}

/// The arguments of a Shiro role or permission attribute.
pub(crate) struct Values {
    values: Vec<LitStr>,
    logical: Logical,
}

impl Parse for Values {
    fn parse(input: ParseStream<'_>) -> Result<Self> {
        let mut values = Vec::new();
        let mut logical = None;

        // The option may be written before, between or after the values, so the
        // loop takes one item at a time instead of parsing a punctuated list.
        while !input.is_empty() {
            if input.peek(syn::Ident) {
                let name: syn::Ident = input.parse()?;
                if name != "logical" {
                    return Err(syn::Error::new(
                        name.span(),
                        format!(
                            "unknown option `{name}`, expected `logical`; the values are string \
                             literals, such as \"admin\""
                        ),
                    ));
                }

                if logical.is_some() {
                    return Err(syn::Error::new(
                        name.span(),
                        "`logical` is given more than once",
                    ));
                }

                input.parse::<Token![=]>()?;
                logical = Some(parse_logical(input)?);
            } else {
                values.push(input.parse::<LitStr>()?);
            }

            if input.is_empty() {
                break;
            }

            input.parse::<Token![,]>()?;
        }

        Ok(Self {
            values,
            logical: logical.unwrap_or(Logical::And),
        })
    }
}

/// Parses the value of the `logical` option, written either as a string
/// (`"or"`) or as the path of the enum constant (`OR`).
fn parse_logical(input: ParseStream<'_>) -> Result<Logical> {
    let (written, span) = if input.peek(LitStr) {
        let literal: LitStr = input.parse()?;
        let span = literal.span();
        (literal.value(), span)
    } else if input.peek(syn::Ident) {
        let ident: syn::Ident = input.parse()?;
        let span = ident.span();
        (ident.to_string(), span)
    } else {
        return Err(input.error("expected `logical = \"and\"` or `logical = \"or\"`"));
    };

    match written.to_ascii_lowercase().as_str() {
        "and" => Ok(Logical::And),
        "or" => Ok(Logical::Or),
        _ => Err(syn::Error::new(
            span,
            format!("`logical` must be \"and\" or \"or\", not \"{written}\""),
        )),
    }
}

pub(crate) fn expand(
    attr: TokenStream,
    mut item_fn: ItemFn,
    check_all: syn::Ident,
    check_any: syn::Ident,
    requirement_name: &str,
) -> TokenStream {
    match expand_inner(attr, &mut item_fn, check_all, check_any, requirement_name) {
        Ok(expanded) => expanded,
        Err(error) => error.into_compile_error(),
    }
}

pub(crate) fn expand_inner(
    attr: TokenStream,
    item_fn: &mut ItemFn,
    check_all: syn::Ident,
    check_any: syn::Ident,
    requirement_name: &str,
) -> Result<TokenStream> {
    if item_fn.sig.asyncness.is_none() {
        return Err(syn::Error::new(
            item_fn.sig.span(),
            "Shiro authorization attributes can only be used on async functions",
        ));
    }

    let Values { values, logical } = syn::parse2(attr)?;
    if values.is_empty() {
        return Err(syn::Error::new(
            Span::call_site(),
            format!("at least one {requirement_name} is required"),
        ));
    }

    let subject = subject_binding_of(item_fn)?;

    let values = values.iter();
    let check = match logical {
        Logical::And => quote! {
            #subject.#check_all(&[#(#values),*]).await?;
        },
        Logical::Or => quote! {
            #subject.#check_any(&[#(#values),*]).await?;
        },
    };

    Ok(expand_body(item_fn, check))
}

/// Expands an attribute that takes no argument, such as the Shiro
/// `@RequiresAuthentication` attribute.
///
/// # Arguments
///
/// * `item_fn` - The function the attribute is applied to.
/// * `check_method` - The `Subject` method the function calls before its body.
pub(crate) fn expand_without_values(
    item_fn: ItemFn,
    check_method: syn::Ident,
) -> TokenStream {
    let expanded = (|| {
        if item_fn.sig.asyncness.is_none() {
            return Err(syn::Error::new(
                item_fn.sig.span(),
                "Shiro authorization attributes can only be used on async functions",
            ));
        }

        let subject = subject_binding_of(&item_fn)?;

        Ok(expand_body(
            &item_fn,
            quote! {
                #subject.#check_method().await?;
            },
        ))
    })();

    match expanded {
        Ok(expanded) => expanded,
        Err(error) => error.into_compile_error(),
    }
}

/// Returns the `subject` argument of the annotated function.
fn subject_binding_of(item_fn: &ItemFn) -> Result<syn::Ident> {
    let subject = item_fn
        .sig
        .inputs
        .iter()
        .find_map(|argument| match argument {
            FnArg::Typed(argument) => subject_binding(argument.pat.as_ref()),
            FnArg::Receiver(_) => None,
        });

    subject.ok_or_else(|| {
        syn::Error::new(
            item_fn.sig.inputs.span(),
            "the function must bind an argument named `subject` (for Axum, use `Extension(subject): Extension<Arc<dyn Subject>>`)",
        )
    })
}

/// Returns the function with the check of the attribute in front of its body.
fn expand_body(item_fn: &ItemFn, check: TokenStream) -> TokenStream {
    let signature = &item_fn.sig;
    let visibility = &item_fn.vis;
    let attributes = &item_fn.attrs;
    let body = &item_fn.block;

    quote! {
        #(#attributes)*
        #visibility #signature {
            #check
            #body
        }
    }
}

/// Finds the `subject` binding in ordinary parameters and extractor patterns
/// such as Axum's `Extension(subject): Extension<Arc<dyn Subject>>`.
fn subject_binding(pattern: &Pat) -> Option<syn::Ident> {
    match pattern {
        Pat::Ident(binding) if binding.ident == "subject" => Some(binding.ident.clone()),
        Pat::TupleStruct(tuple) => tuple.elems.iter().find_map(subject_binding),
        Pat::Tuple(tuple) => tuple.elems.iter().find_map(subject_binding),
        Pat::Paren(paren) => subject_binding(&paren.pat),
        Pat::Reference(reference) => subject_binding(&reference.pat),
        Pat::Type(typed) => subject_binding(&typed.pat),
        Pat::Struct(structure) => structure
            .fields
            .iter()
            .find_map(|field| subject_binding(&field.pat)),
        _ => None,
    }
}
