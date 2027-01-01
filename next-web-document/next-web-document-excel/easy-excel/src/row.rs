use std::collections::HashSet;
use std::fmt::Display;
use std::sync::Arc;

use crate::cell_data::RichCell;
use crate::date::{self, DateTimeKind};
use crate::error::ExcelError;
use crate::style::{ExcelStyle, MergeRegion};

/// A single spreadsheet cell value.
#[derive(Debug, Clone, PartialEq)]
pub enum CellValue {
    Empty,
    String(String),
    Number(f64),
    Bool(bool),
    /// Excel date/time cell: `serial` is the Excel 1900-system serial number and `kind` says
    /// whether it represents a date, a time or both (decided from the cell's number format).
    DateTime {
        serial: f64,
        kind: DateTimeKind,
    },
    /// A cell with attachments (formula / hyperlink / note / image), see [`crate::WriteCellData`].
    Rich(Box<RichCell>),
    /// A formula cell read from a workbook: `formula` is the formula text (normalized to start
    /// with `=`) and `value` is the cached result Excel stored alongside it.
    Formula {
        formula: String,
        value: Box<CellValue>,
    },
}

impl CellValue {
    pub fn is_empty(&self) -> bool {
        match self {
            CellValue::Empty => true,
            CellValue::Rich(rich) => rich.value.is_empty(),
            // A formula cell is content even when its cached result is blank.
            CellValue::Formula { .. } => false,
            _ => false,
        }
    }

    /// Underlying plain value of a cell (unwraps [`CellValue::Rich`] and formula wrappers).
    pub fn plain(&self) -> &CellValue {
        let mut current = self;
        loop {
            match current {
                CellValue::Rich(rich) => current = &rich.value,
                CellValue::Formula { value, .. } => current = value,
                _ => return current,
            }
        }
    }

    /// Formula text attached to the cell (`Some("=SUM(A1:A2)")`), if any.
    pub fn formula(&self) -> Option<&str> {
        match self {
            CellValue::Formula { formula, .. } => Some(formula.as_str()),
            CellValue::Rich(rich) => rich.formula.as_deref(),
            _ => None,
        }
    }

    /// Cached result of a formula cell (or the cell value itself when it is not a formula).
    pub fn cached(&self) -> &CellValue {
        self.plain()
    }
}

impl From<&str> for CellValue {
    fn from(value: &str) -> Self {
        CellValue::String(value.to_owned())
    }
}

impl From<String> for CellValue {
    fn from(value: String) -> Self {
        CellValue::String(value)
    }
}

impl From<bool> for CellValue {
    fn from(value: bool) -> Self {
        CellValue::Bool(value)
    }
}

macro_rules! impl_cell_from_number {
    ($($ty:ty),* $(,)?) => {
        $(
            impl From<$ty> for CellValue {
                fn from(value: $ty) -> Self {
                    CellValue::Number(value as f64)
                }
            }
        )*
    };
}

impl_cell_from_number!(i8, i16, i32, i64, isize, u8, u16, u32, u64, usize, f32, f64);

impl<T: Into<CellValue>> From<Option<T>> for CellValue {
    fn from(value: Option<T>) -> Self {
        match value {
            Some(value) => value.into(),
            None => CellValue::Empty,
        }
    }
}

