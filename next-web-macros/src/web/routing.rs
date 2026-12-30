use from_attr::FromAttr;
use proc_macro::TokenStream;
use proc_macro2::{Span, TokenStream as TokenStream2, TokenTree};
use quote::{quote, ToTokens, TokenStreamExt};
use std::convert::TryFrom;
use syn::{parse_macro_input, spanned::Spanned, ItemFn, LitStr};
use syn::{parse_quote, Expr, FnArg, Ident, Item, ItemImpl, Lit, Meta, Type};

use crate::util::field_type::FieldType;
use crate::util::logic::Logic;

use super::attrs::request_mapping_attr::RequestMappingAttr;

pub fn with_method(method: Option<Method>, attr: TokenStream, input: TokenStream) -> TokenStream {
    let item = parse_macro_input!(input as Item);
    let result = match item {
        Item::Fn(item_fn) => impl_item_fn(method, item_fn, attr),
        Item::Impl(item_impl) => impl_item_impl(method, item_impl, attr),
        _ => {
            return syn::Error::new(item.span(), "Only supports functions and impacts")
                .to_compile_error()
                .into()
        }
    };
    result.unwrap_or_else(|e| e.to_compile_error()).into()
}

fn impl_item_fn(
    method: Option<Method>,
    mut item_fn: ItemFn,
    attr: TokenStream,
) -> Result<TokenStream2, syn::Error> {
    Logic::valid_method_handler(&item_fn)?;

    let RequestMappingAttr {
        method_,
        path,
        headers,
        consume,
        produce,
    } = parse_request_mapping_attr(attr.into())?;

    let headers = headers
        .into_iter()
        .filter(|header| !header.value().trim().is_empty())
        .enumerate()
        .map(|(index, header)| {
            let header = Ident::new(&header.value().trim(), Span::call_site());
            let var_name = Ident::new(&format!("__required_header_{}", index), Span::call_site());
            quote! {
                #var_name : ::next_web::extract::RequiredHeader<::next_web::header_names::#header>
            }
        });

    // Add the required parameters to the function's argument list
    Logic::add_args(&mut item_fn, headers);

    // Collect dependencies before generate_block rewrites FindSingleton parameters.
    let singleton_dependencies = item_fn
        .sig
        .inputs
        .iter()
        .filter_map(|arg| {
            let FnArg::Typed(pat_type) = arg else {
                return None;
            };
            let inner = find_singleton_inner_type(pat_type.ty.as_ref())?;
            let name_attr = pat_type
                .attrs
                .iter()
                .find(|attr| attr.path().is_ident("name"));
            let name = if let Some(attr) = name_attr {
                if let syn::Meta::NameValue(meta) = &attr.meta {
                    if let Expr::Lit(expr) = &meta.value {
                        if let Lit::Str(name) = &expr.lit {
                            quote!(#name.to_owned().into())
                        } else {
                            return None;
                        }
                    } else {
                        return None;
                    }
                } else {
                    let binding = find_singleton_binding(pat_type.pat.as_ref())?;
                    let name =
                        crate::util::name::field_name_to_singleton_name(&binding.to_string());
                    quote!(#name.to_owned().into())
                }
            } else {
                let default_name = default_singleton_name(inner);
                quote!(#default_name.into())
            };
            Some(quote! {
                __context.register_singleton_dependency(
                    ::next_web::singletons::factory::support::Key::new::<#inner>(
                        #name
                    )
                );
            })
        })
        .collect::<Vec<_>>();

    let block = match generate_block(&mut item_fn, consume, produce) {
        Ok(stream) => stream,
        Err(e) => return Err(e),
    };

    let method = match method {
        Some(method) => {
            // There should be mutual exclusion here
            if method_.is_some() {
                return Err(syn::Error::new_spanned(
                    method_,
                    "Method should not be added to parameters other than request_mapping",
                ));
            }
            method.to_ident()
        }
        None => {
            // RequestMapping
            if let Some(method) = method_ {
                match Method::from_litstr(&method) {
                    Ok(mehtod) => mehtod.to_ident(),
                    Err(e) => return Err(e),
                }
            } else {
                return Err(syn::Error::new_spanned(
                    path,
                    "`method` attribute is required when method parameter is not provided",
                ));
            }
        }
    };

    let doc_attributes: Vec<syn::Attribute> = item_fn
        .attrs
        .iter()
        .filter(|attr| attr.path().is_ident("doc"))
        .cloned()
        .collect();

    let vis = &item_fn.vis;
    let name = &item_fn.sig.ident;

    let has_open_api = item_fn
        .attrs
        .iter()
        .any(|attr| attr.path().is_ident("open_api"));
    let open_api_block = if has_open_api && cfg!(feature = "open-api") {
        quote! {
            if let Some(mut __open_api) =  __context.open_api.take() {
                __open_api = __open_api.routes( ::next_web::open_api::routes!(#name));
                __context.open_api.replace(__open_api);
            };
        }
    } else {
        quote! {}
    };

    let stream = quote! {
        #(#doc_attributes)*
        #[allow(non_camel_case_types)]
        #vis struct #name;

        impl ::next_web::autoregister::http_handler_autoregister::HttpHandlerAutoRegister for #name {
            fn register<'a>(& self,
                __router:           ::next_web::Router,
                __context:  &'a mut ::next_web::context::RouterContext
            ) -> ::next_web::Router {
                #(#singleton_dependencies)*
                #block

                #open_api_block

                __router.route(#path, ::next_web::routing::#method(#name))
            }
        }

        ::next_web::submit_http_handler!(#name);
    };

    // println!("token stream: {}", stream.to_string());

    Ok(stream)
}

fn find_singleton_inner_type(ty: &Type) -> Option<&Type> {
    let Type::Path(type_path) = ty else {
        return None;
    };
    let segment = type_path.path.segments.last()?;
    if segment.ident != "FindSingleton" {
        return None;
    }

    let syn::PathArguments::AngleBracketed(arguments) = &segment.arguments else {
        return None;
    };
    match arguments.args.first()? {
        syn::GenericArgument::Type(inner) => Some(inner),
        _ => None,
    }
}

fn find_singleton_binding(pattern: &syn::Pat) -> Option<Ident> {
    match pattern {
        syn::Pat::Ident(pattern) => Some(pattern.ident.clone()),
        syn::Pat::TupleStruct(pattern) => match pattern.elems.first()? {
            syn::Pat::Ident(pattern) => Some(pattern.ident.clone()),
            _ => None,
        },
        _ => None,
    }
}

fn default_singleton_name(inner: &Type) -> TokenStream2 {
    let uses_dynamic_target_name = match inner {
        Type::Path(type_path) => type_path
            .path
            .segments
            .last()
            .is_some_and(|segment| segment.ident == "Arc" || segment.ident == "Box"),
        _ => false,
    };

    if uses_dynamic_target_name {
        quote!(<#inner as ::next_web::context::DynSingleton>::default_singleton_name())
    } else {
        quote!(::next_web::singletons::util::SingletonUtil::default_singleton_name::<#inner>())
    }
}

fn impl_item_impl(
    method: Option<Method>,
    mut item_impl: ItemImpl,
    attr: TokenStream,
) -> Result<TokenStream2, syn::Error> {
    if let Some(method) = method {
        return Err(syn::Error::new(
            method.span(),
            format!(
                "`{}` cannot be added to an implementation block",
                method.to_string()
            ),
        ));
    }

    #[allow(unused_variables)]
    let RequestMappingAttr {
        method_,
        path,
        headers,
        consume,
        produce,
    } = parse_request_mapping_attr(attr.into())?;

    if let Some(method) = method_ {
        return Err(syn::Error::new(
            method.span(),
            "`method` attribute cannot be added to an implementation block",
        ));
    }

    if item_impl.trait_.is_some() {
        return Err(syn::Error::new(
            item_impl.span(),
            "Implementation block cannot have a trait",
        ));
    }

    let path = match path {
        Expr::Lit(expr_lit) => {
            if let Lit::Str(lit_str) = expr_lit.lit {
                lit_str
            } else {
                return Err(syn::Error::new(
                    expr_lit.span(),
                    "Path attribute must be a string literal",
                ));
            }
        }
        _ => {
            return Err(syn::Error::new_spanned(
                path,
                "Path attribute must be a string literal",
            ))
        }
    }
    .value();

    let mut indexs = Vec::new();

    for (index, item) in item_impl.items.iter_mut().enumerate() {
        let syn::ImplItem::Fn(impl_item_fn) = item else {
            continue;
        };

        if impl_item_fn.sig.asyncness.is_none() {
            continue;
        }

        let Some(attribute) = impl_item_fn.attrs.iter_mut().find(|attr| {
            Method::values()
                .iter()
                .any(|&method| attr.path().is_ident(method))
        }) else {
            continue;
        };

        let Meta::List(meta_list) = &mut attribute.meta else {
            continue;
        };

        let Ok(mut mapping) = parse_request_mapping_attr(meta_list.tokens.clone()) else {
            continue;
        };

        let Some(lit_str) = expr_as_str_lit(&mapping.path) else {
            continue;
        };

        let prefixed = LitStr::new(&format!("{}{}", path, lit_str.value()), lit_str.span());
        mapping.path = parse_quote!(#prefixed);
        meta_list.tokens = mapping_attr_tokens(&mapping);

        indexs.push(index);
    }

    indexs.reverse();

    let functions = indexs
        .iter()
        .map(|index| item_impl.items.remove(*index))
        .collect::<Vec<_>>();
    let stream = quote! {
        #item_impl

        #(#functions)*
    };

    // println!("token stream: {}", stream.to_string());

    Ok(stream.into())
}

/// Parses the arguments of a mapping attribute.
///
/// The path may be given by name or positionally as the first string literal,
/// which is a shorthand for `path = "..."`:
///
/// ```ignore
/// #[get_mapping("/userInfo")]
/// #[get_mapping("/userInfo", produce = "application/json")]
/// #[get_mapping(path = "/userInfo")]
/// ```
fn parse_request_mapping_attr(tokens: TokenStream2) -> Result<RequestMappingAttr, syn::Error> {
    let mut iter = tokens.clone().into_iter();
    if let Some(TokenTree::Literal(literal)) = iter.next() {
        let literal_tokens: TokenStream2 = TokenTree::Literal(literal).into();
        if let Ok(path) = syn::parse2::<LitStr>(literal_tokens) {
            let remaining = iter.collect::<Vec<_>>();
            let named_tokens: TokenStream2 = match remaining.first() {
                None => TokenStream2::new(),
                Some(TokenTree::Punct(punct)) if punct.as_char() == ',' => {
                    remaining.into_iter().skip(1).collect()
                }
                Some(other) => {
                    return Err(syn::Error::new(
                        other.span(),
                        "expected `,` after the path, for example `\"/path\", produce = \"...\"`",
                    ));
                }
            };

            let mut mapping = if named_tokens.is_empty() {
                RequestMappingAttr::default()
            } else {
                // `path` is required by the parser of the named form, so a
                // placeholder is supplied and replaced with the positional path
                // afterwards.
                RequestMappingAttr::from_tokens(quote!(path = "", #named_tokens))?
            };
            mapping.path = parse_quote!(#path);
            return Ok(mapping);
        }
    }

    RequestMappingAttr::from_tokens(tokens)
}

/// Returns the string literal of the path, when the path was written as one.
fn expr_as_str_lit(expr: &Expr) -> Option<&LitStr> {
    match expr {
        Expr::Lit(expr_lit) => match &expr_lit.lit {
            Lit::Str(lit_str) => Some(lit_str),
            _ => None,
        },
        _ => None,
    }
}

/// Writes the mapping attribute arguments in the named form, which is what the
/// mapping macro parses when it expands the attribute later.
fn mapping_attr_tokens(mapping: &RequestMappingAttr) -> TokenStream2 {
    let path = &mapping.path;
    let method = mapping
        .method_
        .as_ref()
        .map(|method| quote!(, method = #method));
    let headers = (!mapping.headers.is_empty()).then(|| {
        let headers = &mapping.headers;
        quote!(, headers = [#(#headers),*])
    });
    let consume = mapping
        .consume
        .as_ref()
        .map(|consume| quote!(, consume = #consume));
    let produce = mapping
        .produce
        .as_ref()
        .map(|produce| quote!(, produce = #produce));

    quote!(path = #path #method #headers #consume #produce)
}

fn generate_block(
    item: &mut ItemFn,
    consume: Option<LitStr>,
    produce: Option<LitStr>,
) -> Result<proc_macro2::TokenStream, syn::Error> {
    let mut variables = Vec::new();

    for (index, fn_arg) in item.sig.inputs.iter_mut().enumerate() {
        let FnArg::Typed(pat_type) = fn_arg else {
            continue;
        };
        let name_attr = pat_type
            .attrs
            .iter()
            .find(|attr| attr.path().is_ident("name"));
        let Some(inner) = find_singleton_inner_type(pat_type.ty.as_ref()).cloned() else {
            continue;
        };

        let state_binding = Ident::new(&format!("__my_service{index}"), Span::call_site());
        let (singleton_name, result_binding) = if let Some(attr) = name_attr {
            let binding = find_singleton_binding(pat_type.pat.as_ref()).ok_or_else(|| {
                syn::Error::new(
                    pat_type.pat.span(),
                    "The pattern must be an identifier or a tuple struct with one identifier",
                )
            })?;
            let explicit_name = match &attr.meta {
                syn::Meta::NameValue(meta) => match &meta.value {
                    Expr::Lit(expr) => match &expr.lit {
                        Lit::Str(name) => Some(name.clone()),
                        _ => {
                            return Err(syn::Error::new_spanned(
                                attr,
                                "name must be a string literal",
                            ))
                        }
                    },
                    _ => {
                        return Err(syn::Error::new_spanned(
                            attr,
                            "name must be a string literal",
                        ))
                    }
                },
                syn::Meta::Path(_) => None,
                _ => {
                    return Err(syn::Error::new_spanned(
                        attr,
                        "expected #[name] or #[name = \"...\"]",
                    ))
                }
            };
            let name = explicit_name.unwrap_or_else(|| {
                LitStr::new(
                    &crate::util::name::field_name_to_singleton_name(&binding.to_string()),
                    binding.span(),
                )
            });
            (quote!(#name.to_owned()), Some(binding))
        } else {
            let name = default_singleton_name(&inner);
            (quote!(#name), None)
        };
        let resolved = quote! {
            match ::next_web::extract::find_singleton::find::<#inner>(
                &#state_binding,
                #singleton_name,
            ).await {
                Some(value) => value,
                None => return (
                    ::next_web::http::StatusCode::INTERNAL_SERVER_ERROR,
                    "Internal Server Error",
                ).into_response(),
            }
        };

        if let Some(binding) = result_binding {
            variables.push(quote! {
                let #binding = #resolved;
            });
        } else {
            let mut pattern = pat_type.pat.as_ref().clone();
            if let syn::Pat::TupleStruct(tuple_pattern) = &mut pattern {
                if tuple_pattern
                    .path
                    .segments
                    .last()
                    .is_some_and(|segment| segment.ident == "FindSingleton")
                {
                    tuple_pattern.path = parse_quote!(::next_web::extract::FindSingleton);
                }
            }
            variables.push(quote! {
                let #pattern = ::next_web::extract::FindSingleton(#resolved);
            });
        }

        pat_type.ty = Box::new(parse_quote!(
            ::next_web::extract::Extension<::next_web::ApplicationState>
        ));
        pat_type.pat = Box::new(parse_quote!(
            ::next_web::extract::Extension(#state_binding)
        ));
        pat_type.attrs.retain(|attr| !attr.path().is_ident("name"));
    }

    let _return = item.block.stmts.iter().any(|stmt| match stmt {
        syn::Stmt::Expr(expr, _semi) => match expr {
            syn::Expr::Return(_) => true,
            _ => false,
        },
        _ => false,
    });

    let async_: proc_macro2::TokenStream = if _return {
        parse_quote!(async)
    } else {
        parse_quote!()
    };

    let await_: proc_macro2::TokenStream = if _return {
        parse_quote!(.await)
    } else {
        parse_quote!()
    };

    let modify_body = match produce {
        Some(produces) => quote! {
            resp.headers_mut()
            .insert(
                ::next_web::http::header::CONTENT_TYPE,
                ::next_web::http::HeaderValue::from_static(#produces))
            .unwrap();
        },
        None => quote! {},
    };

    let verify_content_type = match consume {
        Some(consumes) => {
            if !consumes.value().trim().is_empty() {
                // Add corresponding parameters to the function parameter list
                Logic::add_args(
                    item,
                    [
                        quote! {
                        ::next_web::extract::typed_header::TypedHeader(__verify_content_type) : ::next_web::extract::typed_header::TypedHeader<::next_web::core::headers::ContentType>
                    }].into_iter(),
                );

                quote! {
                    if !__verify_content_type.to_string().contains(#consumes) {
                        return (::next_web::http::StatusCode::UNSUPPORTED_MEDIA_TYPE, "Unsupported Media Type").into_response();
                    }
                }
            } else {
                quote! {}
            }
        }
        None => quote! {},
    };

    // Unified return type
    let unified_return_type = match syn::parse2::<syn::ReturnType>(
        quote! { -> impl ::next_web::response::IntoResponse},
    ) {
        Ok(return_type) => return_type,
        Err(error) => return Err(error),
    };

    let return_type = if let syn::ReturnType::Type(_, typ) = &item.sig.output {
        if FieldType::is_result(typ.as_ref()) {
            quote! {: #typ }
        } else {
            quote! {}
        }
    } else {
        quote! {}
    };

    item.sig.output = unified_return_type;

    let sig = &item.sig;
    let block = &item.block.stmts;
    let vis = &item.vis;

    let token_stream = quote! {
        #vis #sig
        {
            #verify_content_type

            #[allow(unused_imports)]
            use ::next_web::response::IntoResponse;

            let result #return_type  =
            #async_
            {
                #(#variables)*

                #(#block)*

            }
            #await_ ;

            let mut resp = result.into_response();

            #modify_body

            resp
        }
    };

    // println!("token_stream: \n{}", token_stream.to_string());

    Ok(token_stream.into())
}

macro_rules! standard_method_type {
    (
        $($variant:ident, $upper:ident, $lower:ident,)+
    ) => {
        #[doc(hidden)]
        #[derive(Debug, Clone, PartialEq, Eq, Hash)]
        pub enum Method {
            $(
                $variant,
            )+
        }

        impl Method {
            pub fn as_str(&self) -> &'static str {
                match self {
                    $(Self::$variant => stringify!($variant),)+
                }
            }

            pub fn as_lowercase_str(&self) -> &'static str {
                match self {
                    $(Self::$variant => stringify!($lower),)+
                }
            }

            fn to_string(&self) -> String {
                match self {
                    $(Self::$variant => format!("{}{}", stringify!($variant),"Mapping"),)+
                }
            }

            fn parse(method: &str) -> Result<Self, String> {
                match method {
                    $(stringify!($upper) => Ok(Self::$variant),)+
                    _ => Err(format!("HTTP method must be uppercase: `{}`", method)),
                }
            }

            /// post_mapping -> post
            /// request_mapping -> ???
            #[allow(unused)]
            pub fn parse_mapping(var: &str) -> Result<Self, String> {
                let mapping = match var.split_once("_").map(|(s, _)| s.trim_end()) {
                    Some(s) => s,
                    None => var,
                };
                match mapping {
                    $(stringify!($lower) => Ok(Self::$variant),)+
                    _ => Err(format!("HTTP method must be uppercase: `{}`", mapping)),
                }
            }

            pub fn values() -> Vec<&'static str> {
                vec![
                    "get_mapping", "post_mapping", "put_mapping", "delete_mapping", "patch_mapping", "request_mapping", "any_mapping"
                ]
            }

            #[allow(unused)]
            pub(crate) fn from_litstr(method: &LitStr) -> Result<Self, syn::Error> {
                let value = method.value();
                match () {
                    $(_ if value.eq_ignore_ascii_case(stringify!($lower)) => Ok(Self::$variant),)+
                    _ => Err(syn::Error::new(
                        method.span(),
                        format!("unknown HTTP method: {}", value),
                    )),
                }
            }
        }
    };
}

standard_method_type! {
    Get,       GET,     get,
    Post,      POST,    post,
    Put,       PUT,     put,
    Delete,    DELETE,  delete,
    Head,      HEAD,    head,
    Connect,   CONNECT, connect,
    Options,   OPTIONS, options,
    Trace,     TRACE,   trace,
    Patch,     PATCH,   patch,
    Any,       ANY,     any,
}

impl TryFrom<&syn::LitStr> for Method {
    type Error = syn::Error;

    fn try_from(value: &syn::LitStr) -> Result<Self, Self::Error> {
        Self::parse(value.value().as_str())
            .map_err(|message| syn::Error::new_spanned(value, message))
    }
}

impl Method {
    fn to_ident(&self) -> Ident {
        Ident::new(self.as_lowercase_str(), Span::call_site())
    }
}

impl ToTokens for Method {
    fn to_tokens(&self, stream: &mut TokenStream2) {
        let ident = Ident::new(self.as_str(), Span::call_site());
        stream.append(ident);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn path_of(tokens: TokenStream2) -> String {
        let mapping = parse_request_mapping_attr(tokens).expect("the mapping is parsed");
        mapping.path.to_token_stream().to_string()
    }

    #[test]
    fn parses_the_path_positionally() {
        assert_eq!(path_of(quote!("/userInfo")), r#""/userInfo""#);
    }

    #[test]
    fn parses_the_path_by_name() {
        assert_eq!(
            path_of(quote!(path = "/userInfo")),
            r#""/userInfo""#
        );
    }

    #[test]
    fn parses_named_arguments_after_a_positional_path() {
        let mapping = parse_request_mapping_attr(quote!(
            "/userInfo",
            produce = "application/json",
            headers = ["Authorization"]
        ))
        .expect("the mapping is parsed");

        assert_eq!(mapping.path.to_token_stream().to_string(), r#""/userInfo""#);
        assert_eq!(
            mapping.produce.map(|produce| produce.value()),
            Some("application/json".to_string())
        );
        assert_eq!(mapping.headers.len(), 1);
    }

    #[test]
    fn rejects_a_path_without_a_comma_before_the_named_arguments() {
        let error = parse_request_mapping_attr(quote!("/userInfo" produce = "application/json"))
            .err().expect("the mapping is rejected");

        assert!(
            error.to_string().contains("expected `,`"),
            "the error explains the missing comma: {error}"
        );
    }

    #[test]
    fn requires_the_path() {
        let error =
            parse_request_mapping_attr(quote!()).err().expect("the path is required");

        assert!(
            error.to_string().contains("path"),
            "the error names the missing path: {error}"
        );
    }
}
