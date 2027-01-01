//! Cell styles, merges and other layout metadata shared by the derive macro and the writer.

use rust_xlsxwriter::{
    Color, Format, FormatAlign, FormatBorder, FormatPattern, FormatUnderline,
};

/// Border line style for one side of a cell.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BorderStyle {
    None,
    Thin,
    Medium,
    Dashed,
    Dotted,
    Thick,
    Double,
    Hair,
    MediumDashed,
    DashDot,
    MediumDashDot,
    DashDotDot,
    MediumDashDotDot,
    SlantDashDot,
}

impl BorderStyle {
    fn to_xlsxwriter(self) -> FormatBorder {
        match self {
            BorderStyle::None => FormatBorder::None,
            BorderStyle::Thin => FormatBorder::Thin,
            BorderStyle::Medium => FormatBorder::Medium,
            BorderStyle::Dashed => FormatBorder::Dashed,
            BorderStyle::Dotted => FormatBorder::Dotted,
            BorderStyle::Thick => FormatBorder::Thick,
            BorderStyle::Double => FormatBorder::Double,
            BorderStyle::Hair => FormatBorder::Hair,
            BorderStyle::MediumDashed => FormatBorder::MediumDashed,
            BorderStyle::DashDot => FormatBorder::DashDot,
            BorderStyle::MediumDashDot => FormatBorder::MediumDashDot,
            BorderStyle::DashDotDot => FormatBorder::DashDotDot,
            BorderStyle::MediumDashDotDot => FormatBorder::MediumDashDotDot,
            BorderStyle::SlantDashDot => FormatBorder::SlantDashDot,
        }
    }
}

/// Horizontal cell alignment.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HorizontalAlign {
    General,
    Left,
    Center,
    Right,
    Fill,
    Justify,
    CenterAcross,
    Distributed,
}

impl HorizontalAlign {
    fn to_xlsxwriter(self) -> FormatAlign {
        match self {
            HorizontalAlign::General => FormatAlign::General,
            HorizontalAlign::Left => FormatAlign::Left,
            HorizontalAlign::Center => FormatAlign::Center,
            HorizontalAlign::Right => FormatAlign::Right,
            HorizontalAlign::Fill => FormatAlign::Fill,
            HorizontalAlign::Justify => FormatAlign::Justify,
            HorizontalAlign::CenterAcross => FormatAlign::CenterAcross,
            HorizontalAlign::Distributed => FormatAlign::Distributed,
        }
    }
}

/// Vertical cell alignment.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VerticalAlign {
    Top,
    Center,
    Bottom,
    Justify,
    Distributed,
}

impl VerticalAlign {
    fn to_xlsxwriter(self) -> FormatAlign {
        match self {
            VerticalAlign::Top => FormatAlign::Top,
            VerticalAlign::Center => FormatAlign::VerticalCenter,
            VerticalAlign::Bottom => FormatAlign::Bottom,
            VerticalAlign::Justify => FormatAlign::VerticalJustify,
            VerticalAlign::Distributed => FormatAlign::VerticalDistributed,
        }
    }
}

/// Cell style used by `#[head_style(..)]` / `#[content_style(..)]` (and usable directly when
/// implementing [`crate::ExcelRow`] by hand).
///
/// Mirrors the Fesod / EasyExcel `HeadStyle`, `ContentStyle`, `HeadFontStyle` and
/// `ContentFontStyle` annotations in one struct: font, colors, borders, alignment, wrap and
/// number format. Colors are RGB values such as `0xFFCC00` (the macro accepts `"#FFCC00"`).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ExcelStyle {
    pub font_name: Option<String>,
    pub font_size: Option<f64>,
    pub bold: Option<bool>,
    pub italic: Option<bool>,
    pub underline: Option<bool>,
    /// Font color, RGB `0xRRGGBB`.
    pub font_color: Option<u32>,
    /// Cell background (fill) color, RGB `0xRRGGBB`.
    pub background_color: Option<u32>,
    pub border: Option<BorderStyle>,
    pub border_left: Option<BorderStyle>,
    pub border_right: Option<BorderStyle>,
    pub border_top: Option<BorderStyle>,
    pub border_bottom: Option<BorderStyle>,
    /// Color used for all borders that don't have a specific color.
    pub border_color: Option<u32>,
    pub horizontal_align: Option<HorizontalAlign>,
    pub vertical_align: Option<VerticalAlign>,
    pub wrap_text: Option<bool>,
    pub shrink_to_fit: Option<bool>,
    /// Text rotation in degrees (`-90..=90` or `255` for stacked text).
    pub rotation: Option<i16>,
    pub num_format: Option<String>,
}

