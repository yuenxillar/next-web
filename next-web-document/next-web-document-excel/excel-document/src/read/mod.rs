mod reader;
mod xlsx_stream;

pub use reader::ExcelReader;

use std::fs::File;
use std::io::{Cursor, Read, Seek};
use std::marker::PhantomData;
use std::path::{Path, PathBuf};

use crate::csv_format::CsvFormat;
use crate::enums::ExcelType;
use crate::error::ExcelError;
use crate::row::{ExcelRow, ExcelRowMap};

/// Context passed to [`ReadListener`] callbacks.
#[derive(Debug, Clone, Default)]
pub struct AnalysisContext {
    sheet_index: usize,
    sheet_name: String,
    row_index: u64,
    custom: Option<String>,
}

impl AnalysisContext {
    /// 0-based index of the sheet currently being read.
    pub fn sheet_index(&self) -> usize {
        self.sheet_index
    }

    /// Name of the sheet currently being read.
    pub fn sheet_name(&self) -> &str {
        self.sheet_name.as_str()
    }

    /// 0-based absolute row index of the current row in the sheet.
    pub fn row_index(&self) -> u64 {
        self.row_index
    }

    pub fn custom(&self) -> Option<&str> {
        self.custom.as_deref()
    }

    pub fn set_custom(&mut self, custom: impl Into<String>) {
        self.custom = Some(custom.into());
    }
}

/// Receives each deserialized row while reading.
pub trait ReadListener<T> {
    /// Called when reading fails. Returning `Ok(())` marks the error as handled.
    fn on_error(
        &mut self,
        error: ExcelError,
        _context: &mut AnalysisContext,
    ) -> Result<(), ExcelError> {
        Err(error)
    }

    /// Called once per data row.
    fn invoke(&mut self, data: &T, context: &mut AnalysisContext) -> Result<(), ExcelError>;

    /// Called once after all requested sheets have been read.
    fn do_after_all_analysed(&mut self, _context: &mut AnalysisContext) {}
}

/// Shorthand for a seekable input stream (file, `Cursor`, temp file, ...).
pub trait ReadSeek: Read + Seek {}
impl<T: Read + Seek> ReadSeek for T {}

/// Which sheet to read and how many rows/header rows to expect.
pub struct ReadSheet<T> {
    sheet_no: Option<u32>,
    sheet_name: Option<String>,
    /// Skip the first N data rows (0-based offset), useful for range reading.
    start_row: Option<u32>,
    num_rows: Option<u32>,
    head_row_number: Option<u32>,
    _marker: PhantomData<fn() -> T>,
}

impl<T> Clone for ReadSheet<T> {
    fn clone(&self) -> Self {
        Self {
            sheet_no: self.sheet_no,
            sheet_name: self.sheet_name.clone(),
            start_row: self.start_row,
            num_rows: self.num_rows,
            head_row_number: self.head_row_number,
            _marker: PhantomData,
        }
    }
}

impl<T> Default for ReadSheet<T> {
    fn default() -> Self {
        Self {
            sheet_no: None,
            sheet_name: None,
            start_row: None,
            num_rows: None,
            head_row_number: None,
            _marker: PhantomData,
        }
    }
}

impl<T> ReadSheet<T> {
    pub fn new(sheet_no: u32, sheet_name: impl Into<String>, num_rows: u32) -> Self {
        Self {
            sheet_no: Some(sheet_no),
            sheet_name: Some(sheet_name.into()),
            start_row: None,
            num_rows: Some(num_rows),
            head_row_number: None,
            _marker: PhantomData,
        }
    }

    pub fn with_sheet_no(sheet_no: u32) -> Self {
        Self {
            sheet_no: Some(sheet_no),
            ..Self::default()
        }
    }

    pub fn with_sheet_no_and_sheet_name(sheet_no: u32, sheet_name: impl Into<String>) -> Self {
        Self {
            sheet_no: Some(sheet_no),
            sheet_name: Some(sheet_name.into()),
            ..Self::default()
        }
    }

    pub fn get_sheet_no(&self) -> Option<u32> {
        self.sheet_no
    }

