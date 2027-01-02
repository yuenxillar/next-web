//! A small, ergonomic Excel toolkit with a fluent builder-style API.
//!
//! * writing is backed by [`rust_xlsxwriter`] (xlsx), with an optional streaming mode that writes
//!   rows directly to any `Write + Send` target without buffering the whole workbook
//! * reading streams `.xlsx` zip + XML row by row (constant memory per row, plus the shared string
//!   table), supports row ranges via `start_row` / `num_rows`; `.xls` uses `calamine`, `.csv`
//!   streams record by record
//! * rows are mapped with `#[derive(ExcelRow)]` and Fesod-style attributes
//!   (`#[excel_property]`, `#[excel_ignore]`, `#[column_width]`, `#[head_style]`, `#[freeze_pane]`,
//!   `#[once_absolute_merge]`, `#[content_loop_merge]`, `converter = ...`)
//! * cell styles (struct and field level), freeze panes, merged cells, rich cells
//!   (`WriteCellData` with formula / hyperlink / note / image), custom converters and `chrono`
//!   date/time types are supported; `rust_decimal::Decimal` converts out of the box
//! * formulas are written through `WriteCellData` and read back as `CellValue::Formula`
//!   (formula text plus cached value); [`ExcelRowMap::formula`] exposes the text
//! * sheet options: [`WriteSheet::autofilter`], [`WriteSheet::conditional_format`] and
//!   [`WriteSheet::data_validation`] (applied before data rows, streaming-safe)
//! * `.csv` can be written (row by row) and read with `charset(...)` and [`CsvFormat`]
//!   (delimiter, quote, escape, record separator, quote style, BOM)
//! * `.xls` (BIFF8) can be read via `calamine`; writing `.xls` via `easyexcel-xls` is behind the
//!   optional, default-off `xls` feature (without it `.xls` output returns
//!   [`ExcelError::Unsupported`])
//! * template filling: `.with_template(path)` + `fill_variables` / `fill_list` (Fesod `fill`,
//!   placeholders `{var}`, `{.field}`, `{prefix.field}`); shifted rows also shift merged ranges,
//!   validation/filter ranges and formula references
//!
//! All APIs are synchronous and blocking. In an async runtime (tokio, async-std, ...) run
//! reads/writes inside `tokio::task::spawn_blocking` (or equivalent) instead of on the executor.
//!
//! ```ignore
//! use excel_document::{ExcelRow, ExcelDocument, ExcelDocumentFactory};
//!
//! #[derive(ExcelRow)]
//! struct User {
//!     #[excel_property("Name")]
//!     name: String,
//!     #[excel_property("Age")]
//!     age: i64,
//! }
//!
//! // write
//! ExcelDocument::write_with_path("users.xlsx")?
//!     .sheet_with_name("Users")?
//!     .do_write(&users)?;
//!
//! // read
//! ExcelDocument::read_with_path_head_and_listener::<User, _, _>("users.xlsx", listener)?
//!     .sheet()?
//!     .do_read()?;
//! ```

mod cell_data;
mod csv_format;
mod date;
mod enums;
mod error;
mod row;
mod sheet_options;
mod style;
mod template;
pub mod read;
pub mod write;

pub use cell_data::{HyperlinkData, ImageData, ImageSource, RichCell, WriteCellData};
pub use csv_format::{CsvFormat, CsvQuoteStyle};
pub use date::DateTimeKind;
pub use enums::ExcelType;
pub use error::ExcelError;
pub use excel_document_macro::ExcelRow;
pub use read::{
    AnalysisContext, ExcelReader, ExcelReaderBuilder, ExcelReaderSheetBuilder, ReadListener,
    ReadSheet, ReadWorkbook,
};
pub use row::{
    CellValue, ExcelColumn, ExcelConverter, ExcelRow, ExcelRowData, ExcelRowMap, FromCellValue,
    IntoCellValue,
};
pub use sheet_options::{
    ComparisonOperator, ConditionalFormatRule, ConditionalFormatSpec, DataValidationErrorStyle,
    DataValidationRuleSpec, DataValidationSpec, TextOperator,
};
pub use style::{BorderStyle, ExcelStyle, HorizontalAlign, MergeRegion, VerticalAlign};
pub use template::{FillConfig, FillDirection};
pub use write::{
    ExcelWriter, ExcelWriterBuilder, ExcelWriterSheetBuilder, WriteSheet, WriteWorkbook,
};

