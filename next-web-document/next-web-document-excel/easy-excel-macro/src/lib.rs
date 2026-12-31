//! Derive macro for `easy-excel`'s row mapping.
//!
//! The attributes intentionally mirror Apache EasyExcel's annotations instead of `serde`:
//!
//! | Java EasyExcel | easy-excel |
//! |---|---|
//! | `@ExcelProperty("姓名")` | `#[excel_property("姓名")]` |
//! | `@ExcelProperty(value = {"基本信息", "姓名"}, index = 0, order = 1, format = "0.00")` | `#[excel_property(value = ["基本信息", "姓名"], index = 0, order = 1, format = "0.00")]` |
//! | `@ExcelIgnore` | `#[excel_ignore]` |
//! | `@ColumnWidth(20)` | `#[column_width(20)]` on the struct or a field |
//! | `@HeadRowHeight(20)` | `#[head_row_height(20)]` on the struct |
//! | `@ContentRowHeight(18)` | `#[content_row_height(18)]` on the struct |
//! | `@DateTimeFormat("yyyy-MM-dd")` | `#[date_time_format("yyyy-MM-dd")]` |
//! | `@NumberFormat("0.00")` | `#[number_format("0.00")]` |
//!
//! Every field is exported by default; a field without `#[excel_property]` uses its Rust field
//! name as the header. Use `#[excel_ignore]` to leave a field out of the sheet.

use proc_macro::TokenStream;
use proc_macro2::Span;
use quote::quote;
use syn::parse::{Parse, ParseStream};
use syn::punctuated::Punctuated;
use syn::{
    bracketed, parse_macro_input, parse_quote, Attribute, Data, DeriveInput, Fields, Ident, Lit,
    LitStr, Token, Type,
};

/// Derives `easy_excel::ExcelRow` for a struct with named fields.
#[proc_macro_derive(
    ExcelRow,
    attributes(
        excel_property,
        excel_ignore,
        column_width,
        head_row_height,
        content_row_height,
        date_time_format,
        number_format
    )
)]
pub fn derive_excel_row(input: TokenStream) -> TokenStream {
    let input = parse_macro_input!(input as DeriveInput);
    match expand_excel_row(input) {
        Ok(tokens) => tokens.into(),
        Err(error) => error.to_compile_error().into(),
    }
}

/// Parsed arguments of `#[excel_property(...)]`, mirroring `@ExcelProperty`.
#[derive(Default)]
struct PropertyArgs {
    headers: Vec<String>,
    index: Option<u32>,
    order: Option<i32>,
    format: Option<String>,
}

impl Parse for PropertyArgs {
    fn parse(input: ParseStream) -> syn::Result<Self> {
        let mut args = PropertyArgs::default();
        if input.is_empty() {
            return Ok(args);
        }

        // `@ExcelProperty("姓名")` / `#[excel_property("姓名")]`
        // `@ExcelProperty({"基本信息", "姓名"})` / `#[excel_property(["基本信息", "姓名"])]`
        if input.peek(LitStr) || input.peek(syn::token::Bracket) {
            args.headers = parse_header_list(input)?;
            if input.peek(Token![,]) {
                input.parse::<Token![,]>()?;
            }
        }

        // named arguments: `value = ...`, `index = ...`, `order = ...`, `format = ...`
        while !input.is_empty() {
            let key: Ident = input
                .parse()
                .map_err(|_| input.error("expected `value`, `index`, `order` or `format`"))?;
            let key_name = key.to_string();
            input
                .parse::<Token![=]>()
                .map_err(|_| syn::Error::new(key.span(), format!("expected `=` after `{key_name}`")))?;

            match key_name.as_str() {
                "value" => {
                    args.headers = parse_header_value(input).map_err(|e| {
                        syn::Error::new(key.span(), format!("invalid `value`: {e}"))
                    })?;
                }
                "index" => {
                    let lit: Lit = input.parse()?;
                    let value = lit_to_i64(&lit)?;
                    if value < 0 {
                        args.index = None;
                    } else {
                        args.index = Some(u32::try_from(value).map_err(|_| {
                            syn::Error::new_spanned(&lit, "`index` is too large")
                        })?);
                    }
                }
                "order" => {
                    let lit: Lit = input.parse()?;
                    let value = lit_to_i64(&lit)?;
                    args.order = Some(i32::try_from(value).map_err(|_| {
                        syn::Error::new_spanned(&lit, "`order` is out of range for i32")
                    })?);
                }
                "format" => {
                    let lit: LitStr = input.parse()?;
                    args.format = Some(lit.value());
                }
                other => {
                    return Err(syn::Error::new(
                        key.span(),
                        format!(
                            "unknown excel_property argument `{other}`; expected `value`, `index`, `order` or `format`"
                        ),
                    ));
                }
            }

            if input.peek(Token![,]) {
                input.parse::<Token![,]>()?;
            } else if !input.is_empty() {
                return Err(input.error("expected `,` between arguments"));
            }
        }

        Ok(args)
    }
}