/// Column metadata derived from the annotations on a row struct.
///
/// Mirrors EasyExcel's `Head` / `ExcelProperty`: the header chain (`headers`), optional explicit
/// column `index`, sort `order`, cell `format`, and column `width`.
#[derive(Debug, Clone, PartialEq)]
pub struct ExcelColumn {
    /// Header chain from outer to inner, e.g. `["Basic Info", "Name"]`. The last entry is the leaf
    /// name used for header-name based matching.
    pub headers: Vec<String>,
    /// Explicit zero-based column index (`@ExcelProperty(index = ..)`). `None` means automatic.
    pub index: Option<u32>,
    /// Sort order for columns without an explicit index (`@ExcelProperty(order = ..)`).
    /// Lower values come first; ties keep field declaration order.
    pub order: i32,
    /// Optional number/date format (`@ExcelProperty(format = ..)`, `@NumberFormat`,
    /// `@DateTimeFormat`).
    pub format: Option<String>,
    /// Optional column width (`@ColumnWidth`).
    pub width: Option<f64>,
    /// Optional content loop merge (`@ContentLoopMerge`): `(each_row, column_extend)` — merge
    /// every `each_row` data rows starting at this column, extending `column_extend` columns to
    /// the right.
    pub loop_merge: Option<(u32, u32)>,
    /// Field level header style (`#[head_style]` / `#[head_font_style]` on the field).
    pub head_style: Option<ExcelStyle>,
    /// Field level data style (`#[content_style]` / `#[content_font_style]` on the field).
    pub content_style: Option<ExcelStyle>,
}

impl ExcelColumn {
    pub fn new(headers: Vec<String>) -> Self {
        Self {
            headers,
            index: None,
            order: i32::MAX,
            format: None,
            width: None,
            loop_merge: None,
            head_style: None,
            content_style: None,
        }
    }

    /// Leaf header name (the last element of [`ExcelColumn::headers`]).
    pub fn name(&self) -> &str {
        self.headers.last().map(String::as_str).unwrap_or("")
    }
}

/// A column with its final zero-based sheet position resolved from `index` / `order`.
#[derive(Debug, Clone)]
pub(crate) struct ResolvedColumn {
    pub column: ExcelColumn,
    /// Final column position on the sheet.
    pub position: u32,
    /// Position of the column in `ExcelRow::excel_columns()` (field declaration order).
    pub source_index: usize,
}

/// Resolve `index` / `order` rules into final column positions, mirroring EasyExcel:
/// columns with an explicit `index` keep it; remaining columns are sorted by `order`
/// (stable by declaration order) and fill the remaining slots from left to right.
pub(crate) fn resolve_columns(
    columns: Vec<ExcelColumn>,
) -> Result<Vec<ResolvedColumn>, ExcelError> {
    let mut used: HashSet<u32> = HashSet::new();
    let mut assignments: Vec<(usize, u32)> = Vec::with_capacity(columns.len());

    for (source_index, column) in columns.iter().enumerate() {
        if let Some(index) = column.index {
            if index as usize >= 16_384 {
                return Err(ExcelError::GenerateError(format!(
                    "column index {index} on column `{}` exceeds the Excel limit of 16384 columns",
                    column.name()
                )));
            }
            if !used.insert(index) {
                return Err(ExcelError::GenerateError(format!(
                    "duplicate excel column index {index} on column `{}`",
                    column.name()
                )));
            }
            assignments.push((source_index, index));
        }
    }

    let mut implicit: Vec<usize> = columns
        .iter()
        .enumerate()
        .filter(|(_, column)| column.index.is_none())
        .map(|(index, _)| index)
        .collect();
    implicit.sort_by_key(|&index| (columns[index].order, index));

    let mut next_position: u32 = 0;
    for source_index in implicit {
        while used.contains(&next_position) {
            next_position += 1;
        }
        used.insert(next_position);
        assignments.push((source_index, next_position));
        next_position += 1;
    }

    assignments.sort_by_key(|&(_, position)| position);

    Ok(assignments
        .into_iter()
        .map(|(source_index, position)| ResolvedColumn {
            column: columns[source_index].clone(),
            position,
            source_index,
        })
        .collect())
}

/// Row data passed between the reader/writer and [`ExcelRow`].
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ExcelRowData {
    /// Column names in cell order. `Some` for dynamic rows (maps); usually `None` for structs
    /// whose columns are described by [`ExcelRow::excel_columns`]. Shared cheaply between rows
    /// through an `Arc`.
    pub headers: Option<Arc<Vec<String>>>,
    /// Cell values.
    pub cells: Vec<CellValue>,
}

