//! HTML + CSS to PDF rendering engine (openhtmltopdf style).
//!
//! The pipeline mirrors a browser print flow:
//!
//! 1. [`style`] parses the HTML5 DOM, collects `<style>`/`<link>` stylesheets and
//!    inline styles, then computes cascaded/inherited styles per element.
//! 2. [`layout`] performs block/inline/table layout with CSS box metrics, font
//!    shaping (including CJK line breaking) and paginates the flow into pages.
//! 3. [`paint`] writes the display lists into a PDF with embedded subset TrueType
//!    fonts (searchable text via ToUnicode CMaps) and image XObjects.
//!
//! Supported CSS subset highlights: `@page` size/margins, `@media print`,
//! selectors (via `scraper`), box model (`width/height/max-width/margin/padding/
//! border`), backgrounds, typography (`font`, `line-height`, `text-align`,
//! `text-decoration`, `text-transform`, `white-space`), lists, basic tables
//! (`colspan`, repeating `thead`), images (local files / data URIs), explicit
//! page breaks and text headers/footers with `{page}`/`{pages}`/`{title}`.

pub mod color;
pub mod css;
pub mod fonts;
pub mod geometry;
pub mod image_store;
pub mod layout;
pub mod options;
pub mod paint;
pub mod style;
pub mod svg_inline;
pub mod ttf;

pub use options::{HeaderFooter, HtmlPageSize, HtmlToPdfOptions, Margins, PageOrientation};

use scraper::Html;

use crate::{
    PdfResult,
    html::{
        color::Color,
        css::StyleSheet,
        fonts::FontStore,
        image_store::ImageStore,
        layout::{DrawItem, PageCanvas, TextDraw},
        options::HeaderFooter as HeaderFooterOptions,
    },
};

/// Render an HTML document into a `lopdf::Document`.
pub fn render_html_to_document(
    html: &str,
    options: &HtmlToPdfOptions,
) -> PdfResult<lopdf::Document> {
    let document = Html::parse_document(html);
    let styled = style::compute_styles(&document, options);
    let geometry = geometry::resolve_page_geometry(options, &styled.stylesheet);

    let mut fonts = FontStore::new(options);
    // Fail early with a clear error when no usable font can be found.
    fonts.default_primary()?;
    for (family, path) in &styled.font_faces {
        fonts.register_font_file_as(path, family);
    }
    let mut images = ImageStore::new();

    let mut output =
        layout::layout_document(&document, &styled.styles, options, geometry, &mut fonts, &mut images);

    let title = options.title.clone().or(styled.title.clone());
    let page_count = output.pages.len();
    for (index, page) in output.pages.iter_mut().enumerate() {
        if let Some(header) = &options.header {
            draw_header_footer(
                page,
                header,
                HeaderFooterPosition::Header,
                &geometry,
                &mut fonts,
                index,
                page_count,
                title.as_deref(),
            );
        }
        if let Some(footer) = &options.footer {
            draw_header_footer(
                page,
                footer,
                HeaderFooterPosition::Footer,
                &geometry,
                &mut fonts,
                index,
                page_count,
                title.as_deref(),
            );
        }
        draw_page_margin_boxes(
            page,
            &styled.stylesheet,
            &geometry,
            &mut fonts,
            index,
            page_count,
        );
    }

    paint::build_pdf(
        &output,
        &fonts,
        &images,
        geometry.width_pt(),
        geometry.height_pt(),
        title.as_deref(),
    )
}

enum HeaderFooterPosition {
    Header,
    Footer,
}

