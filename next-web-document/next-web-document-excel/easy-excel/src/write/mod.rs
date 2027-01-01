mod writer;
#[cfg(feature = "xls")]
mod xls;

pub use writer::ExcelWriter;

use std::io::Write;
use std::ops::{Deref, DerefMut};
use std::path::{Path, PathBuf};

use crate::csv_format::CsvFormat;
use crate::enums::ExcelType;
use crate::error::ExcelError;
use crate::row::ExcelRow;
use crate::sheet_options::{ConditionalFormatSpec, DataValidationSpec};
use crate::template::TemplateSource;

/// Anything that can be written to: `Write + Send` (a file, `Cursor<Vec<u8>>`, an HTTP
/// response channel, ...). Streaming mode writes to it directly without seeking.
pub trait WriteSink: Write + Send {}
impl<T: Write + Send> WriteSink for T {}

/// Where the generated workbook should be written to.
pub(crate) enum WriteTarget {
    Path(PathBuf),
    Writer(Box<dyn WriteSink>),
    Buffer,
}

/// Workbook level options for writing.
#[derive(Default)]
pub struct WriteWorkbook {
    pub(crate) target: Option<WriteTarget>,
    pub(crate) excel_type: Option<ExcelType>,
    pub(crate) in_memory: bool,
    pub(crate) streaming: bool,
    /// Zip compression level 1-9 (default: library default, 6).
    pub(crate) compression_level: Option<u8>,
    /// Existing `.xlsx` template to fill instead of generating a new workbook.
    pub(crate) template: Option<TemplateSource>,
    /// Text encoding used for CSV output (default: UTF-8).
    pub(crate) charset: Option<String>,
    /// CSV dialect used when writing CSV output.
    pub(crate) csv_format: CsvFormat,
}

impl WriteWorkbook {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn get_excel_type(&self) -> Option<ExcelType> {
        self.excel_type
    }

    pub fn set_excel_type(&mut self, excel_type: ExcelType) {
        self.excel_type = Some(excel_type);
    }

    pub fn get_in_memory(&self) -> bool {
        self.in_memory
    }

    pub fn set_in_memory(&mut self, in_memory: bool) {
        self.in_memory = in_memory;
    }

    pub fn get_streaming(&self) -> bool {
        self.streaming
    }

    pub fn set_streaming(&mut self, streaming: bool) {
        self.streaming = streaming;
    }

    pub fn get_compression_level(&self) -> Option<u8> {
        self.compression_level
    }

    pub fn set_compression_level(&mut self, level: u8) {
        self.compression_level = Some(level);
    }

    pub fn get_charset(&self) -> Option<&str> {
        self.charset.as_deref()
    }

    pub fn set_charset(&mut self, charset: impl Into<String>) {
        self.charset = Some(charset.into());
    }

    pub fn get_csv_format(&self) -> &CsvFormat {
        &self.csv_format
    }

    pub fn set_csv_format(&mut self, csv_format: CsvFormat) {
        self.csv_format = csv_format;
    }
}

/// Sheet level options for writing.
#[derive(Debug, Clone, Default)]
pub struct WriteSheet {
    sheet_no: Option<u32>,
    sheet_name: Option<String>,
    autofilter: Option<String>,
    conditional_formats: Vec<ConditionalFormatSpec>,
    data_validations: Vec<DataValidationSpec>,
}

impl WriteSheet {
    pub fn new(sheet_no: u32, sheet_name: impl Into<String>) -> Self {
        Self {
            sheet_no: Some(sheet_no),
            sheet_name: Some(sheet_name.into()),
            ..Self::default()
        }
    }

    /// Add an auto filter over the given A1 range (for example `"A1:F100"`).
    ///
    /// Applied when the sheet starts, before data rows are written, so it also works in
    /// streaming mode.
    pub fn autofilter(mut self, range: impl Into<String>) -> Self {
        self.autofilter = Some(range.into());
        self
    }

    pub fn get_autofilter(&self) -> Option<&str> {
        self.autofilter.as_deref()
    }

    /// Add a conditional formatting rule.
    pub fn conditional_format(mut self, spec: ConditionalFormatSpec) -> Self {
        self.conditional_formats.push(spec);
        self
    }

    pub fn get_conditional_formats(&self) -> &[ConditionalFormatSpec] {
        &self.conditional_formats
    }