    pub fn get_sheet_name(&self) -> Option<&str> {
        self.sheet_name.as_deref()
    }

    pub fn get_start_row(&self) -> Option<u32> {
        self.start_row
    }

    pub fn get_num_rows(&self) -> Option<u32> {
        self.num_rows
    }

    pub fn get_head_row_number(&self) -> Option<u32> {
        self.head_row_number
    }

    pub fn set_sheet_no(&mut self, sheet_no: u32) {
        self.sheet_no = Some(sheet_no);
    }

    pub fn set_sheet_name(&mut self, sheet_name: impl Into<String>) {
        self.sheet_name = Some(sheet_name.into());
    }

    pub fn set_start_row(&mut self, start_row: u32) {
        self.start_row = Some(start_row);
    }

    pub fn set_num_rows(&mut self, num_rows: u32) {
        self.num_rows = Some(num_rows);
    }

    pub fn set_head_row_number(&mut self, head_row_number: u32) {
        self.head_row_number = Some(head_row_number);
    }
}

pub(crate) enum ReadSource {
    Path(PathBuf),
    Bytes(Vec<u8>),
    /// Non-seekable stream: will be buffered into memory before parsing.
    Reader(Box<dyn Read>),
    /// Seekable stream (file, temp file, cursor): parsed in place without loading everything.
    Seekable(Box<dyn ReadSeek>),
}

impl ReadSource {
    /// Turn the configured source into a seekable reader.
    fn open(self) -> Result<Box<dyn ReadSeek>, ExcelError> {
        match self {
            ReadSource::Path(path) => Ok(Box::new(File::open(path)?)),
            ReadSource::Bytes(bytes) => Ok(Box::new(Cursor::new(bytes))),
            ReadSource::Seekable(reader) => Ok(reader),
            // A non-seekable stream (HTTP body, pipe, ...) has to be buffered first.
            ReadSource::Reader(mut reader) => {
                let mut bytes = Vec::new();
                reader.read_to_end(&mut bytes)?;
                Ok(Box::new(Cursor::new(bytes)))
            }
        }
    }
}

/// Workbook level options for reading.
pub struct ReadWorkbook<T> {
    pub(crate) source: Option<ReadSource>,
    pub(crate) excel_type: Option<ExcelType>,
    /// Number of header rows. `None` uses the default (header depth of the row type, or 1).
    pub(crate) head_row_number: Option<u32>,
    /// Skip the first N data rows (0-based offset).
    pub(crate) start_row: Option<u32>,
    pub(crate) num_rows: Option<u32>,
    /// Skip rows where every cell is empty, default true.
    pub(crate) ignore_empty_row: bool,
    pub(crate) listeners: Vec<Box<dyn ReadListener<T>>>,
    pub(crate) custom_object: Option<T>,
    pub(crate) charset: Option<String>,
    /// CSV dialect options used when reading CSV input.
    pub(crate) csv_format: CsvFormat,
    _marker: PhantomData<fn() -> T>,
}

impl<T> Default for ReadWorkbook<T> {
    fn default() -> Self {
        Self {
            source: None,
            excel_type: None,
            head_row_number: None,
            start_row: None,
            num_rows: None,
            ignore_empty_row: true,
            listeners: Vec::new(),
            custom_object: None,
            charset: None,
            csv_format: CsvFormat::default(),
            _marker: PhantomData,
        }
    }
}

/// Builder for reading a workbook. Generic over the row type `T` (derived with
/// `#[derive(ExcelRow)]`); the default [`ExcelRowMap`] gives header-keyed dynamic rows.
pub struct ExcelReaderBuilder<T = ExcelRowMap> {
    read_workbook: ReadWorkbook<T>,
}

impl<T> ExcelReaderBuilder<T> {
    pub fn new() -> Self {
        Self {
            read_workbook: ReadWorkbook::default(),
        }
    }

    /// Force a specific file format instead of detecting it.
    pub fn excel_type(mut self, excel_type: ExcelType) -> Self {
        self.read_workbook.excel_type = Some(excel_type);
        self
    }

    /// Read from an arbitrary `Read` stream.
    pub fn reader<R>(mut self, reader: R) -> Self
    where
        R: Read + 'static,
    {
        self.read_workbook.source = Some(ReadSource::Reader(Box::new(reader)));
        self
    }