#[allow(clippy::too_many_arguments)]
fn draw_header_footer(
    page: &mut PageCanvas,
    header: &HeaderFooterOptions,
    position: HeaderFooterPosition,
    geometry: &geometry::PageGeometry,
    fonts: &mut FontStore,
    page_index: usize,
    page_count: usize,
    title: Option<&str>,
) {
    let template = header.content.trim();
    if template.is_empty() {
        return;
    }
    let text = template
        .replace("{page}", &(page_index + 1).to_string())
        .replace("{pages}", &page_count.to_string())
        .replace("{title}", title.unwrap_or(""));
    if text.trim().is_empty() {
        return;
    }

    let Ok(primary) = fonts.default_primary() else {
        return;
    };
    let size_px = (header.font_size_pt * 96.0 / 72.0).max(1.0);
    let pieces = fonts.shape_text(primary, &text, size_px);
    let width: f32 = pieces.iter().map(|piece| piece.width_px).sum();
    if width <= 0.0 {
        return;
    }
    let x = ((geometry.width_px - width) / 2.0).max(0.0);
    let ascent = fonts.ascent_px(primary, size_px);
    let descent = fonts.descent_px(primary, size_px);
    let baseline = match position {
        HeaderFooterPosition::Header => {
            let center = geometry.margin_top_px / 2.0;
            center + (ascent - descent) / 2.0
        }
        HeaderFooterPosition::Footer => {
            let center = geometry.height_px - geometry.margin_bottom_px / 2.0;
            center + (ascent - descent) / 2.0
        }
    };
    page.items.push(layout::DrawItem::Text(layout::TextDraw {
        x,
        baseline,
        pieces,
        size_px,
        color: Color::rgb(header.color.0, header.color.1, header.color.2),
        underline: false,
        strike: false,
        shadows: Vec::new(),
    }));
}

// ---------------------------------------------------------------------------
// @page margin boxes (`@top-center { content: "Page " counter(page) }`)
// ---------------------------------------------------------------------------

struct MarginBoxSpec {
    content: String,
    font_size_pt: f32,
    color: Color,
    /// 0 = left, 1 = center, 2 = right; `None` derives from the box position.
    align: Option<u8>,
}

fn is_horizontal_margin_box(position: &str) -> bool {
    matches!(
        position,
        "top-left" | "top-center" | "top-right" | "bottom-left" | "bottom-center" | "bottom-right"
    )
}

fn draw_page_margin_boxes(
    page: &mut PageCanvas,
    stylesheet: &StyleSheet,
    geometry: &geometry::PageGeometry,
    fonts: &mut FontStore,
    page_index: usize,
    page_count: usize,
) {
    let mut boxes: Vec<(String, MarginBoxSpec)> = Vec::new();
    for rule in &stylesheet.page_rules {
        let applies = match rule.selector.as_deref() {
            None => true,
            Some("first") => page_index == 0,
            Some("right") => page_index % 2 == 0,
            Some("left") => page_index % 2 == 1,
            _ => false,
        };
        if !applies {
            continue;
        }
        for margin_box in &rule.margin_boxes {
            if !is_horizontal_margin_box(&margin_box.position) {
                continue;
            }
            let mut content: Option<String> = None;
            let mut font_size_pt = 9.0f32;
            let mut color = Color::rgb(102, 102, 102);
            let mut align: Option<u8> = None;
            for declaration in &margin_box.declarations {
                match declaration.property.as_str() {
                    "content" => {
                        let value = declaration.value.trim();
                        if value.eq_ignore_ascii_case("none") || value.eq_ignore_ascii_case("normal") {
                            content = Some(String::new());
                        } else {
                            content =
                                Some(eval_margin_content(value, page_index + 1, page_count));
                        }
                    }
                    "font-size" => {
                        if let Some(pt) = style::css_length_to_pt(&declaration.value, 9.0) {
                            font_size_pt = pt.clamp(1.0, 72.0);
                        }
                    }
                    "color" => {
                        if let Some(parsed) = parse_css_color(&declaration.value) {
                            color = parsed;
                        }
                    }
                    "text-align" => {
                        align = match declaration.value.trim().to_ascii_lowercase().as_str() {
                            "left" | "start" => Some(0),
                            "right" | "end" => Some(2),
                            "center" => Some(1),
                            _ => None,
                        };
                    }
                    _ => {}
                }
            }
            if let Some(content) = content {
                // Later rules (e.g. `@page :first`) override earlier ones.
                boxes.retain(|(position, _)| position != &margin_box.position);
                boxes.push((
                    margin_box.position.clone(),
                    MarginBoxSpec {
                        content,
                        font_size_pt,
                        color,
                        align,
                    },
                ));
            }
        }
    }
    for (position, spec) in boxes {
        draw_margin_box(page, &position, &spec, geometry, fonts);
    }
}