    /// Add a data validation rule.
    pub fn data_validation(mut self, spec: DataValidationSpec) -> Self {
        self.data_validations.push(spec);
        self
    }

    pub fn get_data_validations(&self) -> &[DataValidationSpec] {
        &self.data_validations
    }

    pub fn get_sheet_no(&self) -> Option<u32> {
        self.sheet_no
    }

    pub fn get_sheet_name(&self) -> Option<&str> {
        self.sheet_name.as_deref()
    }

    pub fn set_sheet_no(&mut self, sheet_no: u32) {
        self.sheet_no = Some(sheet_no);
    }

    pub fn set_sheet_name(&mut self, sheet_name: impl Into<String>) {
        self.sheet_name = Some(sheet_name.into());
    }
}

/// Builder for a workbook to write.
#[derive(Default)]
pub struct ExcelWriterBuilder {
    write_workbook: WriteWorkbook,
}

impl ExcelWriterBuilder {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn in_memory(mut self, in_memory: bool) -> Self {
        self.write_workbook.set_in_memory(in_memory);
        self
    }

    /// Enable streaming mode (`rust_xlsxwriter` streaming worksheets):
    ///
    /// Rows are written to the output target as they are added instead of being buffered until
    /// `finish`, so memory stays constant for large exports and the output can be streamed to an
    /// HTTP response.
    ///
    /// Restrictions: sheets must be written one at a time in order, rows within a sheet must be
    /// written in increasing row order, and worksheet layout (column widths etc.) must be set
    /// before any cell data. The API already writes rows in order; switching back to an earlier
    /// sheet returns [`ExcelError::GenerateError`].
    pub fn streaming(mut self, streaming: bool) -> Self {
        self.write_workbook.set_streaming(streaming);
        self
    }

    pub fn excel_type(mut self, excel_type: ExcelType) -> Self {
        self.write_workbook.set_excel_type(excel_type);
        self
    }

    /// Set the zip (deflate) compression level for the xlsx container, `1..=9` (default is the
    /// library default, `6`).
    ///
    /// Lower levels trade file size for write speed: on a 10K-row × 20-column sheet level `1`
    /// writes ~28% faster than level `6` with a ~60% larger file, level `3` ~17% faster with
    /// ~20% larger file. Out-of-range values make [`ExcelWriterBuilder::build`] fail with
    /// [`ExcelError::GenerateError`].
    pub fn compression_level(mut self, level: u8) -> Self {
        self.write_workbook.set_compression_level(level);
        self
    }

    /// Fill an existing `.xlsx` template instead of generating a new workbook (Fesod/EasyExcel
    /// `withTemplate`). Combine it with [`ExcelWriter::fill_variables`] and
    /// [`ExcelWriter::fill_list`] before calling [`ExcelWriter::finish`].
    pub fn with_template<P: Into<PathBuf>>(mut self, template: P) -> Self {
        self.write_workbook.template = Some(TemplateSource::Path(template.into()));
        self
    }

    /// Like [`Self::with_template`] but the template is provided as in-memory xlsx bytes.
    pub fn with_template_bytes(mut self, bytes: impl Into<Vec<u8>>) -> Self {
        self.write_workbook.template = Some(TemplateSource::Bytes(bytes.into()));
        self
    }

    /// Text encoding for CSV output (for example `"GBK"`, `"gb18030"`, `"utf-8"`).
    ///
    /// The default is UTF-8. Unknown names make [`ExcelWriterBuilder::build`] fail with
    /// [`ExcelError::GenerateError`]. Encodings without an encoder (UTF-16) are rejected for
    /// output; use them for reading only.
    pub fn charset<S: ToString>(mut self, charset: S) -> Self {
        self.write_workbook.set_charset(charset.to_string());
        self
    }

    /// CSV dialect options (delimiter, quote, escape, record separator, quote style, BOM).
    pub fn csv_format(mut self, csv_format: CsvFormat) -> Self {
        self.write_workbook.set_csv_format(csv_format);
        self
    }

    /// Write into any `Write + Send` target (for example a `Cursor<Vec<u8>>` or a file).
    pub fn writer<W>(mut self, writer: W) -> Self
    where
        W: Write + Send + 'static,
    {
        self.write_workbook.target = Some(WriteTarget::Writer(Box::new(writer)));
        self
    }