    /// Read from a file on disk. The file is streamed in place (not loaded into memory).
    pub fn file(mut self, file: File) -> Self {
        self.read_workbook.source = Some(ReadSource::Seekable(Box::new(file)));
        self
    }

    /// Read from any seekable stream (`Read + Seek`), e.g. a temp file or `Cursor`.
    /// The stream is parsed in place without buffering the whole file.
    pub fn seekable<R>(mut self, reader: R) -> Self
    where
        R: Read + Seek + 'static,
    {
        self.read_workbook.source = Some(ReadSource::Seekable(Box::new(reader)));
        self
    }

    /// Read from a file path.
    pub fn path<P: Into<PathBuf>>(mut self, path: P) -> Self {
        self.read_workbook.source = Some(ReadSource::Path(path.into()));
        self
    }

    /// Read from already loaded file bytes.
    pub fn bytes(mut self, bytes: impl Into<Vec<u8>>) -> Self {
        self.read_workbook.source = Some(ReadSource::Bytes(bytes.into()));
        self
    }

    pub fn file_with_path_name<S: AsRef<Path>>(self, path_name: S) -> Result<Self, ExcelError> {
        Ok(self.path(path_name.as_ref().to_path_buf()))
    }

    /// Skip rows whose cells are all empty. Default is `true`.
    pub fn ignore_empty_row(mut self, ignore: bool) -> Self {
        self.read_workbook.ignore_empty_row = ignore;
        self
    }

    /// Number of header rows. `0` means the sheet has no header row and rows are matched
    /// positionally using column indices (`"0"`, `"1"`, ...). Defaults to the header depth of
    /// the row type (1 unless a `#[excel_property(value = [...])]` chain is deeper).
    pub fn head_row_number(mut self, head_row_number: u32) -> Self {
        self.read_workbook.head_row_number = Some(head_row_number);
        self
    }

    /// Skip the first `start_row` data rows (0-based offset). Combine with
    /// [`Self::num_rows`] / [`ExcelReaderSheetBuilder::num_rows`] for range reading.
    pub fn start_row(mut self, start_row: u32) -> Self {
        self.read_workbook.start_row = Some(start_row);
        self
    }

    /// Maximum number of data rows to read per sheet.
    pub fn num_rows(mut self, num_rows: u32) -> Self {
        self.read_workbook.num_rows = Some(num_rows);
        self
    }

    /// Text encoding used to decode CSV input (for example `"GBK"`, `"gb18030"`, `"utf-8"`).
    ///
    /// The default is UTF-8. Unknown names make reading fail with
    /// [`ExcelError::GenerateError`]. UTF-16LE / UTF-16BE are supported for reading.
    pub fn charset<S: ToString>(mut self, charset: S) -> Self {
        self.read_workbook.charset = Some(charset.to_string());
        self
    }

    /// CSV dialect options (delimiter, quote, escape, record separator).
    pub fn csv_format(mut self, csv_format: CsvFormat) -> Self {
        self.read_workbook.csv_format = csv_format;
        self
    }

    /// A user value carried by the builder (kept for API compatibility).
    pub fn custom_object(mut self, custom_object: T) -> Self {
        self.read_workbook.custom_object = Some(custom_object);
        self
    }

    /// Register a listener that receives every row.
    pub fn register_read_listener<L>(&mut self, read_listener: L) -> &mut Self
    where
        L: ReadListener<T> + 'static,
    {
        self.read_workbook.listeners.push(Box::new(read_listener));
        self
    }

    pub fn build(self) -> Result<ExcelReader<T>, ExcelError> {
        ExcelReader::new(self.read_workbook)
    }

    /// Read all sheets, invoking the registered listeners row by row.
    pub fn do_read_all_with_listener(self) -> Result<(), ExcelError>
    where
        T: ExcelRow,
    {
        let mut reader = self.build()?;
        reader.read_all()?;
        reader.finish()
    }

    /// Read the first sheet (or `sheet_no`).
    pub fn sheet(self) -> Result<ExcelReaderSheetBuilder<T>, ExcelError> {
        self.sheet_with_details(None, None)
    }