/// Row mapping trait, derived with `#[derive(ExcelRow)]` using EasyExcel-style attributes.
///
/// Structs return `Some(columns)` from [`ExcelRow::excel_columns`] and implement
/// `to_excel_row` / `from_excel_row` over those columns in declaration order.
/// Dynamic rows (like [`ExcelRowMap`]) return `None` and carry their headers in
/// [`ExcelRowData::headers`].
pub trait ExcelRow: Sized {
    fn excel_columns() -> Option<Vec<ExcelColumn>> {
        None
    }

    fn excel_head_row_height() -> Option<f64> {
        None
    }

    fn excel_content_row_height() -> Option<f64> {
        None
    }

    /// Style applied to the header cells (`#[head_style(..)]`).
    fn excel_head_style() -> Option<ExcelStyle> {
        None
    }

    /// Style applied to the data cells (`#[content_style(..)]`).
    fn excel_content_style() -> Option<ExcelStyle> {
        None
    }

    /// Frozen pane as `(row_split, col_split)` (`#[freeze_pane(row = 1, col = 0)]`).
    fn excel_freeze_pane() -> Option<(u32, u32)> {
        None
    }

    /// Absolute merged regions (`#[once_absolute_merge(first_row = .., last_row = ..,
    /// first_col = .., last_col = ..)]`).
    fn excel_merged_regions() -> Vec<MergeRegion> {
        Vec::new()
    }

    /// Number of header rows written for this row type (at least 1).
    fn excel_header_depth() -> u32 {
        Self::excel_columns()
            .map(|columns| {
                columns
                    .iter()
                    .map(|column| column.headers.len().max(1) as u32)
                    .max()
                    .unwrap_or(1)
            })
            .unwrap_or(1)
    }

    fn to_excel_row(&self) -> Result<ExcelRowData, ExcelError>;

    /// Convert an owned row, moving strings into the cells instead of cloning them.
    ///
    /// Used by [`crate::write::ExcelWriter::write_data_owned`]; the default implementation falls
    /// back to [`ExcelRow::to_excel_row`].
    fn to_excel_row_owned(self) -> Result<ExcelRowData, ExcelError>
    where
        Self: Sized,
    {
        self.to_excel_row()
    }

    fn from_excel_row(row: &ExcelRowData) -> Result<Self, ExcelError>;

    /// Conversion hook used by the reader to build a row from the shared header names and the
    /// current cell buffer. Returns the converted row plus any cell buffer the implementation
    /// did not consume, so the reader can reuse its allocation for the next row.
    ///
    /// Structs derived with `#[derive(ExcelRow)]` override this to move each cell out of the
    /// buffer (so `String` fields take the string buffer instead of cloning it) and hand the
    /// emptied buffer back. Dynamic rows like [`ExcelRowMap`] take ownership of the cells and
    /// return an empty buffer. The default implementation borrows through
    /// [`ExcelRow::from_excel_row`] and returns the untouched cells.
    fn from_excel_row_parts(
        headers: Option<Arc<Vec<String>>>,
        cells: Vec<CellValue>,
    ) -> Result<(Self, Vec<CellValue>), ExcelError> {
        let row = ExcelRowData { headers, cells };
        let item = Self::from_excel_row(&row)?;
        Ok((item, row.cells))
    }

    /// Hook used by the reader to get the cell buffer of a consumed row back.
    ///
    /// Called after all listeners ran, and only when results are not being collected. Dynamic
    /// rows that own a `Vec<CellValue>` ([`ExcelRowMap`], `Vec<CellValue>`) return it so the next
    /// row reuses the allocation; derived structs keep the default `None` because their buffer
    /// already went back to the reader in [`ExcelRow::from_excel_row_parts`].
    fn recycle_cells(self) -> Option<Vec<CellValue>>
    where
        Self: Sized,
    {
        None
    }
}