    /// Write to a file path. The file is created/replaced when the writer finishes.
    pub fn path<P: Into<PathBuf>>(mut self, path: P) -> Self {
        self.write_workbook.target = Some(WriteTarget::Path(path.into()));
        self
    }

    pub fn file_with_path<P: AsRef<Path>>(self, output_path: P) -> Self {
        self.path(output_path.as_ref().to_path_buf())
    }

    /// Create a writer over an arbitrary `Write + Send` target.
    pub fn from_writer<W>(writer: W) -> Self
    where
        W: Write + Send + 'static,
    {
        Self::default().writer(writer)
    }

    pub fn build(self) -> Result<ExcelWriter, ExcelError> {
        ExcelWriter::new(self.write_workbook)
    }

    /// Default sheet (first sheet / `Sheet1`).
    pub fn sheet(self) -> Result<ExcelWriterSheetBuilder, ExcelError> {
        self.into_sheet(None, None)
    }

    pub fn sheet_with_no(self, sheet_no: u32) -> Result<ExcelWriterSheetBuilder, ExcelError> {
        self.into_sheet(Some(sheet_no), None)
    }

    pub fn sheet_with_name<S: Into<String>>(
        self,
        sheet_name: S,
    ) -> Result<ExcelWriterSheetBuilder, ExcelError> {
        self.into_sheet(None, Some(sheet_name.into()))
    }

    pub fn sheet_with_no_and_name<S: Into<String>>(
        self,
        sheet_no: u32,
        sheet_name: S,
    ) -> Result<ExcelWriterSheetBuilder, ExcelError> {
        self.into_sheet(Some(sheet_no), Some(sheet_name.into()))
    }

    fn into_sheet(
        self,
        sheet_no: Option<u32>,
        sheet_name: Option<String>,
    ) -> Result<ExcelWriterSheetBuilder, ExcelError> {
        let writer = self.build()?;
        let mut builder = ExcelWriterSheetBuilder::new(writer);
        if let Some(sheet_no) = sheet_no {
            builder.write_sheet.set_sheet_no(sheet_no);
        }
        if let Some(sheet_name) = sheet_name {
            builder.write_sheet.set_sheet_name(sheet_name);
        }
        Ok(builder)
    }
}

/// Builder bound to one sheet. `do_write` writes the data and finishes the workbook.
pub struct ExcelWriterSheetBuilder {
    excel_writer: Option<ExcelWriter>,
    write_sheet: WriteSheet,
}

impl ExcelWriterSheetBuilder {
    pub fn new(excel_writer: ExcelWriter) -> Self {
        Self {
            excel_writer: Some(excel_writer),
            write_sheet: WriteSheet::default(),
        }
    }

    pub fn sheet_no(mut self, sheet_no: u32) -> Self {
        self.write_sheet.set_sheet_no(sheet_no);
        self
    }

    pub fn sheet_name<S: Into<String>>(mut self, sheet_name: S) -> Self {
        self.write_sheet.set_sheet_name(sheet_name);
        self
    }

    pub fn build(self) -> WriteSheet {
        self.write_sheet
    }

    pub fn write_sheet(&self) -> &WriteSheet {
        &self.write_sheet
    }

    pub fn set_excel_writer(&mut self, excel_writer: ExcelWriter) {
        self.excel_writer = Some(excel_writer);
    }

    /// Writes `data` to the sheet and finishes (saves) the workbook.
    pub fn do_write<T>(mut self, data: &[T]) -> Result<(), ExcelError>
    where
        T: ExcelRow,
    {
        let mut writer = self.excel_writer.take().ok_or_else(|| {
            ExcelError::GenerateError(
                "Must use 'EasyExcel::write()' to call this method".to_owned(),
            )
        })?;
        writer.write_data(data, self.write_sheet)?;
        writer.finish()?;
        Ok(())
    }
}

impl Deref for ExcelWriterSheetBuilder {
    type Target = WriteSheet;

    fn deref(&self) -> &Self::Target {
        &self.write_sheet
    }
}

impl DerefMut for ExcelWriterSheetBuilder {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.write_sheet
    }
}

impl Default for ExcelWriterSheetBuilder {
    fn default() -> Self {
        Self {
            excel_writer: None,
            write_sheet: WriteSheet::default(),
        }
    }
}