use std::fs::File;
use std::io::{Read, Write};
use std::path::Path;

/// Marker struct that exposes the factory methods of [`ExcelDocumentFactory`].
pub struct ExcelDocument;

impl ExcelDocumentFactory for ExcelDocument {}

/// Factory trait providing the `ExcelDocument::write_*` / `ExcelDocument::read_*` entry points.
///
/// All methods are synchronous and blocking. In an async runtime wrap calls in
/// `tokio::task::spawn_blocking` (or your runtime's blocking pool).
pub trait ExcelDocumentFactory {
    /// Start a new workbook that will be saved to memory unless a target is set on the builder.
    fn write() -> ExcelWriterBuilder {
        ExcelWriterBuilder::default()
    }

    /// Write to a file created from `file`.
    fn write_with_file(file: File) -> ExcelWriterBuilder {
        ExcelWriterBuilder::default().writer(file)
    }

    /// Write to any `Write + Send` target (streaming mode only needs `Write`, no `Seek`).
    fn write_with_w<W>(writer: W) -> ExcelWriterBuilder
    where
        W: Write + Send + 'static,
    {
        ExcelWriterBuilder::default().writer(writer)
    }

    /// Write to the given path (created or overwritten when the writer finishes).
    fn write_with_path<P>(path: P) -> Result<ExcelWriterBuilder, ExcelError>
    where
        P: AsRef<Path>,
    {
        Ok(ExcelWriterBuilder::default().path(path.as_ref().to_path_buf()))
    }

    /// Start reading a workbook; rows are returned as [`ExcelRowMap`] dynamic rows.
    fn read() -> ExcelReaderBuilder<ExcelRowMap> {
        ExcelReaderBuilder::new()
    }

    /// Read from an existing file.
    fn read_with_file(file: File) -> ExcelReaderBuilder<ExcelRowMap> {
        ExcelReaderBuilder::new().file(file)
    }

    /// Read from an existing file with a row listener.
    fn read_with_listener<T, L>(file: File, read_listener: L) -> ExcelReaderBuilder<T>
    where
        L: ReadListener<T> + 'static,
    {
        let mut builder = ExcelReaderBuilder::new().file(file);
        builder.register_read_listener(read_listener);
        builder
    }

    /// Read from an arbitrary `Read` stream.
    fn read_with_r<R>(reader: R) -> ExcelReaderBuilder<ExcelRowMap>
    where
        R: Read + 'static,
    {
        ExcelReaderBuilder::new().reader(reader)
    }

    /// Read from an arbitrary `Read` stream with a row listener.
    fn read_with_r_and_listener<T, R, L>(reader: R, read_listener: L) -> ExcelReaderBuilder<T>
    where
        R: Read + 'static,
        L: ReadListener<T> + 'static,
    {
        let mut builder = ExcelReaderBuilder::new().reader(reader);
        builder.register_read_listener(read_listener);
        builder
    }

    /// Read from a file path; rows are returned as [`ExcelRowMap`] dynamic rows.
    fn read_with_path<P>(path: P) -> Result<ExcelReaderBuilder<ExcelRowMap>, ExcelError>
    where
        P: AsRef<Path>,
    {
        Ok(ExcelReaderBuilder::new().path(path.as_ref().to_path_buf()))
    }

    /// Read from a file path with a row listener.
    fn read_with_path_and_listener<T, P, L>(
        path: P,
        read_listener: L,
    ) -> Result<ExcelReaderBuilder<T>, ExcelError>
    where
        P: AsRef<Path>,
        L: ReadListener<T> + 'static,
    {
        let mut builder = ExcelReaderBuilder::new().path(path.as_ref().to_path_buf());
        builder.register_read_listener(read_listener);
        Ok(builder)
    }

    /// Read from a file path with a typed row listener (alias of
    /// [`ExcelDocumentFactory::read_with_path_and_listener`]).
    fn read_with_path_head_and_listener<T, P, L>(
        path: P,
        read_listener: L,
    ) -> Result<ExcelReaderBuilder<T>, ExcelError>
    where
        P: AsRef<Path>,
        L: ReadListener<T> + 'static,
    {
        Self::read_with_path_and_listener(path, read_listener)
    }
}
