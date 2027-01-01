//! Rich cell wrapper (`WriteCellData`) mirroring Fesod's `WriteCellData` / `CommentData` /
//! `HyperlinkData` / `FormulaData` / `ImageData`.

use std::path::PathBuf;

use crate::error::ExcelError;
use crate::row::{CellValue, FromCellValue, IntoCellValue};

/// Hyperlink attached to a cell (`text` is the displayed text; defaults to the URL).
#[derive(Debug, Clone, PartialEq)]
pub struct HyperlinkData {
    pub url: String,
    pub text: Option<String>,
}

impl HyperlinkData {
    pub fn new(url: impl Into<String>) -> Self {
        Self {
            url: url.into(),
            text: None,
        }
    }

    pub fn with_text(url: impl Into<String>, text: impl Into<String>) -> Self {
        Self {
            url: url.into(),
            text: Some(text.into()),
        }
    }
}

/// Where image bytes come from.
#[derive(Debug, Clone, PartialEq)]
pub enum ImageSource {
    Path(PathBuf),
    Bytes(Vec<u8>),
}

/// Image anchored at a cell (PNG / JPG / GIF / BMP).
#[derive(Debug, Clone, PartialEq)]
pub struct ImageData {
    pub source: ImageSource,
    /// Display width in pixels (`None` keeps the image's native size).
    pub width: Option<u32>,
    /// Display height in pixels (`None` keeps the image's native size).
    pub height: Option<u32>,
}

impl ImageData {
    pub fn from_path(path: impl Into<PathBuf>) -> Self {
        Self {
            source: ImageSource::Path(path.into()),
            width: None,
            height: None,
        }
    }

    pub fn from_bytes(bytes: impl Into<Vec<u8>>) -> Self {
        Self {
            source: ImageSource::Bytes(bytes.into()),
            width: None,
            height: None,
        }
    }

    pub fn set_width(mut self, width: u32) -> Self {
        self.width = Some(width);
        self
    }

    pub fn set_height(mut self, height: u32) -> Self {
        self.height = Some(height);
        self
    }
}

/// A cell value with attachments (formula / hyperlink / note / image). Stored in
/// [`CellValue::Rich`].
#[derive(Debug, Clone, PartialEq)]
pub struct RichCell {
    /// Base value written into the cell (or the cached value of a formula).
    pub value: CellValue,
    /// Formula written instead of the base value (`"=SUM(A1:A2)"` or `"SUM(A1:A2)"`).
    pub formula: Option<String>,
    pub hyperlink: Option<HyperlinkData>,
    /// Excel note ("comment"); `None` when the cell has no note.
    pub note: Option<String>,
    pub image: Option<ImageData>,
}

/// Wrapper type for a cell with attachments, mirroring Fesod's `WriteCellData<T>`.
///
/// Use it as a field type:
///
/// ```ignore
/// #[derive(ExcelRow)]
/// struct Row {
///     #[excel_property("Name")]
///     name: WriteCellData<String>,
///     #[excel_property("Total")]
///     total: WriteCellData<f64>,
/// }
///
/// WriteCellData::new("Zhang San".to_owned()).set_note("Team lead")
/// WriteCellData::new(0.0_f64).set_formula("SUM(B2:B10)")
/// WriteCellData::hyperlink("https://example.com")
/// WriteCellData::image(ImageData::from_path("logo.png"))
/// ```
///
/// When reading, only the cell value is restored (`value` is `Some`, attachments are `None`).
#[derive(Debug, Clone, PartialEq)]
pub struct WriteCellData<T = CellValue> {
    pub value: Option<T>,
    pub formula: Option<String>,
    pub hyperlink: Option<HyperlinkData>,
    pub note: Option<String>,
    pub image: Option<ImageData>,
}

impl<T> Default for WriteCellData<T> {
    fn default() -> Self {
        Self {
            value: None,
            formula: None,
            hyperlink: None,
            note: None,
            image: None,
        }
    }
}

impl<T> WriteCellData<T> {
    pub fn new(value: T) -> Self {
        Self {
            value: Some(value),
            ..Self::default()
        }
    }

    /// A cell without a value (image only, or formula-only cell).
    pub fn empty() -> Self {
        Self::default()
    }

    /// A cell containing a formula, e.g. `WriteCellData::formula("=SUM(A1:A9)")`.
    pub fn formula(formula: impl Into<String>) -> Self {
        Self {
            value: None,
            formula: Some(formula.into()),
            ..Self::default()
        }
    }

    /// A cell containing a hyperlink; the displayed text defaults to the URL.
    pub fn hyperlink(url: impl Into<String>) -> Self {
        Self {
            value: None,
            hyperlink: Some(HyperlinkData::new(url)),
            ..Self::default()
        }
    }

    /// A hyperlink with custom displayed text.
    pub fn hyperlink_with_text(url: impl Into<String>, text: impl Into<String>) -> Self {
        Self {
            value: None,
            hyperlink: Some(HyperlinkData::with_text(url, text)),
            ..Self::default()
        }
    }

    /// An image anchored at the cell (no cell value).
    pub fn image(image: ImageData) -> Self {
        Self {
            value: None,
            image: Some(image),
            ..Self::default()
        }
    }

    pub fn set_value(mut self, value: T) -> Self {
        self.value = Some(value);
        self
    }

    pub fn set_formula(mut self, formula: impl Into<String>) -> Self {
        self.formula = Some(formula.into());
        self
    }

    pub fn set_hyperlink(mut self, url: impl Into<String>) -> Self {
        self.hyperlink = Some(HyperlinkData::new(url));
        self
    }

    pub fn set_hyperlink_with_text(
        mut self,
        url: impl Into<String>,
        text: impl Into<String>,
    ) -> Self {
        self.hyperlink = Some(HyperlinkData::with_text(url, text));
        self
    }

    pub fn set_hyperlink_data(mut self, hyperlink: HyperlinkData) -> Self {
        self.hyperlink = Some(hyperlink);
        self
    }

    /// Attach an Excel note ("comment") to the cell.
    pub fn set_note(mut self, note: impl Into<String>) -> Self {
        self.note = Some(note.into());
        self
    }

    /// Alias for [`WriteCellData::set_note`] matching Java naming.
    pub fn set_comment(self, note: impl Into<String>) -> Self {
        self.set_note(note)
    }

    pub fn set_image(mut self, image: ImageData) -> Self {
        self.image = Some(image);
        self
    }
}

impl<T> IntoCellValue for WriteCellData<T>
where
    T: IntoCellValue,
{
    fn into_cell_value(&self) -> Result<CellValue, ExcelError> {
        let base = match &self.value {
            Some(value) => value.into_cell_value()?,
            None => CellValue::Empty,
        };
        if self.formula.is_none()
            && self.hyperlink.is_none()
            && self.note.is_none()
            && self.image.is_none()
        {
            return Ok(base);
        }
        Ok(CellValue::Rich(Box::new(RichCell {
            value: base,
            formula: self.formula.clone(),
            hyperlink: self.hyperlink.clone(),
            note: self.note.clone(),
            image: self.image.clone(),
        })))
    }
}

impl<T> FromCellValue for WriteCellData<T>
where
    T: FromCellValue,
{
    fn from_cell_value(value: &CellValue) -> Result<Self, ExcelError> {
        Ok(Self {
            value: Some(T::from_cell_value(value)?),
            formula: value.formula().map(str::to_owned),
            ..Self::default()
        })
    }
}