fn parse_header_list(input: ParseStream) -> syn::Result<Vec<String>> {
    if input.peek(syn::token::Bracket) {
        let content;
        bracketed!(content in input);
        let values = Punctuated::<LitStr, Token![,]>::parse_terminated(&content)?;
        Ok(values.iter().map(LitStr::value).collect())
    } else {
        let value: LitStr = input.parse()?;
        Ok(vec![value.value()])
    }
}

fn parse_header_value(input: ParseStream) -> syn::Result<Vec<String>> {
    if input.peek(LitStr) || input.peek(syn::token::Bracket) {
        parse_header_list(input)
    } else {
        Err(input.error("expected a string literal or an array of string literals"))
    }
}

fn lit_to_i64(lit: &Lit) -> syn::Result<i64> {
    match lit {
        Lit::Int(value) => value.base10_parse::<i64>(),
        other => Err(syn::Error::new_spanned(
            other,
            "expected an integer literal",
        )),
    }
}

struct NumberLit(f64);

impl Parse for NumberLit {
    fn parse(input: ParseStream) -> syn::Result<Self> {
        let lit: Lit = input.parse()?;
        let value = match &lit {
            Lit::Int(value) => value.base10_parse::<f64>()?,
            Lit::Float(value) => value.base10_parse::<f64>()?,
            other => {
                return Err(syn::Error::new_spanned(
                    other,
                    "expected a number literal",
                ));
            }
        };
        Ok(NumberLit(value))
    }
}

fn attr_name(attr: &Attribute) -> Option<String> {
    attr.path().get_ident().map(|ident| ident.to_string())
}

fn attr_tokens(attr: &Attribute) -> syn::Result<proc_macro2::TokenStream> {
    match &attr.meta {
        syn::Meta::Path(_) => Ok(proc_macro2::TokenStream::new()),
        syn::Meta::List(list) => Ok(list.tokens.clone()),
        syn::Meta::NameValue(_) => Err(syn::Error::new_spanned(
            attr,
            "expected `#[name(...)]` attribute syntax",
        )),
    }
}

fn parse_number_attr(attr: &Attribute) -> syn::Result<f64> {
    let tokens = attr_tokens(attr)?;
    let number: NumberLit = syn::parse2(tokens)
        .map_err(|e| syn::Error::new_spanned(attr, format!("expected a number literal: {e}")))?;
    Ok(number.0)
}

fn parse_string_attr(attr: &Attribute) -> syn::Result<String> {
    let tokens = attr_tokens(attr)?;
    let lit: LitStr = syn::parse2(tokens)
        .map_err(|_| syn::Error::new_spanned(attr, "expected a string literal"))?;
    Ok(lit.value())
}

struct FieldInfo {
    ident: Ident,
    ty: Type,
    included: bool,
    headers: Vec<String>,
    index: Option<u32>,
    order: i32,
    format: Option<String>,
    width: Option<f64>,
}