/// Custom field converter, equivalent to Fesod's `Converter<T>` and selected with
/// `#[excel_property(converter = MyConverter)]`.
///
/// Implementing [`IntoCellValue`] / [`FromCellValue`] directly on the field type is the simpler
/// route; this trait exists for cases where the same type is written differently per column (for
/// example a string that is a hyperlink in one column and plain text in another).
pub trait ExcelConverter<T> {
    fn to_cell(value: &T) -> Result<CellValue, ExcelError>;
    fn from_cell(value: &CellValue) -> Result<T, ExcelError>;

    /// Owned read path (defaults to borrowing via [`ExcelConverter::from_cell`]).
    fn from_cell_owned(value: CellValue) -> Result<T, ExcelError> {
        Self::from_cell(&value)
    }
}

/// Convert a Rust value into a [`CellValue`].
pub trait IntoCellValue {
    fn into_cell_value(&self) -> Result<CellValue, ExcelError>;

    /// Convert an owned value, moving string buffers into the cell instead of cloning them.
    ///
    /// The default implementation borrows through [`IntoCellValue::into_cell_value`].
    fn into_cell_value_owned(self) -> Result<CellValue, ExcelError>
    where
        Self: Sized,
    {
        self.into_cell_value()
    }
}

/// Convert a [`CellValue`] back into a Rust value.
pub trait FromCellValue: Sized {
    fn from_cell_value(value: &CellValue) -> Result<Self, ExcelError>;

    /// Convert an owned cell value, moving the payload out when the target type can reuse it
    /// (for example `String` takes the string buffer instead of cloning it).
    ///
    /// The default implementation borrows the value through
    /// [`FromCellValue::from_cell_value`].
    fn from_cell_value_owned(value: CellValue) -> Result<Self, ExcelError> {
        Self::from_cell_value(&value)
    }
}

impl IntoCellValue for str {
    fn into_cell_value(&self) -> Result<CellValue, ExcelError> {
        Ok(CellValue::String(self.to_owned()))
    }
}

impl IntoCellValue for &str {
    fn into_cell_value(&self) -> Result<CellValue, ExcelError> {
        Ok(CellValue::String((*self).to_owned()))
    }
}

impl IntoCellValue for String {
    fn into_cell_value(&self) -> Result<CellValue, ExcelError> {
        Ok(CellValue::String(self.clone()))
    }

    fn into_cell_value_owned(self) -> Result<CellValue, ExcelError> {
        Ok(CellValue::String(self))
    }
}

impl IntoCellValue for bool {
    fn into_cell_value(&self) -> Result<CellValue, ExcelError> {
        Ok(CellValue::Bool(*self))
    }
}

impl IntoCellValue for char {
    fn into_cell_value(&self) -> Result<CellValue, ExcelError> {
        Ok(CellValue::String(self.to_string()))
    }
}

macro_rules! impl_into_cell_number {
    ($($ty:ty),* $(,)?) => {
        $(
            impl IntoCellValue for $ty {
                fn into_cell_value(&self) -> Result<CellValue, ExcelError> {
                    Ok(CellValue::Number(*self as f64))
                }
            }
        )*
    };
}

impl_into_cell_number!(i8, i16, i32, i64, isize, u8, u16, u32, u64, usize, f32, f64);

impl<T: IntoCellValue> IntoCellValue for Option<T> {
    fn into_cell_value(&self) -> Result<CellValue, ExcelError> {
        match self {
            Some(value) => value.into_cell_value(),
            None => Ok(CellValue::Empty),
        }
    }

    fn into_cell_value_owned(self) -> Result<CellValue, ExcelError> {
        match self {
            Some(value) => value.into_cell_value_owned(),
            None => Ok(CellValue::Empty),
        }
    }
}

fn format_number(value: f64) -> String {
    if value.is_finite() && value.fract() == 0.0 && value.abs() < 1e15 {
        format!("{}", value as i64)
    } else {
        value.to_string()
    }
}

