//! Derive macro for `excel-document`'s row mapping.
//!
//! The attributes intentionally mirror Apache Fesod annotations instead of `serde`:
//!
//! | Java Fesod annotation | excel-document |
//! |---|---|
//! | `@ExcelProperty("Name")` | `#[excel_property("Name")]` |
//! | `@ExcelProperty(value = {"Basic Info", "Name"}, index = 0, order = 1, format = "0.00", converter = ..)` | `#[excel_property(value = ["Basic Info", "Name"], index = 0, order = 1, format = "0.00", converter = MyConverter)]` |
//! | `@ExcelIgnore` | `#[excel_ignore]` |
//! | `@ColumnWidth(20)` | `#[column_width(20)]` on the struct or a field |
//! | `@HeadRowHeight(20)` | `#[head_row_height(20)]` on the struct |
//! | `@ContentRowHeight(18)` | `#[content_row_height(18)]` on the struct |
//! | `@DateTimeFormat("yyyy-MM-dd")` | `#[date_time_format("yyyy-MM-dd")]` |
//! | `@NumberFormat("0.00")` | `#[number_format("0.00")]` |
//! | `@HeadStyle` / `@HeadFontStyle` | `#[head_style(font = "Arial", font_size = 12, bold, background = "#FFCC00", ...)]` / `#[head_font_style(bold, font = "Arial")]`, on the struct or a field |
//! | `@ContentStyle` / `@ContentFontStyle` | `#[content_style(...)]` / `#[content_font_style(...)]`, on the struct or a field |
//! | `@FreezePane(rowSplit = 1, colSplit = 0)` | `#[freeze_pane(row = 1, col = 0)]` |
//! | `@OnceAbsoluteMerge(...)` | `#[once_absolute_merge(first_row = 0, last_row = 1, first_col = 0, last_col = 2)]` |
//! | `@ContentLoopMerge(eachRow = 2, columnExtend = 1)` | `#[content_loop_merge(each_row = 2, column_extend = 1)]` on a field |
//!
//! Every field is exported by default; a field without `#[excel_property]` uses its Rust field
//! name as the header. Use `#[excel_ignore]` to leave a field out of the sheet.

use proc_macro::TokenStream;
use proc_macro2::{Literal, Span, TokenStream as TokenStream2};
use quote::quote;
use syn::parse::{Parse, ParseStream};
use syn::punctuated::Punctuated;
use syn::{
    bracketed, parse_macro_input, parse_quote, Attribute, Data, DeriveInput, Fields, Ident, Lit,
    LitStr, Path, Token, Type,
};

/// Derives `excel_document::ExcelRow` for a struct with named fields.
#[proc_macro_derive(
    ExcelRow,
    attributes(
        excel_property,
        excel_ignore,
        column_width,
        head_row_height,
        content_row_height,
        date_time_format,
        number_format,
        head_style,
        head_font_style,
        content_style,
        content_font_style,
        freeze_pane,
        once_absolute_merge,
        content_loop_merge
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
    converter: Option<Path>,
}

