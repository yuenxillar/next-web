//! A small, ergonomic Excel toolkit with a EasyExcel/EasyExcel-style fluent API.
//!
//! * writing is backed by [`rust_xlsxwriter`] (xlsx), with an optional streaming mode that writes
//!   rows directly to any `Write + Send` target without buffering the whole workbook
//! * reading streams `.xlsx` zip + XML row by row (constant memory per row, plus the shared string
//!   table), supports row ranges via `start_row` / `num_rows`; `.xls` uses `calamine`, `.csv`
//!   streams record by record
//! * rows are mapped with `#[derive(ExcelRow)]` and EasyExcel-style attributes
//!   (`#[excel_property]`, `#[excel_ignore]`, `#[column_width]`, ...)
//!
//! ```ignore
//! use easy_excel::{ExcelRow, EasyExcel, EasyExcelFactory};
//!
//! #[derive(ExcelRow)]
//! struct User {
//!     #[excel_property("姓名")]
//!     name: String,
//!     #[excel_property("年龄")]
//!     age: i64,
//! }
//!
//! // write
//! EasyExcel::write_with_path("users.xlsx").await?
//!     .sheet_with_name("用户")?
//!     .do_write(&users)?;
//!
//! // read
//! EasyExcel::read_with_path_head_and_listener::<User, _, _>("users.xlsx", listener)
//!     .await?
//!     .sheet()?
//!     .do_read()?;
//! ```

mod enums;
mod error;
mod row;
pub mod read;
pub mod write;

pub use enums::ExcelType;
pub use error::ExcelError;
pub use easy_excel_macro::ExcelRow;
pub use read::{
    AnalysisContext, ExcelReader, ExcelReaderBuilder, ExcelReaderSheetBuilder, ReadListener,
    ReadSheet, ReadWorkbook,
};
pub use row::{
    CellValue, ExcelColumn, ExcelRow, ExcelRowData, ExcelRowMap, FromCellValue, IntoCellValue,
};
pub use write::{
    ExcelWriter, ExcelWriterBuilder, ExcelWriterSheetBuilder, WriteSheet, WriteWorkbook,
};

use std::fs::File;
use std::io::{Read, Write};
use std::path::Path;

/// Marker struct that exposes the factory methods of [`EasyExcelFactory`].
pub struct EasyExcel;

impl EasyExcelFactory for EasyExcel {}

/// Factory trait providing the `EasyExcel::write_*` / `EasyExcel::read_*` entry points.
///
/// With the default `async` feature the path based constructors are `async`; disable default
/// features to get the synchronous variants of the same methods.
#[cfg(feature = "async")]
#[allow(async_fn_in_trait)]
pub trait EasyExcelFactory {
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
    async fn write_with_path<P>(path: P) -> Result<ExcelWriterBuilder, ExcelError>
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
    async fn read_with_path<P>(path: P) -> Result<ExcelReaderBuilder<ExcelRowMap>, ExcelError>
    where
        P: AsRef<Path>,
    {
        Ok(ExcelReaderBuilder::new().path(path.as_ref().to_path_buf()))
    }

    /// Read from a file path with a row listener.
    async fn read_with_path_and_listener<T, P, L>(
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
    /// [`EasyExcelFactory::read_with_path_and_listener`]).
    async fn read_with_path_head_and_listener<T, P, L>(
        path: P,
        read_listener: L,
    ) -> Result<ExcelReaderBuilder<T>, ExcelError>
    where
        P: AsRef<Path>,
        L: ReadListener<T> + 'static,
    {
        Self::read_with_path_and_listener(path, read_listener).await
    }
}

/// Synchronous variant of [`EasyExcelFactory`], available when the `async` feature is disabled.
#[cfg(not(feature = "async"))]
pub trait EasyExcelFactory {
    fn write() -> ExcelWriterBuilder {
        ExcelWriterBuilder::default()
    }

    fn write_with_file(file: File) -> ExcelWriterBuilder {
        ExcelWriterBuilder::default().writer(file)
    }

    fn write_with_w<W>(writer: W) -> ExcelWriterBuilder
    where
        W: Write + Send + 'static,
    {
        ExcelWriterBuilder::default().writer(writer)
    }

    fn write_with_path<P>(path: P) -> Result<ExcelWriterBuilder, ExcelError>
    where
        P: AsRef<Path>,
    {
        Ok(ExcelWriterBuilder::default().path(path.as_ref().to_path_buf()))
    }

    fn read() -> ExcelReaderBuilder<ExcelRowMap> {
        ExcelReaderBuilder::new()
    }

    fn read_with_file(file: File) -> ExcelReaderBuilder<ExcelRowMap> {
        ExcelReaderBuilder::new().file(file)
    }

    fn read_with_listener<T, L>(file: File, read_listener: L) -> ExcelReaderBuilder<T>
    where
        L: ReadListener<T> + 'static,
    {
        let mut builder = ExcelReaderBuilder::new().file(file);
        builder.register_read_listener(read_listener);
        builder
    }

    fn read_with_r<R>(reader: R) -> ExcelReaderBuilder<ExcelRowMap>
    where
        R: Read + 'static,
    {
        ExcelReaderBuilder::new().reader(reader)
    }

    fn read_with_r_and_listener<T, R, L>(reader: R, read_listener: L) -> ExcelReaderBuilder<T>
    where
        R: Read + 'static,
        L: ReadListener<T> + 'static,
    {
        let mut builder = ExcelReaderBuilder::new().reader(reader);
        builder.register_read_listener(read_listener);
        builder
    }

    fn read_with_path<P>(path: P) -> Result<ExcelReaderBuilder<ExcelRowMap>, ExcelError>
    where
        P: AsRef<Path>,
    {
        Ok(ExcelReaderBuilder::new().path(path.as_ref().to_path_buf()))
    }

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