fn conversion_error<T>(value: &CellValue, expected: &str) -> Result<T, ExcelError> {
    Err(ExcelError::DataConvertError(format!(
        "cannot convert `{}` into {expected}",
        match value.plain() {
            CellValue::Empty => "<empty>".to_owned(),
            CellValue::String(value) => value.clone(),
            CellValue::Number(value) => value.to_string(),
            CellValue::Bool(value) => value.to_string(),
            CellValue::DateTime { serial, kind } => date::format_serial(*serial, *kind),
            CellValue::Rich(_) | CellValue::Formula { .. } => {
                unreachable!("plain() unwraps rich and formula cells")
            }
        }
    )))
}

impl FromCellValue for String {
    fn from_cell_value(value: &CellValue) -> Result<Self, ExcelError> {
        match value.plain() {
            CellValue::Empty => Ok(String::new()),
            CellValue::String(value) => Ok(value.clone()),
            CellValue::Number(value) => Ok(format_number(*value)),
            CellValue::Bool(value) => Ok(value.to_string()),
            CellValue::DateTime { serial, kind } => Ok(date::format_serial(*serial, *kind)),
            CellValue::Rich(_) | CellValue::Formula { .. } => {
                unreachable!("plain() unwraps rich and formula cells")
            }
        }
    }

    fn from_cell_value_owned(value: CellValue) -> Result<Self, ExcelError> {
        match value {
            // Move the string buffer instead of cloning it.
            CellValue::String(value) => Ok(value),
            other => Self::from_cell_value(&other),
        }
    }
}

impl FromCellValue for bool {
    fn from_cell_value(value: &CellValue) -> Result<Self, ExcelError> {
        match value.plain() {
            CellValue::Bool(value) => Ok(*value),
            CellValue::Number(value) if *value == 0.0 => Ok(false),
            CellValue::Number(value) if *value == 1.0 => Ok(true),
            CellValue::String(value) => match value.trim().to_ascii_lowercase().as_str() {
                "true" | "1" => Ok(true),
                "false" | "0" => Ok(false),
                _ => Err(ExcelError::DataConvertError(format!(
                    "cannot convert `{value}` into bool"
                ))),
            },
            other => conversion_error(other, "bool"),
        }
    }
}

macro_rules! impl_from_cell_signed {
    ($($ty:ty),* $(,)?) => {
        $(
            impl FromCellValue for $ty {
                fn from_cell_value(value: &CellValue) -> Result<Self, ExcelError> {
                    match value.plain() {
                        CellValue::Number(number)
                            if number.is_finite()
                                && number.fract() == 0.0
                                && *number >= (<$ty>::MIN as f64)
                                && *number < (<$ty>::MAX as f64) + 1.0 =>
                        {
                            Ok(*number as $ty)
                        }
                        CellValue::String(text) => text.trim().parse::<$ty>().map_err(|_| {
                            ExcelError::DataConvertError(format!(
                                "cannot parse `{text}` as {}",
                                stringify!($ty)
                            ))
                        }),
                        other => conversion_error(other, stringify!($ty)),
                    }
                }
            }
        )*
    };
}

macro_rules! impl_from_cell_unsigned {
    ($($ty:ty),* $(,)?) => {
        $(
            impl FromCellValue for $ty {
                fn from_cell_value(value: &CellValue) -> Result<Self, ExcelError> {
                    match value.plain() {
                        CellValue::Number(number)
                            if number.is_finite()
                                && number.fract() == 0.0
                                && *number >= 0.0
                                && *number < (<$ty>::MAX as f64) + 1.0 =>
                        {
                            Ok(*number as $ty)
                        }
                        CellValue::String(text) => text.trim().parse::<$ty>().map_err(|_| {
                            ExcelError::DataConvertError(format!(
                                "cannot parse `{text}` as {}",
                                stringify!($ty)
                            ))
                        }),
                        other => conversion_error(other, stringify!($ty)),
                    }
                }
            }
        )*
    };
}

macro_rules! impl_from_cell_float {
    ($($ty:ty),* $(,)?) => {
        $(
            impl FromCellValue for $ty {
                fn from_cell_value(value: &CellValue) -> Result<Self, ExcelError> {
                    match value.plain() {
                        CellValue::Number(number) => Ok(*number as $ty),
                        CellValue::String(text) => text.trim().parse::<$ty>().map_err(|_| {
                            ExcelError::DataConvertError(format!(
                                "cannot parse `{text}` as {}",
                                stringify!($ty)
                            ))
                        }),
                        other => conversion_error(other, stringify!($ty)),
                    }
                }
            }
        )*
    };
}