impl Parse for PropertyArgs {
    fn parse(input: ParseStream) -> syn::Result<Self> {
        let mut args = PropertyArgs::default();
        if input.is_empty() {
            return Ok(args);
        }

        // `@ExcelProperty("Name")` / `#[excel_property("Name")]`
        // `@ExcelProperty({"Basic Info", "Name"})` / `#[excel_property(["Basic Info", "Name"])]`
        if input.peek(LitStr) || input.peek(syn::token::Bracket) {
            args.headers = parse_header_list(input)?;
            if input.peek(Token![,]) {
                input.parse::<Token![,]>()?;
            }
        }

        // named arguments: `value = ...`, `index = ...`, `order = ...`, `format = ...`,
        // `converter = ...`
        while !input.is_empty() {
            let key: Ident = input.parse().map_err(|_| {
                input.error("expected `value`, `index`, `order`, `format` or `converter`")
            })?;
            let key_name = key.to_string();
            input.parse::<Token![=]>().map_err(|_| {
                syn::Error::new(key.span(), format!("expected `=` after `{key_name}`"))
            })?;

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
                "converter" => {
                    args.converter = Some(input.parse::<Path>()?);
                }
                other => {
                    return Err(syn::Error::new(
                        key.span(),
                        format!(
                            "unknown excel_property argument `{other}`; expected `value`, `index`, `order`, `format` or `converter`"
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

fn attr_tokens(attr: &Attribute) -> syn::Result<TokenStream2> {
    match &attr.meta {
        syn::Meta::Path(_) => Ok(TokenStream2::new()),
        syn::Meta::List(list) => Ok(list.tokens.clone()),
        syn::Meta::NameValue(_) => Err(syn::Error::new_spanned(
            attr,
            "expected `#[name(...)]` attribute syntax",
        )),
    }
}

fn parse_nested(
    attr: &Attribute,
    f: impl FnMut(syn::meta::ParseNestedMeta<'_>) -> syn::Result<()>,
) -> syn::Result<()> {
    let tokens = attr_tokens(attr)?;
    if tokens.is_empty() {
        return Ok(());
    }
    let parser = syn::meta::parser(f);
    syn::parse::Parser::parse2(parser, tokens)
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

fn parse_u32_value(meta: &syn::meta::ParseNestedMeta<'_>) -> syn::Result<u32> {
    let lit: Lit = meta.value()?.parse()?;
    let value = lit_to_i64(&lit)?;
    u32::try_from(value).map_err(|_| syn::Error::new_spanned(&lit, "expected a non-negative integer"))
}

fn parse_bool_value(meta: &syn::meta::ParseNestedMeta<'_>) -> syn::Result<bool> {
    if meta.input.peek(Token![=]) {
        let lit: syn::LitBool = meta.value()?.parse()?;
        Ok(lit.value())
    } else {
        Ok(true)
    }
}

fn parse_f64_value(meta: &syn::meta::ParseNestedMeta<'_>) -> syn::Result<f64> {
    let lit: Lit = meta.value()?.parse()?;
    match lit {
        Lit::Int(value) => value.base10_parse::<f64>(),
        Lit::Float(value) => value.base10_parse::<f64>(),
        other => Err(syn::Error::new_spanned(other, "expected a number")),
    }
}

fn parse_color(value: &str) -> syn::Result<u32> {
    let text = value.trim();
    if let Some(hex) = text.strip_prefix('#') {
        u32::from_str_radix(hex, 16)
            .map_err(|_| syn::Error::new(Span::call_site(), format!("invalid color `{value}`")))
    } else {
        match text.to_ascii_lowercase().as_str() {
            "black" => Ok(0x000000),
            "white" => Ok(0xFFFFFF),
            "red" => Ok(0xFF0000),
            "green" => Ok(0x008000),
            "blue" => Ok(0x0000FF),
            "yellow" => Ok(0xFFFF00),
            "orange" => Ok(0xFFA500),
            "gray" | "grey" => Ok(0x808080),
            _ => u32::from_str_radix(text, 16)
                .map_err(|_| syn::Error::new(Span::call_site(), format!("invalid color `{value}`"))),
        }
    }
}

fn parse_color_value(meta: &syn::meta::ParseNestedMeta<'_>) -> syn::Result<u32> {
    let lit: LitStr = meta.value()?.parse()?;
    parse_color(&lit.value())
}

fn parse_border_tokens(value: &str) -> syn::Result<TokenStream2> {
    let variant = match value.trim().to_ascii_lowercase().as_str() {
        "none" => "None",
        "thin" => "Thin",
        "medium" => "Medium",
        "dashed" => "Dashed",
        "dotted" => "Dotted",
        "thick" => "Thick",
        "double" => "Double",
        "hair" => "Hair",
        "medium_dashed" | "mediumdashed" => "MediumDashed",
        "dash_dot" | "dashdot" => "DashDot",
        "medium_dash_dot" | "mediumdashdot" => "MediumDashDot",
        "dash_dot_dot" | "dashdotdot" => "DashDotDot",
        "medium_dash_dot_dot" | "mediumdashdotdot" => "MediumDashDotDot",
        "slant_dash_dot" | "slantdashdot" => "SlantDashDot",
        other => {
            return Err(syn::Error::new(
                Span::call_site(),
                format!("unknown border style `{other}`"),
            ));
        }
    };
    let ident = Ident::new(variant, Span::call_site());
    Ok(quote!(::excel_document::BorderStyle::#ident))
}

fn parse_border_value(meta: &syn::meta::ParseNestedMeta<'_>) -> syn::Result<TokenStream2> {
    let lit: LitStr = meta.value()?.parse()?;
    parse_border_tokens(&lit.value())
}

fn parse_align_tokens(value: &str, vertical: bool) -> syn::Result<TokenStream2> {
    let normalized = value.trim().to_ascii_lowercase().replace('-', "_");
    let tokens = if vertical {
        let variant = match normalized.as_str() {
            "top" => "Top",
            "center" | "middle" => "Center",
            "bottom" => "Bottom",
            "justify" => "Justify",
            "distributed" => "Distributed",
            other => {
                return Err(syn::Error::new(
                    Span::call_site(),
                    format!("unknown vertical alignment `{other}`"),
                ));
            }
        };
        let ident = Ident::new(variant, Span::call_site());
        quote!(::excel_document::VerticalAlign::#ident)
    } else {
        let variant = match normalized.as_str() {
            "general" => "General",
            "left" => "Left",
            "center" => "Center",
            "right" => "Right",
            "fill" => "Fill",
            "justify" => "Justify",
            "center_across" | "centeracross" => "CenterAcross",
            "distributed" => "Distributed",
            other => {
                return Err(syn::Error::new(
                    Span::call_site(),
                    format!("unknown horizontal alignment `{other}`"),
                ));
            }
        };
        let ident = Ident::new(variant, Span::call_site());
        quote!(::excel_document::HorizontalAlign::#ident)
    };
    Ok(tokens)
}

fn parse_align_value(
    meta: &syn::meta::ParseNestedMeta<'_>,
    vertical: bool,
) -> syn::Result<TokenStream2> {
    let lit: LitStr = meta.value()?.parse()?;
    parse_align_tokens(&lit.value(), vertical)
}

#[derive(Default)]
struct StyleSpec {
    font_name: Option<String>,
    font_size: Option<f64>,
    bold: Option<bool>,
    italic: Option<bool>,
    underline: Option<bool>,
    font_color: Option<u32>,
    background_color: Option<u32>,
    border: Option<TokenStream2>,
    border_left: Option<TokenStream2>,
    border_right: Option<TokenStream2>,
    border_top: Option<TokenStream2>,
    border_bottom: Option<TokenStream2>,
    border_color: Option<u32>,
    horizontal_align: Option<TokenStream2>,
    vertical_align: Option<TokenStream2>,
    wrap_text: Option<bool>,
    shrink_to_fit: Option<bool>,
    rotation: Option<i16>,
    num_format: Option<String>,
}

fn parse_style_attr(attr: &Attribute) -> syn::Result<StyleSpec> {
    let mut spec = StyleSpec::default();
    parse_nested(attr, |meta| {
        let Some(key) = meta.path.get_ident().map(Ident::to_string) else {
            return Err(syn::Error::new_spanned(&meta.path, "unknown style option"));
        };
        match key.as_str() {
            "font" | "font_name" => {
                let lit: LitStr = meta.value()?.parse()?;
                spec.font_name = Some(lit.value());
            }
            "font_size" => spec.font_size = Some(parse_f64_value(&meta)?),
            "bold" => spec.bold = Some(parse_bool_value(&meta)?),
            "italic" => spec.italic = Some(parse_bool_value(&meta)?),
            "underline" => spec.underline = Some(parse_bool_value(&meta)?),
            "font_color" | "color" => spec.font_color = Some(parse_color_value(&meta)?),
            "background" | "background_color" | "bg_color" | "fill" => {
                spec.background_color = Some(parse_color_value(&meta)?);
            }
            "border" => spec.border = Some(parse_border_value(&meta)?),
            "border_left" => spec.border_left = Some(parse_border_value(&meta)?),
            "border_right" => spec.border_right = Some(parse_border_value(&meta)?),
            "border_top" => spec.border_top = Some(parse_border_value(&meta)?),
            "border_bottom" => spec.border_bottom = Some(parse_border_value(&meta)?),
            "border_color" => spec.border_color = Some(parse_color_value(&meta)?),
            "align" | "horizontal_align" => {
                spec.horizontal_align = Some(parse_align_value(&meta, false)?);
            }
            "vertical" | "vertical_align" => {
                spec.vertical_align = Some(parse_align_value(&meta, true)?);
            }
            "wrap" | "wrap_text" => spec.wrap_text = Some(parse_bool_value(&meta)?),
            "shrink" | "shrink_to_fit" => spec.shrink_to_fit = Some(parse_bool_value(&meta)?),
            "rotation" => {
                let lit: Lit = meta.value()?.parse()?;
                spec.rotation = Some(i16::try_from(lit_to_i64(&lit)?).map_err(|_| {
                    syn::Error::new_spanned(&lit, "`rotation` is out of range for i16")
                })?);
            }
            "num_format" | "format" => {
                let lit: LitStr = meta.value()?.parse()?;
                spec.num_format = Some(lit.value());
            }
            other => {
                return Err(syn::Error::new_spanned(
                    &meta.path,
                    format!("unknown style option `{other}`"),
                ));
            }
        }
        Ok(())
    })?;
    Ok(spec)
}

fn option_tokens<T>(value: Option<T>, f: impl FnOnce(T) -> TokenStream2) -> TokenStream2 {
    match value {
        Some(value) => {
            let inner = f(value);
            quote!(::core::option::Option::Some(#inner))
        }
        None => quote!(::core::option::Option::None),
    }
}

impl StyleSpec {
    fn merge(&mut self, other: StyleSpec) {
        if other.font_name.is_some() {
            self.font_name = other.font_name;
        }
        if other.font_size.is_some() {
            self.font_size = other.font_size;
        }
        if other.bold.is_some() {
            self.bold = other.bold;
        }
        if other.italic.is_some() {
            self.italic = other.italic;
        }
        if other.underline.is_some() {
            self.underline = other.underline;
        }
        if other.font_color.is_some() {
            self.font_color = other.font_color;
        }
        if other.background_color.is_some() {
            self.background_color = other.background_color;
        }
        if other.border.is_some() {
            self.border = other.border;
        }
        if other.border_left.is_some() {
            self.border_left = other.border_left;
        }
        if other.border_right.is_some() {
            self.border_right = other.border_right;
        }
        if other.border_top.is_some() {
            self.border_top = other.border_top;
        }
        if other.border_bottom.is_some() {
            self.border_bottom = other.border_bottom;
        }
        if other.border_color.is_some() {
            self.border_color = other.border_color;
        }
        if other.horizontal_align.is_some() {
            self.horizontal_align = other.horizontal_align;
        }
        if other.vertical_align.is_some() {
            self.vertical_align = other.vertical_align;
        }
        if other.wrap_text.is_some() {
            self.wrap_text = other.wrap_text;
        }
        if other.shrink_to_fit.is_some() {
            self.shrink_to_fit = other.shrink_to_fit;
        }
        if other.rotation.is_some() {
            self.rotation = other.rotation;
        }
        if other.num_format.is_some() {
            self.num_format = other.num_format;
        }
    }

    fn expand(&self) -> TokenStream2 {
        let font_name = option_tokens(self.font_name.as_ref(), |name| {
            let lit = LitStr::new(name, Span::call_site());
            quote!(::std::string::String::from(#lit))
        });
        let font_size = option_tokens(self.font_size, |size| quote!(#size));
        let bold = option_tokens(self.bold, |value| quote!(#value));
        let italic = option_tokens(self.italic, |value| quote!(#value));
        let underline = option_tokens(self.underline, |value| quote!(#value));
        let font_color = option_tokens(self.font_color, |color| {
            let lit = Literal::u32_unsuffixed(color);
            quote!(#lit)
        });
        let background_color = option_tokens(self.background_color, |color| {
            let lit = Literal::u32_unsuffixed(color);
            quote!(#lit)
        });
        let border = option_tokens(self.border.clone(), |tokens| tokens);
        let border_left = option_tokens(self.border_left.clone(), |tokens| tokens);
        let border_right = option_tokens(self.border_right.clone(), |tokens| tokens);
        let border_top = option_tokens(self.border_top.clone(), |tokens| tokens);
        let border_bottom = option_tokens(self.border_bottom.clone(), |tokens| tokens);
        let border_color = option_tokens(self.border_color, |color| {
            let lit = Literal::u32_unsuffixed(color);
            quote!(#lit)
        });
        let horizontal_align = option_tokens(self.horizontal_align.clone(), |tokens| tokens);
        let vertical_align = option_tokens(self.vertical_align.clone(), |tokens| tokens);
        let wrap_text = option_tokens(self.wrap_text, |value| quote!(#value));
        let shrink_to_fit = option_tokens(self.shrink_to_fit, |value| quote!(#value));
        let rotation = option_tokens(self.rotation, |value| quote!(#value));
        let num_format = option_tokens(self.num_format.as_ref(), |format| {
            let lit = LitStr::new(format, Span::call_site());
            quote!(::std::string::String::from(#lit))
        });

        quote! {
            ::excel_document::ExcelStyle {
                font_name: #font_name,
                font_size: #font_size,
                bold: #bold,
                italic: #italic,
                underline: #underline,
                font_color: #font_color,
                background_color: #background_color,
                border: #border,
                border_left: #border_left,
                border_right: #border_right,
                border_top: #border_top,
                border_bottom: #border_bottom,
                border_color: #border_color,
                horizontal_align: #horizontal_align,
                vertical_align: #vertical_align,
                wrap_text: #wrap_text,
                shrink_to_fit: #shrink_to_fit,
                rotation: #rotation,
                num_format: #num_format,
            }
        }
    }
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
    loop_merge: Option<(u32, u32)>,
    head_style: Option<StyleSpec>,
    content_style: Option<StyleSpec>,
    converter: Option<Path>,
}

fn expand_excel_row(input: DeriveInput) -> syn::Result<TokenStream2> {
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

    // Container level attributes.
    let mut default_width: Option<f64> = None;
    let mut head_row_height: Option<f64> = None;
    let mut content_row_height: Option<f64> = None;
    let mut head_style: Option<StyleSpec> = None;
    let mut content_style: Option<StyleSpec> = None;
    let mut freeze_pane: Option<(u32, u32)> = None;
    let mut merged_regions: Vec<(u32, u32, u32, u32)> = Vec::new();

    for attr in &input.attrs {
        match attr_name(attr).as_deref() {
            Some("column_width") => default_width = Some(parse_number_attr(attr)?),
            Some("head_row_height") => head_row_height = Some(parse_number_attr(attr)?),
            Some("content_row_height") => content_row_height = Some(parse_number_attr(attr)?),
            Some("head_style") | Some("head_font_style") => {
                let spec = parse_style_attr(attr)?;
                match &mut head_style {
                    Some(existing) => existing.merge(spec),
                    None => head_style = Some(spec),
                }
            }
            Some("content_style") | Some("content_font_style") => {
                let spec = parse_style_attr(attr)?;
                match &mut content_style {
                    Some(existing) => existing.merge(spec),
                    None => content_style = Some(spec),
                }
            }
            Some("freeze_pane") => {
                let mut row = 0u32;
                let mut col = 0u32;
                parse_nested(attr, |meta| {
                    match meta.path.get_ident().map(Ident::to_string).as_deref() {
                        Some("row") | Some("row_split") => row = parse_u32_value(&meta)?,
                        Some("col") | Some("col_split") => col = parse_u32_value(&meta)?,
                        _ => {
                            return Err(syn::Error::new_spanned(
                                &meta.path,
                                "expected `row` or `col`",
                            ));
                        }
                    }
                    Ok(())
                })?;
                freeze_pane = Some((row, col));
            }
            Some("once_absolute_merge") => {
                let mut first_row = 0u32;
                let mut last_row = 0u32;
                let mut first_col = 0u32;
                let mut last_col = 0u32;
                parse_nested(attr, |meta| {
                    match meta.path.get_ident().map(Ident::to_string).as_deref() {
                        Some("first_row") => first_row = parse_u32_value(&meta)?,
                        Some("last_row") => last_row = parse_u32_value(&meta)?,
                        Some("first_col") => first_col = parse_u32_value(&meta)?,
                        Some("last_col") => last_col = parse_u32_value(&meta)?,
                        _ => {
                            return Err(syn::Error::new_spanned(
                                &meta.path,
                                "expected `first_row`, `last_row`, `first_col` or `last_col`",
                            ));
                        }
                    }
                    Ok(())
                })?;
                merged_regions.push((first_row, last_row, first_col, last_col));
            }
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
        let mut loop_merge: Option<(u32, u32)> = None;
        let mut field_head_style: Option<StyleSpec> = None;
        let mut field_content_style: Option<StyleSpec> = None;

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
                Some("head_style") | Some("head_font_style") => {
                    let spec = parse_style_attr(attr)?;
                    match &mut field_head_style {
                        Some(existing) => existing.merge(spec),
                        None => field_head_style = Some(spec),
                    }
                }
                Some("content_style") | Some("content_font_style") => {
                    let spec = parse_style_attr(attr)?;
                    match &mut field_content_style {
                        Some(existing) => existing.merge(spec),
                        None => field_content_style = Some(spec),
                    }
                }
                Some("content_loop_merge") => {
                    let mut each_row: Option<u32> = None;
                    let mut column_extend: u32 = 0;
                    parse_nested(attr, |meta| {
                        match meta.path.get_ident().map(Ident::to_string).as_deref() {
                            Some("each_row") => each_row = Some(parse_u32_value(&meta)?),
                            Some("column_extend") | Some("col_extend") => {
                                column_extend = parse_u32_value(&meta)?;
                            }
                            _ => {
                                return Err(syn::Error::new_spanned(
                                    &meta.path,
                                    "expected `each_row` or `column_extend`",
                                ));
                            }
                        }
                        Ok(())
                    })?;
                    let each_row = each_row.ok_or_else(|| {
                        syn::Error::new_spanned(attr, "`content_loop_merge` requires `each_row`")
                    })?;
                    loop_merge = Some((each_row, column_extend));
                }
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
                loop_merge: None,
                head_style: None,
                content_style: None,
                converter: None,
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
            loop_merge,
            head_style: field_head_style,
            content_style: field_content_style,
            converter: property.converter,
        });
    }

    // Bounds for generic structs (and trivially satisfied bounds for concrete field types).
    let mut generics = input.generics.clone();
    {
        let where_clause = generics.make_where_clause();
        for field in &field_infos {
            let ty = &field.ty;
            if field.included {
                if field.converter.is_none() {
                    where_clause.predicates.push(parse_quote!(
                        #ty: ::excel_document::IntoCellValue + ::excel_document::FromCellValue
                    ));
                }
            } else {
                where_clause.predicates.push(parse_quote!(#ty: ::core::default::Default));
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
        let format = option_tokens(field.format.as_ref(), |format| {
            let lit = LitStr::new(format, Span::call_site());
            quote!(::std::string::String::from(#lit))
        });
        let width = option_tokens(field.width, |width| quote!(#width));
        let loop_merge = match field.loop_merge {
            Some((each_row, column_extend)) => {
                quote!(::core::option::Option::Some((#each_row, #column_extend)))
            }
            None => quote!(::core::option::Option::None),
        };
        let head_style = option_tokens(field.head_style.as_ref(), |spec| spec.expand());
        let content_style = option_tokens(field.content_style.as_ref(), |spec| spec.expand());
        quote! {
            ::excel_document::ExcelColumn {
                headers: vec![#( ::std::string::String::from(#header_lits) ),*],
                index: #index,
                order: #order,
                format: #format,
                width: #width,
                loop_merge: #loop_merge,
                head_style: #head_style,
                content_style: #content_style,
            }
        }
    });

    let to_row_fields = included_fields.iter().map(|field| {
        let ident = &field.ident;
        let ty = &field.ty;
        match &field.converter {
            Some(converter) => {
                quote!(<#converter as ::excel_document::ExcelConverter<#ty>>::to_cell(&self.#ident)?)
            }
            None => quote!(::excel_document::IntoCellValue::into_cell_value(&self.#ident)?),
        }
    });

    let to_row_owned_fields = included_fields.iter().map(|field| {
        let ident = &field.ident;
        let ty = &field.ty;
        match &field.converter {
            Some(converter) => {
                quote!(<#converter as ::excel_document::ExcelConverter<#ty>>::to_cell(&self.#ident)?)
            }
            None => {
                quote!(<#ty as ::excel_document::IntoCellValue>::into_cell_value_owned(self.#ident)?)
            }
        }
    });

    let from_row_fields = included_fields.iter().enumerate().map(|(index, field)| {
        let ident = &field.ident;
        let ty = &field.ty;
        match &field.converter {
            Some(converter) => quote! {
                #ident: <#converter as ::excel_document::ExcelConverter<#ty>>::from_cell(
                    cells.get(#index).unwrap_or(&::excel_document::CellValue::Empty)
                )?
            },
            None => quote! {
                #ident: ::excel_document::FromCellValue::from_cell_value(
                    cells.get(#index).unwrap_or(&::excel_document::CellValue::Empty)
                )?
            },
        }
    });

    // Owned variant: move each cell out of the buffer so `String` fields take the string buffer
    // instead of cloning it. The emptied buffer is handed back to the reader for reuse.
    let from_row_owned_fields = included_fields.iter().enumerate().map(|(index, field)| {
        let ident = &field.ident;
        let ty = &field.ty;
        match &field.converter {
            Some(converter) => quote! {
                #ident: <#converter as ::excel_document::ExcelConverter<#ty>>::from_cell_owned(
                    cells
                        .get_mut(#index)
                        .map(|cell| ::core::mem::replace(cell, ::excel_document::CellValue::Empty))
                        .unwrap_or(::excel_document::CellValue::Empty)
                )?
            },
            None => quote! {
                #ident: <#ty as ::excel_document::FromCellValue>::from_cell_value_owned(
                    cells
                        .get_mut(#index)
                        .map(|cell| ::core::mem::replace(cell, ::excel_document::CellValue::Empty))
                        .unwrap_or(::excel_document::CellValue::Empty)
                )?
            },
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
    let head_style_fn = match head_style.as_ref() {
        Some(style) => {
            let tokens = style.expand();
            quote! {
                fn excel_head_style() -> ::core::option::Option<::excel_document::ExcelStyle> {
                    ::core::option::Option::Some(#tokens)
                }
            }
        }
        None => quote! {},
    };
    let content_style_fn = match content_style.as_ref() {
        Some(style) => {
            let tokens = style.expand();
            quote! {
                fn excel_content_style() -> ::core::option::Option<::excel_document::ExcelStyle> {
                    ::core::option::Option::Some(#tokens)
                }
            }
        }
        None => quote! {},
    };
    let freeze_fn = match freeze_pane {
        Some((row, col)) => quote! {
            fn excel_freeze_pane() -> ::core::option::Option<(u32, u32)> {
                ::core::option::Option::Some((#row, #col))
            }
        },
        None => quote! {},
    };
    let merged_regions_fn = if merged_regions.is_empty() {
        quote! {}
    } else {
        let regions = merged_regions.iter().map(|(first_row, last_row, first_col, last_col)| {
            quote! {
                ::excel_document::MergeRegion::new(#first_row, #last_row, #first_col, #last_col)
            }
        });
        quote! {
            fn excel_merged_regions() -> ::std::vec::Vec<::excel_document::MergeRegion> {
                vec![#( #regions ),*]
            }
        }
    };

    let expanded = quote! {
        impl #impl_generics ::excel_document::ExcelRow for #struct_ident #ty_generics #where_clause {
            fn excel_columns() -> ::core::option::Option<::std::vec::Vec<::excel_document::ExcelColumn>> {
                ::core::option::Option::Some(vec![#( #column_defs ),*])
            }

            #head_height_fn
            #content_height_fn
            #head_style_fn
            #content_style_fn
            #freeze_fn
            #merged_regions_fn

            fn to_excel_row(
                &self,
            ) -> ::core::result::Result<::excel_document::ExcelRowData, ::excel_document::ExcelError> {
                let cells = vec![#( #to_row_fields ),*];
                ::core::result::Result::Ok(::excel_document::ExcelRowData {
                    headers: ::core::option::Option::None,
                    cells,
                })
            }

            fn to_excel_row_owned(
                self,
            ) -> ::core::result::Result<::excel_document::ExcelRowData, ::excel_document::ExcelError> {
                let cells = vec![#( #to_row_owned_fields ),*];
                ::core::result::Result::Ok(::excel_document::ExcelRowData {
                    headers: ::core::option::Option::None,
                    cells,
                })
            }

            fn from_excel_row(
                row: &::excel_document::ExcelRowData,
            ) -> ::core::result::Result<Self, ::excel_document::ExcelError> {
                let cells = row.cells.as_slice();
                ::core::result::Result::Ok(Self {
                    #( #from_row_fields, )*
                    #( #default_fields, )*
                })
            }

            #[allow(unused_mut)]
            fn from_excel_row_parts(
                _headers: ::core::option::Option<::std::sync::Arc<::std::vec::Vec<::std::string::String>>>,
                mut cells: ::std::vec::Vec<::excel_document::CellValue>,
            ) -> ::core::result::Result<
                (Self, ::std::vec::Vec<::excel_document::CellValue>),
                ::excel_document::ExcelError,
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
