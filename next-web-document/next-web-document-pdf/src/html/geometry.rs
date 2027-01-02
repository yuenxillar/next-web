use crate::html::{
    css::{StyleSheet, split_whitespace_tokens},
    options::{HtmlPageSize, HtmlToPdfOptions, PageOrientation},
    style::{css_length_to_pt, parse_length_px},
};

/// Final page geometry in CSS pixels (96 dpi), origin at the top-left corner.
#[derive(Debug, Clone, Copy)]
pub struct PageGeometry {
    pub width_px: f32,
    pub height_px: f32,
    pub margin_top_px: f32,
    pub margin_right_px: f32,
    pub margin_bottom_px: f32,
    pub margin_left_px: f32,
}

impl PageGeometry {
    pub fn from_options(options: &HtmlToPdfOptions) -> Self {
        let (mut width_pt, mut height_pt) = options.page_size.dimensions_pt();
        if options.orientation == PageOrientation::Landscape {
            std::mem::swap(&mut width_pt, &mut height_pt);
        }
        Self {
            width_px: width_pt * 96.0 / 72.0,
            height_px: height_pt * 96.0 / 72.0,
            margin_top_px: options.margins.top * 96.0 / 72.0,
            margin_right_px: options.margins.right * 96.0 / 72.0,
            margin_bottom_px: options.margins.bottom * 96.0 / 72.0,
            margin_left_px: options.margins.left * 96.0 / 72.0,
        }
    }

    pub fn content_left_px(&self) -> f32 {
        self.margin_left_px
    }

    pub fn content_top_px(&self) -> f32 {
        self.margin_top_px
    }

    pub fn content_right_px(&self) -> f32 {
        (self.width_px - self.margin_right_px).max(self.margin_left_px)
    }

    pub fn content_bottom_px(&self) -> f32 {
        (self.height_px - self.margin_bottom_px).max(self.margin_top_px)
    }

    pub fn content_width_px(&self) -> f32 {
        (self.width_px - self.margin_left_px - self.margin_right_px).max(1.0)
    }

    pub fn width_pt(&self) -> f32 {
        self.width_px * 72.0 / 96.0
    }

    pub fn height_pt(&self) -> f32 {
        self.height_px * 72.0 / 96.0
    }
}

/// Resolve the page geometry, letting `@page` rules override the options.
pub fn resolve_page_geometry(options: &HtmlToPdfOptions, stylesheet: &StyleSheet) -> PageGeometry {
    let mut size = options.page_size;
    let mut orientation = options.orientation;
    let mut margins = options.margins;

    for rule in &stylesheet.page_rules {
        if rule.selector.is_some() {
            // `:first` / `:left` / `:right` rules only override margin boxes;
            // page geometry is taken from the default `@page` rule.
            continue;
        }
        for declaration in &rule.declarations {
            match declaration.property.as_str() {
                "size" => {
                    let (new_size, new_orientation) = parse_page_size(&declaration.value);
                    if let Some(new_size) = new_size {
                        size = new_size;
                        // A size keyword resets orientation unless explicitly stated.
                        orientation = new_orientation.unwrap_or(PageOrientation::Portrait);
                    } else if let Some(new_orientation) = new_orientation {
                        orientation = new_orientation;
                    }
                }
                "margin" => {
                    let edges: Vec<f32> = split_whitespace_tokens(&declaration.value)
                        .iter()
                        .filter_map(|token| css_length_to_pt(token, 16.0))
                        .collect();
                    if edges.len() == split_whitespace_tokens(&declaration.value).len()
                        && !edges.is_empty()
                    {
                        let (t, r, b, l) = match edges.len() {
                            1 => (edges[0], edges[0], edges[0], edges[0]),
                            2 => (edges[0], edges[1], edges[0], edges[1]),
                            3 => (edges[0], edges[1], edges[2], edges[1]),
                            4 => (edges[0], edges[1], edges[2], edges[3]),
                            _ => continue,
                        };
                        margins = crate::html::options::Margins::new(t, r, b, l);
                    }
                }
                "margin-top" | "margin-right" | "margin-bottom" | "margin-left" => {
                    if let Some(value) = css_length_to_pt(&declaration.value, 16.0) {
                        match declaration.property.as_str() {
                            "margin-top" => margins.top = value,
                            "margin-right" => margins.right = value,
                            "margin-bottom" => margins.bottom = value,
                            _ => margins.left = value,
                        }
                    }
                }
                _ => {}
            }
        }
    }

    let mut resolved = options.clone();
    resolved.page_size = size;
    resolved.orientation = orientation;
    resolved.margins = margins;
    PageGeometry::from_options(&resolved)
}

fn parse_page_size(value: &str) -> (Option<HtmlPageSize>, Option<PageOrientation>) {
    let tokens = split_whitespace_tokens(value);
    if tokens.is_empty() {
        return (None, None);
    }
    let mut orientation = None;
    let mut lengths: Vec<f32> = Vec::new();
    let mut keyword: Option<HtmlPageSize> = None;

    for token in &tokens {
        let lower = token.to_ascii_lowercase();
        match lower.as_str() {
            "landscape" => orientation = Some(PageOrientation::Landscape),
            "portrait" => orientation = Some(PageOrientation::Portrait),
            _ => {
                if let Some(size) = HtmlPageSize::from_keyword(&lower) {
                    keyword = Some(size);
                } else if let Some(value) = css_length_to_pt(token, 16.0) {
                    lengths.push(value);
                }
            }
        }
    }

    if let Some(size) = keyword {
        return (Some(size), orientation);
    }
    if lengths.len() == 2 {
        return (
            Some(HtmlPageSize::Custom {
                width_pt: lengths[0],
                height_pt: lengths[1],
            }),
            orientation,
        );
    }
    (None, orientation)
}

/// Parse a CSS length string (used by table/geometry helpers) into CSS pixels.
pub fn length_to_px(value: &str, em_base: f32) -> Option<f32> {
    parse_length_px(value, em_base, em_base)
}