impl ExcelStyle {
    pub fn new() -> Self {
        Self::default()
    }

    /// Merge `override_style` on top of `self`: every property set in the override wins, unset
    /// properties keep the base value.
    ///
    /// Used to combine a struct level style (`#[head_style]` / `#[content_style]` on the
    /// struct) with a field level style for one column.
    pub fn merged_with(&self, override_style: &ExcelStyle) -> ExcelStyle {
        ExcelStyle {
            font_name: override_style
                .font_name
                .clone()
                .or_else(|| self.font_name.clone()),
            font_size: override_style.font_size.or(self.font_size),
            bold: override_style.bold.or(self.bold),
            italic: override_style.italic.or(self.italic),
            underline: override_style.underline.or(self.underline),
            font_color: override_style.font_color.or(self.font_color),
            background_color: override_style.background_color.or(self.background_color),
            border: override_style.border.or(self.border),
            border_left: override_style.border_left.or(self.border_left),
            border_right: override_style.border_right.or(self.border_right),
            border_top: override_style.border_top.or(self.border_top),
            border_bottom: override_style.border_bottom.or(self.border_bottom),
            border_color: override_style.border_color.or(self.border_color),
            horizontal_align: override_style
                .horizontal_align
                .or(self.horizontal_align),
            vertical_align: override_style.vertical_align.or(self.vertical_align),
            wrap_text: override_style.wrap_text.or(self.wrap_text),
            shrink_to_fit: override_style.shrink_to_fit.or(self.shrink_to_fit),
            rotation: override_style.rotation.or(self.rotation),
            num_format: override_style
                .num_format
                .clone()
                .or_else(|| self.num_format.clone()),
        }
    }

    /// Build a `rust_xlsxwriter` format from this style. `num_format_override` (a column level
    /// `format` / `#[number_format]` / `#[date_time_format]`) wins over `self.num_format`.
    pub(crate) fn to_format(&self, num_format_override: Option<&str>) -> Format {
        let mut format = Format::new();

        if let Some(name) = &self.font_name {
            format = format.set_font_name(name);
        }
        if let Some(size) = self.font_size {
            format = format.set_font_size(size);
        }
        if self.bold == Some(true) {
            format = format.set_bold();
        }
        if self.italic == Some(true) {
            format = format.set_italic();
        }
        if self.underline == Some(true) {
            format = format.set_underline(FormatUnderline::Single);
        }
        if let Some(color) = self.font_color {
            format = format.set_font_color(Color::from(color));
        }
        if let Some(color) = self.background_color {
            format = format
                .set_background_color(Color::from(color))
                .set_pattern(FormatPattern::Solid);
        }

        let border_color = self.border_color.map(Color::from);
        if let Some(border) = self.border {
            format = format.set_border(border.to_xlsxwriter());
            if let Some(color) = border_color {
                format = format.set_border_color(color);
            }
        }
        if let Some(border) = self.border_left {
            format = format.set_border_left(border.to_xlsxwriter());
            if let Some(color) = border_color {
                format = format.set_border_left_color(color);
            }
        }
        if let Some(border) = self.border_right {
            format = format.set_border_right(border.to_xlsxwriter());
            if let Some(color) = border_color {
                format = format.set_border_right_color(color);
            }
        }
        if let Some(border) = self.border_top {
            format = format.set_border_top(border.to_xlsxwriter());
            if let Some(color) = border_color {
                format = format.set_border_top_color(color);
            }
        }
        if let Some(border) = self.border_bottom {
            format = format.set_border_bottom(border.to_xlsxwriter());
            if let Some(color) = border_color {
                format = format.set_border_bottom_color(color);
            }
        }
        if let Some(align) = self.horizontal_align {
            format = format.set_align(align.to_xlsxwriter());
        }
        if let Some(align) = self.vertical_align {
            format = format.set_align(align.to_xlsxwriter());
        }
        if self.wrap_text == Some(true) {
            format = format.set_text_wrap();
        }
        if self.shrink_to_fit == Some(true) {
            format = format.set_shrink();
        }
        if let Some(rotation) = self.rotation {
            format = format.set_rotation(rotation);
        }

        if let Some(num_format) = num_format_override.or(self.num_format.as_deref()) {
            format = format.set_num_format(num_format);
        }
        format
    }
}

/// A merged cell region (zero-based inclusive bounds).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MergeRegion {
    pub first_row: u32,
    pub last_row: u32,
    pub first_col: u32,
    pub last_col: u32,
}

impl MergeRegion {
    pub fn new(first_row: u32, last_row: u32, first_col: u32, last_col: u32) -> Self {
        Self {
            first_row,
            last_row,
            first_col,
            last_col,
        }
    }
}