fn expand_excel_row(input: DeriveInput) -> syn::Result<proc_macro2::TokenStream> {
    let struct_ident = input.ident.clone();

    let data = match &input.data {
        Data::Struct(data) => data,
        _ => {
            return Err(syn::Error::new_spanned(
                &struct_ident,
                "ExcelRow can only be derived for structs with named fields",
            ));
        }
    };

    let fields = match &data.fields {
        Fields::Named(fields) => &fields.named,
        _ => {
            return Err(syn::Error::new_spanned(
                &struct_ident,
                "ExcelRow can only be derived for structs with named fields",
            ));
        }
    };

    // Container level attributes: `@ColumnWidth`, `@HeadRowHeight`, `@ContentRowHeight`.
    let mut default_width: Option<f64> = None;
    let mut head_row_height: Option<f64> = None;
    let mut content_row_height: Option<f64> = None;

    for attr in &input.attrs {
        match attr_name(attr).as_deref() {
            Some("column_width") => default_width = Some(parse_number_attr(attr)?),
            Some("head_row_height") => head_row_height = Some(parse_number_attr(attr)?),
            Some("content_row_height") => content_row_height = Some(parse_number_attr(attr)?),
            _ => {}
        }
    }

    let mut field_infos: Vec<FieldInfo> = Vec::with_capacity(fields.len());

    for field in fields {
        let ident = field.ident.clone().expect("named fields always have idents");
        let ty = field.ty.clone();
        let field_name = ident.to_string().trim_start_matches("r#").to_owned();

        let mut ignored = false;
        let mut property: Option<PropertyArgs> = None;
        let mut date_time_format: Option<String> = None;
        let mut number_format: Option<String> = None;
        let mut field_width: Option<f64> = None;

        for attr in &field.attrs {
            match attr_name(attr).as_deref() {
                Some("excel_ignore") => ignored = true,
                Some("excel_property") => {
                    if property.is_some() {
                        return Err(syn::Error::new_spanned(
                            attr,
                            "duplicate `#[excel_property]` attribute on the same field",
                        ));
                    }
                    let tokens = attr_tokens(attr)?;
                    let parsed: PropertyArgs = syn::parse2(tokens)
                        .map_err(|e| syn::Error::new_spanned(attr, e))?;
                    property = Some(parsed);
                }
                Some("date_time_format") => date_time_format = Some(parse_string_attr(attr)?),
                Some("number_format") => number_format = Some(parse_string_attr(attr)?),
                Some("column_width") => field_width = Some(parse_number_attr(attr)?),
                _ => {}
            }
        }

        if ignored && property.is_some() {
            return Err(syn::Error::new_spanned(
                &ident,
                "a field cannot be both `#[excel_property]` and `#[excel_ignore]`",
            ));
        }

        // Every field is exported unless explicitly marked with `#[excel_ignore]`.
        let included = !ignored;

        if !included {
            field_infos.push(FieldInfo {
                ident,
                ty,
                included: false,
                headers: Vec::new(),
                index: None,
                order: i32::MAX,
                format: None,
                width: None,
            });
            continue;
        }

        let property = property.unwrap_or_default();
        let mut headers: Vec<String> = property
            .headers
            .into_iter()
            .filter(|header| !header.is_empty())
            .collect();
        if headers.is_empty() {
            headers.push(field_name);
        }

        let format = property.format.or(date_time_format).or(number_format);

        field_infos.push(FieldInfo {
            ident,
            ty,
            included: true,
            headers,
            index: property.index,
            order: property.order.unwrap_or(i32::MAX),
            format,
            width: field_width.or(default_width),
        });
    }

    // Bounds for generic structs (and trivially satisfied bounds for concrete field types).
    let mut generics = input.generics.clone();
    {
        let where_clause = generics.make_where_clause();
        for field in &field_infos {
            let ty = &field.ty;
            if field.included {
                where_clause
                    .predicates
                    .push(parse_quote!(#ty: ::easy_excel::IntoCellValue + ::easy_excel::FromCellValue));
            } else {
                where_clause
                    .predicates
                    .push(parse_quote!(#ty: ::core::default::Default));
            }
        }
    }
    let (impl_generics, ty_generics, where_clause) = generics.split_for_impl();

    let included_fields: Vec<&FieldInfo> = field_infos.iter().filter(|f| f.included).collect();
    let ignored_fields: Vec<&FieldInfo> = field_infos.iter().filter(|f| !f.included).collect();

    let column_defs = included_fields.iter().map(|field| {
        let header_lits: Vec<LitStr> = field
            .headers
            .iter()
            .map(|header| LitStr::new(header, Span::call_site()))
            .collect();
        let index = match field.index {
            Some(index) => quote!(::core::option::Option::Some(#index)),
            None => quote!(::core::option::Option::None),
        };
        let order = field.order;
        let format = match &field.format {
            Some(format) => {
                let lit = LitStr::new(format, Span::call_site());
                quote!(::core::option::Option::Some(::std::string::String::from(#lit)))
            }
            None => quote!(::core::option::Option::None),
        };
        let width = match field.width {
            Some(width) => quote!(::core::option::Option::Some(#width)),
            None => quote!(::core::option::Option::None),
        };
        quote! {
            ::easy_excel::ExcelColumn {
                headers: vec![#( ::std::string::String::from(#header_lits) ),*],
                index: #index,
                order: #order,
                format: #format,
                width: #width,
            }
        }
    });

    let to_row_fields = included_fields.iter().map(|field| {
        let ident = &field.ident;
        quote!(::easy_excel::IntoCellValue::into_cell_value(&self.#ident)?)
    });

    let to_row_owned_fields = included_fields.iter().map(|field| {
        let ident = &field.ident;
        let ty = &field.ty;
        quote!(<#ty as ::easy_excel::IntoCellValue>::into_cell_value_owned(self.#ident)?)
    });

    let from_row_fields = included_fields.iter().enumerate().map(|(index, field)| {
        let ident = &field.ident;
        quote! {
            #ident: ::easy_excel::FromCellValue::from_cell_value(
                cells.get(#index).unwrap_or(&::easy_excel::CellValue::Empty)
            )?
        }
    });

    // Owned variant: move each cell out of the buffer so `String` fields take the string buffer
    // instead of cloning it. The emptied buffer is handed back to the reader for reuse.
    let from_row_owned_fields = included_fields.iter().enumerate().map(|(index, field)| {
        let ident = &field.ident;
        let ty = &field.ty;
        quote! {
            #ident: <#ty as ::easy_excel::FromCellValue>::from_cell_value_owned(
                cells
                    .get_mut(#index)
                    .map(|cell| ::core::mem::replace(cell, ::easy_excel::CellValue::Empty))
                    .unwrap_or(::easy_excel::CellValue::Empty)
            )?
        }
    });

    let default_fields: Vec<_> = ignored_fields
        .iter()
        .map(|field| {
            let ident = &field.ident;
            quote!(#ident: ::core::default::Default::default())
        })
        .collect();

    let head_height_fn = match head_row_height {
        Some(height) => quote! {
            fn excel_head_row_height() -> ::core::option::Option<f64> {
                ::core::option::Option::Some(#height)
            }
        },
        None => quote! {},
    };

    let content_height_fn = match content_row_height {
        Some(height) => quote! {
            fn excel_content_row_height() -> ::core::option::Option<f64> {
                ::core::option::Option::Some(#height)
            }
        },
        None => quote! {},
    };

    let expanded = quote! {
        impl #impl_generics ::easy_excel::ExcelRow for #struct_ident #ty_generics #where_clause {
            fn excel_columns() -> ::core::option::Option<::std::vec::Vec<::easy_excel::ExcelColumn>> {
                ::core::option::Option::Some(vec![#( #column_defs ),*])
            }

            #head_height_fn
            #content_height_fn

            fn to_excel_row(
                &self,
            ) -> ::core::result::Result<::easy_excel::ExcelRowData, ::easy_excel::ExcelError> {
                let cells = vec![#( #to_row_fields ),*];
                ::core::result::Result::Ok(::easy_excel::ExcelRowData {
                    headers: ::core::option::Option::None,
                    cells,
                })
            }

            fn to_excel_row_owned(
                self,
            ) -> ::core::result::Result<::easy_excel::ExcelRowData, ::easy_excel::ExcelError> {
                let cells = vec![#( #to_row_owned_fields ),*];
                ::core::result::Result::Ok(::easy_excel::ExcelRowData {
                    headers: ::core::option::Option::None,
                    cells,
                })
            }

            fn from_excel_row(
                row: &::easy_excel::ExcelRowData,
            ) -> ::core::result::Result<Self, ::easy_excel::ExcelError> {
                let cells = row.cells.as_slice();
                ::core::result::Result::Ok(Self {
                    #( #from_row_fields, )*
                    #( #default_fields, )*
                })
            }

            #[allow(unused_mut)]
            fn from_excel_row_parts(
                _headers: ::core::option::Option<::std::sync::Arc<::std::vec::Vec<::std::string::String>>>,
                mut cells: ::std::vec::Vec<::easy_excel::CellValue>,
            ) -> ::core::result::Result<
                (Self, ::std::vec::Vec<::easy_excel::CellValue>),
                ::easy_excel::ExcelError,
            > {
                let row = Self {
                    #( #from_row_owned_fields, )*
                    #( #default_fields, )*
                };
                ::core::result::Result::Ok((row, cells))
            }
        }
    };

    Ok(expanded)
}