impl_from_cell_signed!(i8, i16, i32, i64, isize);
impl_from_cell_unsigned!(u8, u16, u32, u64, usize);
impl_from_cell_float!(f32, f64);

impl IntoCellValue for rust_decimal::Decimal {
    fn into_cell_value(&self) -> Result<CellValue, ExcelError> {
        use rust_decimal::prelude::ToPrimitive;

        let number = self.to_f64().filter(|value| value.is_finite()).ok_or_else(|| {
            ExcelError::DataConvertError(format!(
                "Decimal `{self}` cannot be represented as an Excel number"
            ))
        })?;
        Ok(CellValue::Number(number))
    }
}

impl FromCellValue for rust_decimal::Decimal {
    fn from_cell_value(value: &CellValue) -> Result<Self, ExcelError> {
        match value.plain() {
            // Go through the shortest decimal representation so `0.01` stays `0.01` instead of
            // the exact binary expansion of the `f64`.
            CellValue::Number(number) => {
                let text = format_number(*number);
                parse_decimal(&text).map_err(|_| {
                    ExcelError::DataConvertError(format!("cannot convert `{number}` into Decimal"))
                })
            }
            CellValue::String(text) => parse_decimal(text),
            CellValue::Bool(flag) => Ok(rust_decimal::Decimal::from(i32::from(*flag))),
            other => conversion_error(other, "Decimal"),
        }
    }

    fn from_cell_value_owned(value: CellValue) -> Result<Self, ExcelError> {
        match value {
            CellValue::String(text) => parse_decimal(&text),
            other => Self::from_cell_value(&other),
        }
    }
}

fn parse_decimal(text: &str) -> Result<rust_decimal::Decimal, ExcelError> {
    text.trim()
        .parse()
        .map_err(|_| ExcelError::DataConvertError(format!("cannot parse `{text}` as Decimal")))
}

impl<T: FromCellValue> FromCellValue for Option<T> {
    fn from_cell_value(value: &CellValue) -> Result<Self, ExcelError> {
        match value.plain() {
            CellValue::Empty => Ok(None),
            other => Ok(Some(T::from_cell_value(other)?)),
        }
    }

    fn from_cell_value_owned(value: CellValue) -> Result<Self, ExcelError> {
        match value {
            CellValue::Empty => Ok(None),
            other => Ok(Some(T::from_cell_value_owned(other)?)),
        }
    }
}

/// Dynamic, header-keyed row used for untyped reading/writing.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ExcelRowMap {
    /// Shared between all rows of a sheet: cloning the map only bumps a refcount.
    headers: Arc<Vec<String>>,
    cells: Vec<CellValue>,
}

impl ExcelRowMap {
    pub fn new() -> Self {
        Self::default()
    }

    /// Insert or replace a cell by header name (new headers are appended in insertion order).
    pub fn insert(&mut self, header: impl Into<String>, value: impl Into<CellValue>) {
        let header = header.into();
        let value = value.into();
        let headers = Arc::make_mut(&mut self.headers);
        if let Some(index) = headers.iter().position(|existing| existing == &header) {
            self.cells[index] = value;
        } else {
            headers.push(header);
            self.cells.push(value);
        }
    }

    pub fn headers(&self) -> &[String] {
        &self.headers
    }

    pub fn cells(&self) -> &[CellValue] {
        &self.cells
    }

    pub fn len(&self) -> usize {
        self.cells.len()
    }

    pub fn is_empty(&self) -> bool {
        self.cells.is_empty()
    }

    pub fn cell(&self, header: &str) -> Option<&CellValue> {
        let index = self.headers.iter().position(|existing| existing == header)?;
        self.cells.get(index)
    }

