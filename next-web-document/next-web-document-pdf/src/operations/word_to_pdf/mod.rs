//! DOCX to PDF conversion.
//!
//! With the `html` feature (default) the pipeline is DOCX -> semantic HTML ->
//! the built-in HTML/CSS paged-media engine, so output keeps searchable text,
//! vector tables and embedded images instead of rasterized pages.
//!
//! Without `html`, the legacy pipeline is used:
//! - [`docx`] parses `word/document.xml` into paragraphs, runs and page breaks.
//! - [`layout`] lays the blocks out with `rusttype` and rasterizes pages.
//! - [`render`] wraps the rasterized pages into a PDF document.

#[cfg(not(feature = "html"))]
mod docx;
#[cfg(feature = "html")]
mod docx_html;
#[cfg(not(feature = "html"))]
mod layout;
#[cfg(not(feature = "html"))]
mod render;

use std::{
    fs,
    path::{Path, PathBuf},
};

use lopdf::Document;

use crate::{PdfResult, error::pdf_error::PdfError};

#[cfg(not(feature = "html"))]
use rusttype::Font;

#[cfg(not(feature = "html"))]
pub(crate) use docx::{ParsedWordDocument, RunStyle, WordBlock, WordRun};
#[cfg(not(feature = "html"))]
pub(crate) use layout::layout_document_pages;
#[cfg(not(feature = "html"))]
pub(crate) use render::build_pdf_from_images;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum PdfPageSize {
    A4,
    Letter,
    Custom { width_pt: f32, height_pt: f32 },
}

impl Default for PdfPageSize {
    fn default() -> Self {
        Self::A4
    }
}