    pub fn sheet_by_number(self, sheet_no: u32) -> Result<ExcelReaderSheetBuilder<T>, ExcelError> {
        self.sheet_with_details(Some(sheet_no), None)
    }

    pub fn sheet_by_name<S: Into<String>>(
        self,
        sheet_name: S,
    ) -> Result<ExcelReaderSheetBuilder<T>, ExcelError> {
        self.sheet_with_details(None, Some(sheet_name.into()))
    }

    pub fn sheet_with_details(
        self,
        sheet_no: Option<u32>,
        sheet_name: Option<String>,
    ) -> Result<ExcelReaderSheetBuilder<T>, ExcelError> {
        let mut builder = ExcelReaderSheetBuilder::new(self.build()?);
        if let Some(sheet_no) = sheet_no {
            builder = builder.sheet_no(sheet_no);
        }
        if let Some(sheet_name) = sheet_name {
            builder = builder.sheet_name(sheet_name);
        }
        Ok(builder)
    }
}

impl<T> Default for ExcelReaderBuilder<T> {
    fn default() -> Self {
        Self::new()
    }
}

impl<T> ExcelReaderBuilder<T>
where
    T: ExcelRow,
{
    /// Read all sheets and collect the rows into a `Vec<T>`.
    pub fn do_read_all(self) -> Result<Vec<T>, ExcelError> {
        let mut reader = self.build()?;
        reader.collect_results(true);
        reader.read_all()?;
        reader.finish()?;
        Ok(reader.take_results())
    }
}

/// Builder bound to a single sheet.
pub struct ExcelReaderSheetBuilder<T> {
    excel_reader: Option<ExcelReader<T>>,
    read_sheet: ReadSheet<T>,
}

impl<T> ExcelReaderSheetBuilder<T> {
    pub fn new(excel_reader: ExcelReader<T>) -> Self {
        Self {
            excel_reader: Some(excel_reader),
            read_sheet: ReadSheet::default(),
        }
    }

    pub fn sheet_no(mut self, sheet_no: u32) -> Self {
        self.read_sheet.set_sheet_no(sheet_no);
        self
    }

    pub fn sheet_name<S: Into<String>>(mut self, sheet_name: S) -> Self {
        self.read_sheet.set_sheet_name(sheet_name);
        self
    }

    pub fn num_rows(mut self, num_rows: u32) -> Self {
        self.read_sheet.set_num_rows(num_rows);
        self
    }

    /// Skip the first `start_row` data rows (0-based offset).
    pub fn start_row(mut self, start_row: u32) -> Self {
        self.read_sheet.set_start_row(start_row);
        self
    }

    pub fn head_row_number(mut self, head_row_number: u32) -> Self {
        self.read_sheet.set_head_row_number(head_row_number);
        self
    }

    pub fn build(self) -> ReadSheet<T> {
        self.read_sheet
    }

    /// Read the sheet, invoking the registered listeners row by row.
    pub fn do_read_with_listener(mut self) -> Result<(), ExcelError>
    where
        T: ExcelRow,
    {
        let mut reader = self.excel_reader.take().ok_or_else(|| {
            ExcelError::GenerateError(
                "Must use 'ExcelDocument::read()' to call this method".to_owned(),
            )
        })?;
        reader.read(vec![self.read_sheet])?;
        reader.finish()
    }

    /// Read the sheet and collect the rows into a `Vec<T>`.
    pub fn do_read(mut self) -> Result<Vec<T>, ExcelError>
    where
        T: ExcelRow,
    {
        let mut reader = self.excel_reader.take().ok_or_else(|| {
            ExcelError::GenerateError(
                "Must use 'ExcelDocument::read()' to call this method".to_owned(),
            )
        })?;
        reader.collect_results(true);
        reader.read(vec![self.read_sheet])?;
        reader.finish()?;
        Ok(reader.take_results())
    }
}

impl<T> Default for ExcelReaderSheetBuilder<T> {
    fn default() -> Self {
        Self {
            excel_reader: None,
            read_sheet: ReadSheet::default(),
        }
    }
}