    /// Typed lookup; returns `Ok(None)` when the header is missing or the cell is blank.
    pub fn value<T: FromCellValue>(&self, header: &str) -> Result<Option<T>, ExcelError> {
        match self.cell(header) {
            Some(cell) if !cell.is_empty() => Ok(Some(T::from_cell_value(cell)?)),
            _ => Ok(None),
        }
    }

    /// Formula text of a cell selected by header name (`Some("=SUM(A1:A2)")`).
    pub fn formula(&self, header: &str) -> Option<&str> {
        self.cell(header).and_then(CellValue::formula)
    }

    /// Formula text of a cell selected by column position.
    pub fn formula_at(&self, index: usize) -> Option<&str> {
        self.cells.get(index).and_then(CellValue::formula)
    }

    pub fn iter(&self) -> impl Iterator<Item = (&str, &CellValue)> {
        self.headers
            .iter()
            .map(String::as_str)
            .zip(self.cells.iter())
    }
}

impl FromIterator<(String, CellValue)> for ExcelRowMap {
    fn from_iter<T: IntoIterator<Item = (String, CellValue)>>(iter: T) -> Self {
        let mut map = ExcelRowMap::new();
        for (header, value) in iter {
            map.insert(header, value);
        }
        map
    }
}

impl ExcelRow for ExcelRowMap {
    fn to_excel_row(&self) -> Result<ExcelRowData, ExcelError> {
        Ok(ExcelRowData {
            headers: if self.headers.is_empty() {
                None
            } else {
                Some(self.headers.clone())
            },
            cells: self.cells.clone(),
        })
    }

    fn to_excel_row_owned(self) -> Result<ExcelRowData, ExcelError> {
        Ok(ExcelRowData {
            headers: if self.headers.is_empty() {
                None
            } else {
                Some(self.headers)
            },
            cells: self.cells,
        })
    }

    fn from_excel_row(row: &ExcelRowData) -> Result<Self, ExcelError> {
        Ok(Self {
            headers: Arc::new(row.headers.as_deref().cloned().unwrap_or_default()),
            cells: row.cells.clone(),
        })
    }

    fn from_excel_row_parts(
        headers: Option<Arc<Vec<String>>>,
        cells: Vec<CellValue>,
    ) -> Result<(Self, Vec<CellValue>), ExcelError> {
        Ok((
            Self {
                headers: headers.unwrap_or_default(),
                cells,
            },
            Vec::new(),
        ))
    }

    fn recycle_cells(self) -> Option<Vec<CellValue>> {
        Some(self.cells)
    }
}

impl ExcelRow for Vec<CellValue> {
    fn to_excel_row(&self) -> Result<ExcelRowData, ExcelError> {
        Ok(ExcelRowData {
            headers: None,
            cells: self.clone(),
        })
    }

    fn to_excel_row_owned(self) -> Result<ExcelRowData, ExcelError> {
        Ok(ExcelRowData {
            headers: None,
            cells: self,
        })
    }

    fn from_excel_row(row: &ExcelRowData) -> Result<Self, ExcelError> {
        Ok(row.cells.clone())
    }

    fn from_excel_row_parts(
        _headers: Option<Arc<Vec<String>>>,
        cells: Vec<CellValue>,
    ) -> Result<(Self, Vec<CellValue>), ExcelError> {
        Ok((cells, Vec::new()))
    }

    fn recycle_cells(self) -> Option<Vec<CellValue>> {
        Some(self)
    }
}

impl Display for CellValue {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            CellValue::Empty => Ok(()),
            CellValue::String(value) => f.write_str(value),
            CellValue::Number(value) => f.write_str(&format_number(*value)),
            CellValue::Bool(value) => write!(f, "{value}"),
            CellValue::DateTime { serial, kind } => {
                f.write_str(&date::format_serial(*serial, *kind))
            }
            CellValue::Rich(rich) => write!(f, "{}", rich.value),
            CellValue::Formula { value, .. } => write!(f, "{value}"),
        }
    }
}