impl PdfPageSize {
    #[cfg(not(feature = "html"))]
    pub(crate) fn dimensions_pt(self) -> (f32, f32) {
        match self {
            Self::A4 => (595.0, 842.0),
            Self::Letter => (612.0, 792.0),
            Self::Custom {
                width_pt,
                height_pt,
            } => (width_pt.max(1.0), height_pt.max(1.0)),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WordInputFormat {
    Docx,
    Doc,
}

impl WordInputFormat {
    pub fn from_path(path: &Path) -> PdfResult<Self> {
        let ext = path
            .extension()
            .and_then(|value| value.to_str())
            .ok_or_else(|| {
                PdfError::UnsupportedWordFormat(
                    "missing file extension; only .docx is supported".to_string(),
                )
            })?;

        match ext.to_ascii_lowercase().as_str() {
            "docx" => Ok(Self::Docx),
            "doc" => Ok(Self::Doc),
            other => Err(PdfError::UnsupportedWordFormat(format!(
                "unsupported Word extension .{other}; only .docx is supported"
            ))),
        }
    }

    pub fn from_bytes(bytes: &[u8]) -> PdfResult<Self> {
        if bytes.starts_with(&[0x50, 0x4B, 0x03, 0x04]) {
            Ok(Self::Docx)
        } else if bytes.starts_with(&[0xD0, 0xCF, 0x11, 0xE0]) {
            Ok(Self::Doc)
        } else {
            Err(PdfError::WordParseFailed(
                "input bytes are not a recognizable .docx archive".to_string(),
            ))
        }
    }
}

#[derive(Debug, Clone)]
pub struct WordToPdfOptions {
    pub page_size: PdfPageSize,
    pub margin_pt: f32,
    pub default_font_path: Option<PathBuf>,
    pub font_size_pt: f32,
    pub line_height: f32,
}

impl Default for WordToPdfOptions {
    fn default() -> Self {
        Self {
            page_size: PdfPageSize::A4,
            margin_pt: 48.0,
            default_font_path: None,
            font_size_pt: 12.0,
            line_height: 1.35,
        }
    }
}

#[derive(Debug, Clone)]
pub struct WordToPdfOperation {
    source: WordSource,
    options: WordToPdfOptions,
}

#[derive(Debug, Clone)]
enum WordSource {
    Path(PathBuf),
    Bytes(Vec<u8>),
}

impl WordToPdfOperation {
    pub fn from_path<P: AsRef<Path>>(path: P, options: WordToPdfOptions) -> Self {
        Self {
            source: WordSource::Path(path.as_ref().to_path_buf()),
            options,
        }
    }

    pub fn from_bytes(bytes: &[u8], options: WordToPdfOptions) -> Self {
        Self {
            source: WordSource::Bytes(bytes.to_vec()),
            options,
        }
    }

    pub fn convert(self) -> PdfResult<Document> {
        let format = match &self.source {
            WordSource::Path(path) => WordInputFormat::from_path(path)?,
            WordSource::Bytes(bytes) => WordInputFormat::from_bytes(bytes)?,
        };

        if matches!(format, WordInputFormat::Doc) {
            return Err(PdfError::UnsupportedWordFormat(
                "legacy .doc input is not supported; use .docx".to_string(),
            ));
        }

        let bytes = match self.source {
            WordSource::Path(path) => fs::read(path)?,
            WordSource::Bytes(bytes) => bytes,
        };

        #[cfg(feature = "html")]
        {
            Self::convert_html(&bytes, &self.options)
        }

        #[cfg(not(feature = "html"))]
        {
            let font_path = self
                .options
                .default_font_path
                .clone()
                .or_else(find_system_font)
                .ok_or_else(|| {
                    PdfError::RuntimeDependencyMissing(
                        "no usable system font found; set WordToPdfOptions.default_font_path"
                            .to_string(),
                    )
                })?;

            let font_data = fs::read(&font_path)?;
            let font = Font::try_from_vec(font_data).ok_or_else(|| {
                PdfError::WordConversionFailed(format!(
                    "failed to parse font file: {}",
                    font_path.display()
                ))
            })?;

            let parsed = docx::parse_docx(&bytes, self.options.font_size_pt)?;
            let page_images = layout_document_pages(&parsed, &font, &self.options)?;
            build_pdf_from_images(&page_images, self.options.page_size)
        }
    }

    /// DOCX -> HTML -> built-in HTML/CSS engine (searchable text, vector output).
    #[cfg(feature = "html")]
    fn convert_html(bytes: &[u8], options: &WordToPdfOptions) -> PdfResult<Document> {
        use crate::html::{HeaderFooter, HtmlPageSize, HtmlToPdfOptions, Margins};

        let render = docx_html::docx_to_render(bytes, options)?;

        let mut html_options = HtmlToPdfOptions::default();
        html_options.page_size = match (render.page_width_pt, render.page_height_pt) {
            (Some(width), Some(height)) if width > 10.0 && height > 10.0 => HtmlPageSize::Custom {
                width_pt: width,
                height_pt: height,
            },
            _ => match options.page_size {
                PdfPageSize::A4 => HtmlPageSize::A4,
                PdfPageSize::Letter => HtmlPageSize::Letter,
                PdfPageSize::Custom {
                    width_pt,
                    height_pt,
                } => HtmlPageSize::Custom {
                    width_pt,
                    height_pt,
                },
            },
        };
        // The document's own section margins win over the option fallback.
        html_options.margins = match render.margins_pt {
            Some([top, right, bottom, left]) => Margins::new(top, right, bottom, left),
            None => Margins::all(options.margin_pt),
        };
        html_options.default_font = options.default_font_path.clone();
        html_options.title = render.title.clone();
        if let Some(text) = render.header_text.clone() {
            html_options.header = Some(HeaderFooter::text(text));
        }
        if let Some(text) = render.footer_text.clone() {
            html_options.footer = Some(HeaderFooter::text(text));
        }

        crate::html::render_html_to_document(&render.html, &html_options)
    }
}

#[cfg(not(feature = "html"))]
pub(crate) fn find_system_font() -> Option<PathBuf> {
    let candidates = [
        PathBuf::from(r"C:\Windows\Fonts\msyh.ttc"),
        PathBuf::from(r"C:\Windows\Fonts\msyh.ttf"),
        PathBuf::from(r"C:\Windows\Fonts\simhei.ttf"),
        PathBuf::from(r"C:\Windows\Fonts\arial.ttf"),
        PathBuf::from(r"C:\Windows\Fonts\calibri.ttf"),
        PathBuf::from("/System/Library/Fonts/Supplemental/Arial Unicode.ttf"),
        PathBuf::from("/System/Library/Fonts/Supplemental/Arial.ttf"),
        PathBuf::from("/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf"),
        PathBuf::from("/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc"),
    ];

    candidates.into_iter().find(|path| path.exists())
}