fn draw_margin_box(
    page: &mut PageCanvas,
    position: &str,
    spec: &MarginBoxSpec,
    geometry: &geometry::PageGeometry,
    fonts: &mut FontStore,
) {
    let text = spec.content.trim();
    if text.is_empty() {
        return;
    }
    let Ok(primary) = fonts.default_primary() else {
        return;
    };
    let size_px = (spec.font_size_pt * 96.0 / 72.0).max(1.0);
    let pieces = fonts.shape_text(primary, text, size_px);
    let width: f32 = pieces.iter().map(|piece| piece.width_px).sum();
    if width <= 0.0 {
        return;
    }
    let horizontal = spec.align.unwrap_or_else(|| {
        if position.ends_with("-left") {
            0
        } else if position.ends_with("-right") {
            2
        } else {
            1
        }
    });
    let x = match horizontal {
        0 => geometry.margin_left_px,
        2 => (geometry.width_px - geometry.margin_right_px - width).max(0.0),
        _ => ((geometry.width_px - width) / 2.0).max(0.0),
    };
    let ascent = fonts.ascent_px(primary, size_px);
    let descent = fonts.descent_px(primary, size_px);
    let center = if position.starts_with("bottom") {
        geometry.height_px - geometry.margin_bottom_px / 2.0
    } else {
        geometry.margin_top_px / 2.0
    };
    let baseline = center + (ascent - descent) / 2.0;
    page.items.push(DrawItem::Text(TextDraw {
        x,
        baseline,
        pieces,
        size_px,
        color: spec.color,
        underline: false,
        strike: false,
        shadows: Vec::new(),
    }));
}

/// Evaluate a `content` value: quoted strings and `counter(page)` /
/// `counter(pages)` concatenated in order.
fn eval_margin_content(value: &str, page_number: usize, page_count: usize) -> String {
    let bytes = value.as_bytes();
    let len = bytes.len();
    let mut out = String::new();
    let mut index = 0usize;
    while index < len {
        let byte = bytes[index];
        if byte == b'"' || byte == b'\'' {
            let quote = byte;
            index += 1;
            while index < len && bytes[index] != quote {
                if bytes[index] == b'\\' && index + 1 < len {
                    index += 1;
                }
                let ch = value[index..].chars().next().unwrap();
                out.push(ch);
                index += ch.len_utf8();
            }
            if index < len {
                index += 1;
            }
            continue;
        }
        let remaining = &value[index..];
        if remaining
            .get(..8)
            .map(|prefix| prefix.eq_ignore_ascii_case("counter("))
            .unwrap_or(false)
        {
            if let Some(close) = remaining.find(')') {
                let inner = remaining[8..close].trim().to_ascii_lowercase();
                if inner == "page" {
                    out.push_str(&page_number.to_string());
                } else if inner == "pages" {
                    out.push_str(&page_count.to_string());
                }
                index += close + 1;
                continue;
            }
        }
        let ch = remaining.chars().next().unwrap();
        index += ch.len_utf8();
    }
    out
}

fn parse_css_color(value: &str) -> Option<Color> {
    let lower = value.trim().to_ascii_lowercase();
    let named = match lower.as_str() {
        "black" => Some((0u8, 0u8, 0u8)),
        "white" => Some((255, 255, 255)),
        "gray" | "grey" => Some((128, 128, 128)),
        "red" => Some((255, 0, 0)),
        "blue" => Some((0, 0, 255)),
        "green" => Some((0, 128, 0)),
        _ => None,
    };
    if let Some((r, g, b)) = named {
        return Some(Color::rgb(r, g, b));
    }
    let hex = lower.strip_prefix('#')?;
    let parse = |part: &str| u8::from_str_radix(part, 16).ok();
    match hex.len() {
        6 => Some(Color::rgb(
            parse(&hex[0..2])?,
            parse(&hex[2..4])?,
            parse(&hex[4..6])?,
        )),
        3 => Some(Color::rgb(
            parse(&hex[0..1].repeat(2))?,
            parse(&hex[1..2].repeat(2))?,
            parse(&hex[2..3].repeat(2))?,
        )),
        _ => None,
    }
}
