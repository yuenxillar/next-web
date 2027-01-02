use std::path::PathBuf;

/// Paper size used for HTML to PDF rendering (in PDF points).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum HtmlPageSize {
    A3,
    A4,
    A5,
    Letter,
    Legal,
    Custom { width_pt: f32, height_pt: f32 },
}

impl Default for HtmlPageSize {
    fn default() -> Self {
        Self::A4
    }
}

impl HtmlPageSize {
    /// Paper dimensions `(width, height)` in portrait orientation, in PDF points.
    pub fn dimensions_pt(self) -> (f32, f32) {
        match self {
            Self::A3 => (841.89, 1190.55),
            Self::A4 => (595.28, 841.89),
            Self::A5 => (419.53, 595.28),
            Self::Letter => (612.0, 792.0),
            Self::Legal => (612.0, 1008.0),
            Self::Custom {
                width_pt,
                height_pt,
            } => (width_pt.max(1.0), height_pt.max(1.0)),
        }
    }

    pub(crate) fn from_keyword(keyword: &str) -> Option<Self> {
        match keyword.trim().to_ascii_lowercase().as_str() {
            "a3" => Some(Self::A3),
            "a4" => Some(Self::A4),
            "a5" => Some(Self::A5),
            "letter" => Some(Self::Letter),
            "legal" => Some(Self::Legal),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PageOrientation {
    #[default]
    Portrait,
    Landscape,
}

/// Page margins in PDF points.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Margins {
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
    pub left: f32,
}

impl Default for Margins {
    fn default() -> Self {
        Self::all(48.0)
    }
}

impl Margins {
    pub fn all(value: f32) -> Self {
        Self {
            top: value,
            right: value,
            bottom: value,
            left: value,
        }
    }

    pub fn new(top: f32, right: f32, bottom: f32, left: f32) -> Self {
        Self {
            top,
            right,
            bottom,
            left,
        }
    }
}

/// Header or footer rendered inside the page margins.
///
/// The content string supports the placeholders `{page}`, `{pages}` and `{title}`.
#[derive(Debug, Clone)]
pub struct HeaderFooter {
    pub content: String,
    pub font_size_pt: f32,
    pub color: (u8, u8, u8),
}

impl Default for HeaderFooter {
    fn default() -> Self {
        Self {
            content: String::new(),
            font_size_pt: 9.0,
            color: (102, 102, 102),
        }
    }
}

impl HeaderFooter {
    pub fn text(content: impl Into<String>) -> Self {
        Self {
            content: content.into(),
            ..Self::default()
        }
    }
}

/// Options controlling HTML to PDF conversion.
#[derive(Debug, Clone)]
pub struct HtmlToPdfOptions {
    /// Default paper size (`@page { size: ... }` can override it).
    pub page_size: HtmlPageSize,
    /// Default orientation (`@page` can override it).
    pub orientation: PageOrientation,
    /// Default margins in points (`@page` can override them).
    pub margins: Margins,
    /// Base directory used to resolve relative `src` / `href` paths.
    pub base_path: Option<PathBuf>,
    /// Font file used as the default font fallback.
    pub default_font: Option<PathBuf>,
    /// Extra font files registered under their internal family names.
    pub font_paths: Vec<PathBuf>,
    /// Root font size in CSS pixels used when CSS does not specify one.
    pub default_font_size_px: f32,
    /// Document title used for PDF metadata and the `{title}` placeholder.
    pub title: Option<String>,
    /// Optional page header.
    pub header: Option<HeaderFooter>,
    /// Optional page footer.
    pub footer: Option<HeaderFooter>,
}

impl Default for HtmlToPdfOptions {
    fn default() -> Self {
        Self {
            page_size: HtmlPageSize::A4,
            orientation: PageOrientation::Portrait,
            margins: Margins::default(),
            base_path: None,
            default_font: None,
            font_paths: Vec::new(),
            default_font_size_px: 16.0,
            title: None,
            header: None,
            footer: None,
        }
    }
}

impl HtmlToPdfOptions {
    pub fn with_page_size(mut self, page_size: HtmlPageSize) -> Self {
        self.page_size = page_size;
        self
    }

    pub fn with_orientation(mut self, orientation: PageOrientation) -> Self {
        self.orientation = orientation;
        self
    }

    pub fn with_margins(mut self, margins: Margins) -> Self {
        self.margins = margins;
        self
    }

    pub fn with_base_path(mut self, path: impl Into<PathBuf>) -> Self {
        self.base_path = Some(path.into());
        self
    }

    pub fn with_default_font(mut self, path: impl Into<PathBuf>) -> Self {
        self.default_font = Some(path.into());
        self
    }

    pub fn with_header(mut self, header: HeaderFooter) -> Self {
        self.header = Some(header);
        self
    }

    pub fn with_footer(mut self, footer: HeaderFooter) -> Self {
        self.footer = Some(footer);
        self
    }

    pub fn with_title(mut self, title: impl Into<String>) -> Self {
        self.title = Some(title.into());
        self
    }
}
