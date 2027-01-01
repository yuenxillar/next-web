use std::fs::File;
use std::io::Write;
use std::sync::{Arc, Mutex};

use rust_xlsxwriter::{Format, Image, Note, Url, Worksheet};

use crate::cell_data::{ImageSource, RichCell};
use crate::csv_format::{EncodingWriter, UTF8_BOM, resolve_charset};
use crate::date::DateTimeKind;
use crate::error::ExcelError;
use crate::row::{
    CellValue, ExcelRow, ExcelRowData, ExcelRowMap, ResolvedColumn, resolve_columns,
};
use crate::sheet_options::{
    ConditionalFormatSpec, DataValidationSpec, apply_conditional_format, apply_data_validation,
    parse_a1_range,
};
use crate::style::{ExcelStyle, MergeRegion};
use crate::template::{FillConfig, TemplateWorkbook};

#[cfg(feature = "xls")]
use super::xls::XlsState;
use super::{WriteSheet, WriteTarget, WriteWorkbook};

const MAX_COLUMNS: usize = 16_384;

struct SharedBuffer(Arc<Mutex<Vec<u8>>>);

impl Write for SharedBuffer {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        let mut guard = self
            .0
            .lock()
            .map_err(|_| std::io::Error::other("in-memory output buffer lock poisoned"))?;
        guard.extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// Runtime state for one `@ContentLoopMerge` column.
struct LoopMergeState {
    position: u16,
    cell_index: usize,
    extend: u32,
    each_row: u32,
    format: Option<Format>,
    open_row: Option<u32>,
    top_value: CellValue,
    count: u32,
}

struct SheetState {
    name: String,
    /// Whether the header rows / column layout have been decided.
    started: bool,
    /// Next row to write (data rows start right after the header rows).
    next_row: u32,
    /// Header names of a dynamically written sheet (`ExcelRowMap`), if any.
    dynamic_headers: Option<Arc<Vec<String>>>,
    content_row_height: Option<f64>,
    loop_merges: Vec<LoopMergeState>,
    autofilter: Option<String>,
    conditional_formats: Vec<ConditionalFormatSpec>,
    data_validations: Vec<DataValidationSpec>,
}

pub(crate) struct LoopMergeLayout {
    pub(crate) position: u16,
    pub(crate) cell_index: usize,
    pub(crate) column_index: usize,
    pub(crate) extend: u32,
    pub(crate) each_row: u32,
}

/// Per row type layout resolved once per `write_data` call (columns, per-column formats and the
/// sheet-column -> cell-index mapping), so the per-row path does no sorting or allocation for it.
pub(crate) struct StaticLayout {
    pub(crate) columns: Option<Vec<ResolvedColumn>>,
    pub(crate) formats: Option<Vec<Option<Format>>>,
    pub(crate) head_formats: Option<Vec<Option<Format>>>,
    pub(crate) placements: Option<Vec<(u16, usize)>>,
    pub(crate) head_height: Option<f64>,
    pub(crate) content_height: Option<f64>,
    pub(crate) freeze_pane: Option<(u32, u32)>,
    pub(crate) merged_regions: Vec<MergeRegion>,
    pub(crate) loop_merges: Vec<LoopMergeLayout>,
    /// Struct level header style (before column overrides); used by the `.xls` backend.
    #[cfg_attr(not(feature = "xls"), allow(dead_code))]
    pub(crate) head_style: Option<ExcelStyle>,
    /// Struct level data style (before column overrides); used by the `.xls` backend.
    #[cfg_attr(not(feature = "xls"), allow(dead_code))]
    pub(crate) content_style: Option<ExcelStyle>,
}

impl StaticLayout {
    pub(crate) fn new<T: ExcelRow>() -> Result<Self, ExcelError> {
        let columns = match T::excel_columns() {
            Some(columns) => Some(resolve_columns(columns)?),
            None => None,
        };
        let content_style = T::excel_content_style();
        let head_style = T::excel_head_style();
        let formats = columns.as_ref().map(|columns| {
            columns
                .iter()
                .map(|column| {
                    let style = merged_column_style(
                        content_style.as_ref(),
                        column.column.content_style.as_ref(),
                    );
                    match (&style, column.column.format.as_deref()) {
                        (None, None) => None,
                        (style, num_format) => Some(
                            style
                                .clone()
                                .unwrap_or_default()
                                .to_format(num_format),
                        ),
                    }
                })
                .collect()
        });
        let head_formats = columns.as_ref().map(|columns| {
            columns
                .iter()
                .map(|column| {
                    merged_column_style(head_style.as_ref(), column.column.head_style.as_ref())
                        .map(|style| style.to_format(None))
                })
                .collect()
        });
        let placements = columns.as_ref().map(|columns| {
            columns
                .iter()
                .map(|column| (column.position as u16, column.source_index))
                .collect()
        });
        let loop_merges = columns
            .as_ref()
            .map(|columns| {
                columns
                    .iter()
                    .enumerate()
                    .filter_map(|(column_index, column)| {
                        let (each_row, extend) = column.column.loop_merge?;
                        Some(LoopMergeLayout {
                            position: column.position as u16,
                            cell_index: column.source_index,
                            column_index,
                            extend,
                            each_row: each_row.max(1),
                        })
                    })
                    .collect()
            })
            .unwrap_or_default();
        Ok(Self {
            columns,
            formats,
            head_formats,
            placements,
            head_height: T::excel_head_row_height(),
            content_height: T::excel_content_row_height(),
            freeze_pane: T::excel_freeze_pane(),
            merged_regions: T::excel_merged_regions(),
            loop_merges,
            head_style,
            content_style,
        })
    }
}

/// Merge a struct level style with a field level override: field properties win, unset field
/// properties keep the struct level value.
pub(crate) fn merged_column_style(
    base: Option<&ExcelStyle>,
    override_style: Option<&ExcelStyle>,
) -> Option<ExcelStyle> {
    match (base, override_style) {
        (None, None) => None,
        (Some(base), None) => Some(base.clone()),
        (None, Some(override_style)) => Some(override_style.clone()),
        (Some(base), Some(override_style)) => Some(base.merged_with(override_style)),
    }
}

/// Low level xlsx writer wrapping `rust_xlsxwriter`.
///
/// Create it from an [`crate::write::ExcelWriterBuilder`] or directly with [`ExcelWriter::new`],
/// call [`ExcelWriter::write_data`] one or more times and finish with [`ExcelWriter::finish`].
struct CsvState {
    writer: csv::Writer<Box<dyn Write + Send>>,
    buffer_sink: Option<Arc<Mutex<Vec<u8>>>>,
    sheet_name: Option<String>,
    header_written: bool,
    dynamic_headers: Option<Vec<String>>,
}

pub struct ExcelWriter {
    workbook: rust_xlsxwriter::Workbook,
    csv: Option<CsvState>,
    #[cfg(feature = "xls")]
    xls: Option<XlsState>,
    /// Template filling backend (when built with `.with_template(...)`).
    template: Option<TemplateWorkbook>,
    target: WriteTarget,
    /// True when the workbook was created with `.streaming(true)`.
    streaming: bool,
    /// Collects bytes for an in-memory streaming workbook.
    buffer_sink: Option<Arc<Mutex<Vec<u8>>>>,
    /// True when the original target was the in-memory buffer.
    owns_buffer: bool,
    /// Sheet currently active in streaming mode (only one sheet can be written at a time).
    active_streaming_sheet: Option<usize>,
    sheets: Vec<SheetState>,
    finished: bool,
    buffer: Option<Vec<u8>>,
}

impl ExcelWriter {
    pub fn new(write_workbook: WriteWorkbook) -> Result<Self, ExcelError> {
        if let Some(source) = write_workbook.template {
            if let Some(kind) = write_workbook.excel_type {
                if kind != crate::ExcelType::Xlsx {
                    return Err(ExcelError::Unsupported(format!(
                        "writing {kind:?} with a template is not supported, only xlsx templates"
                    )));
                }
            }
            let path_is_xls = matches!(
                &write_workbook.target,
                Some(WriteTarget::Path(path))
                    if path.extension().and_then(|ext| ext.to_str()).is_some_and(|ext| ext.eq_ignore_ascii_case("xls"))
            );
            if path_is_xls {
                return Err(ExcelError::Unsupported(
                    "template filling is only supported for .xlsx output".to_owned(),
                ));
            }
            let template = TemplateWorkbook::open(source)?;
            let target = write_workbook.target.unwrap_or(WriteTarget::Buffer);
            let owns_buffer = matches!(target, WriteTarget::Buffer);
            return Ok(Self {
                workbook: rust_xlsxwriter::Workbook::new(),
                csv: None,
                #[cfg(feature = "xls")]
                xls: None,
                template: Some(template),
                target,
                streaming: false,
                buffer_sink: None,
                owns_buffer,
                active_streaming_sheet: None,
                sheets: Vec::new(),
                finished: false,
                buffer: None,
            });
        }

        let path_is_csv = matches!(
            &write_workbook.target,
            Some(WriteTarget::Path(path))
                if path.extension().and_then(|ext| ext.to_str()).is_some_and(|ext| ext.eq_ignore_ascii_case("csv"))
        );
        let path_is_xls = matches!(
            &write_workbook.target,
            Some(WriteTarget::Path(path))
                if path.extension().and_then(|ext| ext.to_str()).is_some_and(|ext| ext.eq_ignore_ascii_case("xls"))
        );
        let is_csv = match write_workbook.excel_type {
            Some(crate::ExcelType::Xlsx) | Some(crate::ExcelType::Xls) => false,
            Some(crate::ExcelType::Csv) => true,
            None => path_is_csv,
        };
        let is_xls = match write_workbook.excel_type {
            Some(crate::ExcelType::Xls) => true,
            Some(crate::ExcelType::Xlsx) | Some(crate::ExcelType::Csv) => false,
            None => path_is_xls,
        };
        #[cfg(not(feature = "xls"))]
        if is_xls {
            return Err(ExcelError::Unsupported(
                ".xls writing requires the `xls` feature: enable it in Cargo.toml (next-web-easy-excel = { version = \"0.1.0\", features = [\"xls\"] })"
                    .to_owned(),
            ));
        }
        #[cfg(feature = "xls")]
        if is_xls && write_workbook.streaming {
            return Err(ExcelError::GenerateError(
                "streaming mode is not supported for .xls output".to_owned(),
            ));
        }

        let streaming = if is_csv {
            true
        } else {
            write_workbook.streaming
        };
        let csv_format = write_workbook.csv_format;
        let charset = write_workbook.charset;
        let mut target = write_workbook.target.unwrap_or(WriteTarget::Buffer);
        let owns_buffer = matches!(target, WriteTarget::Buffer);

        if is_csv {
            csv_format.validate()?;
            let encoding = resolve_charset(charset.as_deref())?;
            if let Some(encoding) = encoding {
                if encoding.output_encoding() != encoding {
                    return Err(ExcelError::GenerateError(format!(
                        "charset `{}` cannot be used for CSV output; use UTF-8 or a legacy encoding",
                        encoding.name()
                    )));
                }
            }
            let mut buffer_sink = None;
            let mut sink: Box<dyn Write + Send> = match std::mem::replace(&mut target, WriteTarget::Buffer) {
                WriteTarget::Path(path) => {
                    if let Some(parent) = path.parent() {
                        if !parent.as_os_str().is_empty() && !parent.exists() {
                            std::fs::create_dir_all(parent)?;
                        }
                    }
                    let file = File::create(&path)?;
                    target = WriteTarget::Path(path);
                    Box::new(file)
                }
                WriteTarget::Writer(writer) => writer,
                WriteTarget::Buffer => {
                    let sink = Arc::new(Mutex::new(Vec::new()));
                    buffer_sink = Some(sink.clone());
                    Box::new(SharedBuffer(sink))
                }
            };
            match encoding {
                Some(encoding) => sink = Box::new(EncodingWriter::new(sink, encoding)),
                None => {
                    if csv_format.with_bom {
                        sink.write_all(&UTF8_BOM)?;
                    }
                }
            }
            let mut builder = csv::WriterBuilder::new();
            builder
                .has_headers(false)
                .delimiter(csv_format.delimiter)
                .quote(csv_format.quote)
                .terminator(csv_format.terminator())
                .quote_style(csv_format.csv_quote_style());
            match csv_format.escape {
                Some(escape) => {
                    builder.double_quote(false).escape(escape);
                }
                None => {
                    builder.double_quote(true);
                }
            }
            let writer = builder.from_writer(sink);
            return Ok(Self {
                workbook: rust_xlsxwriter::Workbook::new(),
                csv: Some(CsvState {
                    writer,
                    buffer_sink,
                    sheet_name: None,
                    header_written: false,
                    dynamic_headers: None,
                }),
                #[cfg(feature = "xls")]
                #[cfg(feature = "xls")]
            xls: None,
                template: None,
                target,
                streaming,
                buffer_sink: None,
                owns_buffer,
                active_streaming_sheet: None,
                sheets: Vec::new(),
                finished: false,
                buffer: None,
            });
        }

        #[cfg(feature = "xls")]
        if is_xls {
            return Ok(Self {
                workbook: rust_xlsxwriter::Workbook::new(),
                csv: None,
                xls: Some(XlsState::new()),
                template: None,
                target,
                streaming: false,
                buffer_sink: None,
                owns_buffer,
                active_streaming_sheet: None,
                sheets: Vec::new(),
                finished: false,
                buffer: None,
            });
        }

        let mut workbook = rust_xlsxwriter::Workbook::new();
        if let Some(level) = write_workbook.compression_level {
            if !(1..=9).contains(&level) {
                return Err(ExcelError::GenerateError(format!(
                    "zip compression level {level} is out of range: expected 1-9"
                )));
            }
            workbook.set_zip_compression_level(level);
        }
        let mut buffer_sink = None;

        if streaming {
            // Streaming mode must be started before any streaming worksheet is added and owns the
            // writer for the whole lifetime of the save.
            match std::mem::replace(&mut target, WriteTarget::Buffer) {
                WriteTarget::Path(path) => {
                    if let Some(parent) = path.parent() {
                        if !parent.as_os_str().is_empty() && !parent.exists() {
                            std::fs::create_dir_all(parent)?;
                        }
                    }
                    let file = File::create(&path)?;
                    workbook.save_to_writer_start(file)?;
                    target = WriteTarget::Path(path);
                }
                WriteTarget::Writer(writer) => {
                    workbook.save_to_writer_start(writer)?;
                }
                WriteTarget::Buffer => {
                    let sink = Arc::new(Mutex::new(Vec::new()));
                    workbook.save_to_writer_start(SharedBuffer(sink.clone()))?;
                    buffer_sink = Some(sink);
                }
            }
        }

        Ok(Self {
            workbook,
            csv: None,
            #[cfg(feature = "xls")]
            xls: None,
            template: None,
            target,
            streaming,
            buffer_sink,
            owns_buffer,
            active_streaming_sheet: None,
            sheets: Vec::new(),
            finished: false,
            buffer: None,
        })
    }

    /// Whether this writer streams worksheets (`rust_xlsxwriter` streaming mode).
    pub fn is_streaming(&self) -> bool {
        self.streaming
    }

    /// Write `data` to the requested sheet.
    ///
    /// * annotated structs (derived with `#[derive(ExcelRow)]`) use their `#[excel_property]`
    ///   annotations for the header row(s), column order (`index` / `order`), formats and widths
    /// * dynamic rows (`ExcelRowMap`) use the headers carried by the first row, or are written
    ///   positionally when the first row has no headers
    pub fn write_data<T>(&mut self, data: &[T], write_sheet: WriteSheet) -> Result<(), ExcelError>
    where
        T: ExcelRow,
    {
        if self.template.is_some() {
            return Err(ExcelError::GenerateError(
                "write_data is not supported on a template writer: use fill_variables / fill_list"
                    .to_owned(),
            ));
        }
        #[cfg(feature = "xls")]
        if self.xls.is_some() {
            return self
                .xls
                .as_mut()
                .expect("checked above")
                .write_data(data, &write_sheet);
        }
        if self.csv.is_some() {
            let layout = StaticLayout::new::<T>()?;
            return self.write_csv_rows(
                &write_sheet,
                &layout,
                data.iter().map(|item| item.to_excel_row()),
            );
        }
        let sheet_index = self.prepare_sheet(&write_sheet)?;
        let layout = StaticLayout::new::<T>()?;
        for item in data {
            let row = item.to_excel_row()?;
            self.write_prepared_row(sheet_index, &layout, row)?;
        }
        Ok(())
    }

    /// Like [`ExcelWriter::write_data`] but consumes the rows, moving string fields into the
    /// worksheet instead of cloning them. Useful for large exports where rows are produced on the
    /// fly (database cursor, query stream, ...).
    pub fn write_data_owned<T, I>(
        &mut self,
        data: I,
        write_sheet: WriteSheet,
    ) -> Result<(), ExcelError>
    where
        T: ExcelRow,
        I: IntoIterator<Item = T>,
    {
        if self.template.is_some() {
            return Err(ExcelError::GenerateError(
                "write_data is not supported on a template writer: use fill_variables / fill_list"
                    .to_owned(),
            ));
        }
        #[cfg(feature = "xls")]
        if self.xls.is_some() {
            return self
                .xls
                .as_mut()
                .expect("checked above")
                .write_data_owned(data, &write_sheet);
        }
        if self.csv.is_some() {
            let layout = StaticLayout::new::<T>()?;
            return self.write_csv_rows(
                &write_sheet,
                &layout,
                data.into_iter().map(|item| item.to_excel_row_owned()),
            );
        }
        let sheet_index = self.prepare_sheet(&write_sheet)?;
        let layout = StaticLayout::new::<T>()?;
        for item in data {
            let row = item.to_excel_row_owned()?;
            self.write_prepared_row(sheet_index, &layout, row)?;
        }
        Ok(())
    }

    fn template_mut(&mut self) -> Result<&mut TemplateWorkbook, ExcelError> {
        self.template.as_mut().ok_or_else(|| {
            ExcelError::GenerateError(
                "template filling requires the writer to be built with `.with_template(...)`"
                    .to_owned(),
            )
        })
    }

    /// Fill `{variable}` placeholders on the first sheet with values from `data` (Fesod `fill`
    /// with a map). A cell containing only one placeholder receives the value with its original
    /// type (number / bool / date); cells mixing literal text and placeholders become text.
    pub fn fill_variables(&mut self, data: &ExcelRowMap) -> Result<(), ExcelError> {
        self.fill_variables_with_sheet(data, &WriteSheet::default())
    }

    /// Like [`ExcelWriter::fill_variables`] but targets a specific sheet.
    pub fn fill_variables_with_sheet(
        &mut self,
        data: &ExcelRowMap,
        sheet: &WriteSheet,
    ) -> Result<(), ExcelError> {
        self.template_mut()?.fill_variables(sheet, data)
    }

    /// Fill `{.field}` list placeholders on the first sheet, repeating the template row (or block
    /// of rows) once per element (Fesod `fill` with a list).
    pub fn fill_list<T: ExcelRow>(
        &mut self,
        data: &[T],
        config: FillConfig,
    ) -> Result<(), ExcelError> {
        self.fill_list_with_sheet(data, config, &WriteSheet::default())
    }

    /// Like [`ExcelWriter::fill_list`] but targets a specific sheet.
    pub fn fill_list_with_sheet<T: ExcelRow>(
        &mut self,
        data: &[T],
        config: FillConfig,
        sheet: &WriteSheet,
    ) -> Result<(), ExcelError> {
        self.template_mut()?.fill_list(sheet, None, data, &config)
    }

    /// Fill `{prefix.field}` placeholders on the first sheet (the prefixed form of
    /// [`ExcelWriter::fill_list`]).
    pub fn fill_list_prefixed<T: ExcelRow>(
        &mut self,
        prefix: &str,
        data: &[T],
        config: FillConfig,
    ) -> Result<(), ExcelError> {
        self.fill_list_prefixed_with_sheet(prefix, data, config, &WriteSheet::default())
    }

    /// Like [`ExcelWriter::fill_list_prefixed`] but targets a specific sheet.
    pub fn fill_list_prefixed_with_sheet<T: ExcelRow>(
        &mut self,
        prefix: &str,
        data: &[T],
        config: FillConfig,
        sheet: &WriteSheet,
    ) -> Result<(), ExcelError> {
        self.template_mut()?
            .fill_list(sheet, Some(prefix), data, &config)
    }

    fn write_csv_rows<I>(
        &mut self,
        write_sheet: &WriteSheet,
        layout: &StaticLayout,
        rows: I,
    ) -> Result<(), ExcelError>
    where
        I: IntoIterator<Item = Result<ExcelRowData, ExcelError>>,
    {
        let csv = self.csv.as_mut().ok_or_else(|| {
            ExcelError::GenerateError("not a CSV writer".to_owned())
        })?;

        if let Some(name) = write_sheet.get_sheet_name() {
            match &csv.sheet_name {
                Some(existing) if existing != name => {
                    return Err(ExcelError::GenerateError(format!(
                        "CSV output supports a single sheet (already writing '{existing}')"
                    )));
                }
                None => csv.sheet_name = Some(name.to_owned()),
                _ => {}
            }
        } else if write_sheet.get_sheet_no().is_some_and(|no| no > 0) {
            return Err(ExcelError::GenerateError(
                "CSV output supports a single sheet".to_owned(),
            ));
        }

        if let Some(columns) = layout.columns.as_deref() {
            if !csv.header_written {
                let headers: Vec<String> = columns
                    .iter()
                    .map(|column| column.column.name().to_owned())
                    .collect();
                csv.writer.write_record(&headers)?;
                csv.header_written = true;
            }
        }

        for row in rows {
            let row = row?;
            if let Some(columns) = layout.columns.as_deref() {
                let record: Vec<String> = columns
                    .iter()
                    .map(|column| {
                        row.cells
                            .get(column.source_index)
                            .map(csv_cell_text)
                            .unwrap_or_default()
                    })
                    .collect();
                csv.writer.write_record(&record)?;
            } else {
                if !csv.header_written {
                    if let Some(headers) = row.headers.as_ref().filter(|h| !h.is_empty()) {
                        csv.writer.write_record(headers.iter().map(String::as_str))?;
                        csv.dynamic_headers = Some(headers.as_ref().clone());
                    }
                    csv.header_written = true;
                }
                let record: Vec<String> = match &csv.dynamic_headers {
                    Some(headers) => headers
                        .iter()
                        .map(|header| {
                            let index = row
                                .headers
                                .as_ref()
                                .and_then(|row_headers| row_headers.iter().position(|h| h == header));
                            index
                                .and_then(|index| row.cells.get(index))
                                .map(csv_cell_text)
                                .unwrap_or_default()
                        })
                        .collect(),
                    None => row.cells.iter().map(csv_cell_text).collect(),
                };
                csv.writer.write_record(&record)?;
            }
        }
        Ok(())
    }

    /// Validate the target sheet (creating it if needed) and enforce streaming sheet order.
    fn prepare_sheet(&mut self, write_sheet: &WriteSheet) -> Result<usize, ExcelError> {
        let previous = self.active_streaming_sheet;
        let existing_target = self.resolve_existing_sheet(write_sheet);
        if let Some(prev) = previous {
            if existing_target != Some(prev) {
                self.close_loop_merges(prev)?;
            }
        }

        let sheet_index = self.ensure_sheet(write_sheet)?;

        if !self.sheets[sheet_index].started {
            let state = &mut self.sheets[sheet_index];
            state.autofilter = write_sheet.get_autofilter().map(str::to_owned);
            state.conditional_formats = write_sheet.get_conditional_formats().to_vec();
            state.data_validations = write_sheet.get_data_validations().to_vec();
        }

        if self.streaming && self.active_streaming_sheet != Some(sheet_index) {
            return Err(ExcelError::GenerateError(
                "streaming mode writes one sheet at a time in order: finish the current sheet instead of writing back to an earlier one"
                    .to_owned(),
            ));
        }

        self.active_streaming_sheet = Some(sheet_index);
        Ok(sheet_index)
    }

    fn resolve_existing_sheet(&self, write_sheet: &WriteSheet) -> Option<usize> {
        if let Some(name) = write_sheet.get_sheet_name() {
            return self.sheets.iter().position(|sheet| sheet.name == name);
        }
        let index = write_sheet.get_sheet_no().map(|no| no as usize).unwrap_or(0);
        if index < self.sheets.len() {
            Some(index)
        } else {
            None
        }
    }

    fn write_prepared_row(
        &mut self,
        sheet_index: usize,
        layout: &StaticLayout,
        row: ExcelRowData,
    ) -> Result<(), ExcelError> {
        if !self.sheets[sheet_index].started {
            self.start_sheet(sheet_index, layout, &row)?;
        }
        self.write_row(
            sheet_index,
            layout.placements.as_deref(),
            layout.formats.as_deref(),
            row,
        )
    }

    #[cfg_attr(not(feature = "xls"), allow(dead_code))]
    fn write_finished_bytes(&mut self, bytes: &[u8]) -> Result<(), ExcelError> {
        match &mut self.target {
            WriteTarget::Path(path) => {
                if let Some(parent) = path.parent() {
                    if !parent.as_os_str().is_empty() && !parent.exists() {
                        std::fs::create_dir_all(parent)?;
                    }
                }
                std::fs::write(&*path, bytes)?;
            }
            WriteTarget::Writer(writer) => {
                writer.write_all(bytes)?;
                writer.flush()?;
            }
            WriteTarget::Buffer => {
                self.buffer = Some(bytes.to_vec());
            }
        }
        Ok(())
    }

    /// Save/finish the workbook. Calling it more than once is a no-op.
    pub fn finish(&mut self) -> Result<(), ExcelError> {
        if self.finished {
            return Ok(());
        }
        self.finished = true;

        if let Some(template) = self.template.as_mut() {
            let bytes = template.finish()?;
            match &mut self.target {
                WriteTarget::Path(path) => {
                    if let Some(parent) = path.parent() {
                        if !parent.as_os_str().is_empty() && !parent.exists() {
                            std::fs::create_dir_all(parent)?;
                        }
                    }
                    std::fs::write(&*path, &bytes)?;
                }
                WriteTarget::Writer(writer) => {
                    writer.write_all(&bytes)?;
                    writer.flush()?;
                }
                WriteTarget::Buffer => {
                    self.buffer = Some(bytes);
                }
            }
            return Ok(());
        }

        #[cfg(feature = "xls")]
        if let Some(mut xls) = self.xls.take() {
            let bytes = xls.finish()?;
            self.write_finished_bytes(&bytes)?;
            return Ok(());
        }

        if let Some(mut csv_state) = self.csv.take() {
            csv_state.writer.flush()?;
            drop(csv_state.writer);
            if let Some(sink) = &csv_state.buffer_sink {
                let guard = sink
                    .lock()
                    .map_err(|_| ExcelError::CommonError("buffer lock poisoned".to_owned()))?;
                self.buffer = Some(guard.clone());
            }
            return Ok(());
        }

        if let Some(active) = self.active_streaming_sheet.take() {
            self.close_loop_merges(active)?;
        }

        if self.streaming {
            self.workbook.save_to_writer_finish()?;
            if let Some(sink) = &self.buffer_sink {
                let guard = sink
                    .lock()
                    .map_err(|_| ExcelError::CommonError("buffer lock poisoned".to_owned()))?;
                self.buffer = Some(guard.clone());
            }
            return Ok(());
        }

        match &mut self.target {
            WriteTarget::Path(path) => {
                if let Some(parent) = path.parent() {
                    if !parent.as_os_str().is_empty() && !parent.exists() {
                        std::fs::create_dir_all(parent)?;
                    }
                }
                self.workbook.save(&*path)?;
            }
            WriteTarget::Writer(writer) => {
                self.workbook.save_to_writer(writer.as_mut())?;
            }
            WriteTarget::Buffer => {
                self.buffer = Some(self.workbook.save_to_buffer()?);
            }
        }

        Ok(())
    }

    /// Close the last (possibly partial) block of every `@ContentLoopMerge` column on a sheet.
    fn close_loop_merges(&mut self, sheet_index: usize) -> Result<(), ExcelError> {
        let Some(state) = self.sheets.get_mut(sheet_index) else {
            return Ok(());
        };
        let mut pending = Vec::new();
        for lm in &mut state.loop_merges {
            if let Some(start) = lm.open_row.take() {
                let count = lm.count;
                lm.count = 0;
                let top = std::mem::replace(&mut lm.top_value, CellValue::Empty);
                if count > 0 {
                    let last = start + count - 1;
                    if last > start || lm.extend > 0 {
                        pending.push((
                            start,
                            last,
                            lm.position,
                            lm.extend,
                            lm.format.clone(),
                            top,
                        ));
                    }
                }
            }
        }

        for (start, last, position, extend, format, top) in pending {
            let region = MergeRegion::new(
                start,
                last,
                position as u32,
                position as u32 + extend,
            );
            self.apply_merge(sheet_index, region, format.as_ref(), Some((position, top)))?;
        }
        Ok(())
    }

    /// Merge a region and restore the top-left value (in standard mode `merge_range` overwrites
    /// it; in streaming mode earlier rows are ignored by the worksheet, which preserves it).
    fn apply_merge(
        &mut self,
        sheet_index: usize,
        region: MergeRegion,
        format: Option<&Format>,
        restore: Option<(u16, CellValue)>,
    ) -> Result<(), ExcelError> {
        if region.last_row < region.first_row || region.last_col < region.first_col {
            return Ok(());
        }
        if region.first_row == region.last_row && region.first_col == region.last_col {
            if let Some((col, value)) = restore {
                let worksheet = self.workbook.worksheet_from_index(sheet_index)?;
                write_cell(worksheet, region.first_row, col, value, format)?;
            }
            return Ok(());
        }

        {
            let default_format = Format::new();
            let merge_format = format.unwrap_or(&default_format);
            let worksheet = self.workbook.worksheet_from_index(sheet_index)?;
            worksheet.merge_range(
                region.first_row,
                region.first_col as u16,
                region.last_row,
                region.last_col as u16,
                "",
                merge_format,
            )?;
        }
        if let Some((col, value)) = restore {
            let worksheet = self.workbook.worksheet_from_index(sheet_index)?;
            write_cell(worksheet, region.first_row, col, value, format)?;
        }
        Ok(())
    }

    /// Consume the writer and return the xlsx bytes (only valid for the in-memory/buffer target).
    pub fn finish_to_bytes(mut self) -> Result<Vec<u8>, ExcelError> {
        if !self.owns_buffer {
            return Err(ExcelError::Unsupported(
                "finish_to_bytes requires the writer to be built without a file path/target"
                    .to_owned(),
            ));
        }
        self.finish()?;
        Ok(self.buffer.take().unwrap_or_default())
    }

    /// The serialized bytes after [`ExcelWriter::finish`] for an in-memory workbook.
    pub fn buffer(&self) -> Option<&[u8]> {
        self.buffer.as_deref()
    }

    fn add_worksheet(&mut self, name: &str) -> Result<(), ExcelError> {
        if self.streaming {
            let worksheet = self.workbook.add_worksheet_with_streaming()?;
            worksheet.set_name(name)?;
        } else {
            let worksheet = self.workbook.add_worksheet();
            worksheet.set_name(name)?;
        }
        Ok(())
    }

    fn ensure_sheet(&mut self, write_sheet: &WriteSheet) -> Result<usize, ExcelError> {
        if let Some(name) = write_sheet.get_sheet_name() {
            if let Some(index) = self.sheets.iter().position(|s| s.name == name) {
                return Ok(index);
            }

            self.add_worksheet(name)?;
            self.sheets.push(SheetState {
                name: name.to_owned(),
                started: false,
                next_row: 0,
                dynamic_headers: None,
                content_row_height: None,
                loop_merges: Vec::new(),
                autofilter: None,
                conditional_formats: Vec::new(),
                data_validations: Vec::new(),
            });
            let index = self.sheets.len() - 1;
            if self.streaming {
                self.active_streaming_sheet = Some(index);
            }
            return Ok(index);
        }

        // No sheet name: `sheet_no` picks the 0-based sheet index, defaulting to the first sheet
        // (so repeated `write_data(data, WriteSheet::default())` calls append to the same sheet).
        let target_index = write_sheet.get_sheet_no().map(|no| no as usize).unwrap_or(0);

        while self.sheets.len() <= target_index {
            let name = format!("Sheet{}", self.sheets.len() + 1);
            self.add_worksheet(&name)?;
            self.sheets.push(SheetState {
                name,
                started: false,
                next_row: 0,
                dynamic_headers: None,
                content_row_height: None,
                loop_merges: Vec::new(),
                autofilter: None,
                conditional_formats: Vec::new(),
                data_validations: Vec::new(),
            });
            if self.streaming {
                self.active_streaming_sheet = Some(self.sheets.len() - 1);
            }
        }

        Ok(target_index)
    }

    fn start_sheet(
        &mut self,
        sheet_index: usize,
        layout: &StaticLayout,
        first_row: &ExcelRowData,
    ) -> Result<(), ExcelError> {
        let static_columns = layout.columns.as_deref();
        let header_rows = if let Some(columns) = static_columns {
            columns
                .iter()
                .map(|col| col.column.headers.len().max(1) as u32)
                .max()
                .unwrap_or(1)
        } else {
            match &first_row.headers {
                Some(headers) if !headers.is_empty() => {
                    if headers.len() > MAX_COLUMNS {
                        return Err(ExcelError::GenerateError(format!(
                            "too many columns: {} exceeds the Excel limit of {MAX_COLUMNS}",
                            headers.len()
                        )));
                    }
                    1
                }
                _ => 0,
            }
        };

        let autofilter = self.sheets[sheet_index].autofilter.clone();
        let conditional_formats = self.sheets[sheet_index].conditional_formats.clone();
        let data_validations = self.sheets[sheet_index].data_validations.clone();

        {
            let worksheet = self.workbook.worksheet_from_index(sheet_index)?;

            if let Some(columns) = static_columns {
                // Layout settings must come before any cell data (required by streaming mode).
                for col in columns {
                    if let Some(width) = col.column.width {
                        worksheet.set_column_width(col.position as u16, width)?;
                    }
                }
                if let Some(height) = layout.head_height {
                    for row in 0..header_rows {
                        worksheet.set_row_height(row, height)?;
                    }
                }
            }

            if let Some((row, col)) = layout.freeze_pane {
                worksheet.set_freeze_panes(row, col as u16)?;
            }

            // Sheet options must be configured before any cell data (streaming mode ordering).
            if let Some(range) = &autofilter {
                let (first_row, first_col, last_row, last_col) = parse_a1_range(range)?;
                worksheet.autofilter(
                    first_row,
                    first_col as u16,
                    last_row,
                    last_col as u16,
                )?;
            }
            for spec in &conditional_formats {
                apply_conditional_format(worksheet, spec)?;
            }
            for spec in &data_validations {
                apply_data_validation(worksheet, spec)?;
            }

            // Absolute merge regions are pre-merged before data is written, so headers/data
            // overwrite the covered cells afterwards.
            {
                let default_format = Format::new();
                for region in &layout.merged_regions {
                    if region.first_row == region.last_row
                        && region.first_col == region.last_col
                    {
                        continue;
                    }
                    worksheet.merge_range(
                        region.first_row,
                        region.first_col as u16,
                        region.last_row,
                        region.last_col as u16,
                        "",
                        &default_format,
                    )?;
                }
            }

            if let Some(columns) = static_columns {
                // Headers are written row-major so streaming row order stays increasing.
                for row in 0..header_rows {
                    for (column_index, col) in columns.iter().enumerate() {
                        let depth = col.column.headers.len().max(1) as u32;
                        let offset = header_rows - depth;
                        if row < offset {
                            continue;
                        }
                        let level = (row - offset) as usize;
                        if let Some(header) = col.column.headers.get(level) {
                            if !header.is_empty() {
                                let format = layout
                                    .head_formats
                                    .as_ref()
                                    .and_then(|formats| formats.get(column_index))
                                    .and_then(|format| format.as_ref());
                                match format {
                                    Some(format) => {
                                        worksheet.write_string_with_format(
                                            row,
                                            col.position as u16,
                                            header.as_str(),
                                            format,
                                        )?;
                                    }
                                    None => {
                                        worksheet.write_string(
                                            row,
                                            col.position as u16,
                                            header.as_str(),
                                        )?;
                                    }
                                }
                            }
                        }
                    }
                }
            } else if let Some(headers) = first_row.headers.as_ref() {
                if !headers.is_empty() {
                    for (position, header) in headers.iter().enumerate() {
                        worksheet.write_string(0, position as u16, header.as_str())?;
                    }
                }
            }
        }

        let dynamic_headers = if static_columns.is_some() {
            None
        } else {
            first_row.headers.as_ref().filter(|h| !h.is_empty()).cloned()
        };
        let loop_merges = layout
            .loop_merges
            .iter()
            .map(|lm| LoopMergeState {
                position: lm.position,
                cell_index: lm.cell_index,
                extend: lm.extend,
                each_row: lm.each_row,
                format: layout
                    .formats
                    .as_ref()
                    .and_then(|formats| formats.get(lm.column_index))
                    .and_then(|format| format.clone()),
                open_row: None,
                top_value: CellValue::Empty,
                count: 0,
            })
            .collect();

        let state = &mut self.sheets[sheet_index];
        state.dynamic_headers = dynamic_headers;
        state.started = true;
        state.next_row = header_rows;
        state.content_row_height = layout.content_height;
        state.loop_merges = loop_merges;
        Ok(())
    }

    fn write_row(
        &mut self,
        sheet_index: usize,
        static_placements: Option<&[(u16, usize)]>,
        static_formats: Option<&[Option<Format>]>,
        row: ExcelRowData,
    ) -> Result<(), ExcelError> {
        let row_index = self.sheets[sheet_index].next_row;
        let content_height = self.sheets[sheet_index].content_row_height;
        let ExcelRowData {
            headers: row_headers,
            mut cells,
        } = row;

        // Remember the top-left value of each loop-merge block that starts on this row and
        // collect the cells covered by a merge so they are not written (only the top-left cell
        // of a merged range carries a value, exactly as Excel displays it).
        let mut skip_ranges: Vec<(u16, u16)> = Vec::new();
        for lm in &mut self.sheets[sheet_index].loop_merges {
            if lm.open_row.is_none() {
                lm.top_value = cells.get(lm.cell_index).cloned().unwrap_or(CellValue::Empty);
                lm.open_row = Some(row_index);
                lm.count = 0;
                if lm.extend > 0 {
                    skip_ranges.push((lm.position + 1, lm.position + lm.extend as u16));
                }
            } else {
                skip_ranges.push((lm.position, lm.position + lm.extend as u16));
            }
        }

        {
            let worksheet = self.workbook.worksheet_from_index(sheet_index)?;
            if let Some(height) = content_height {
                worksheet.set_row_height(row_index, height)?;
            }

            if let Some(placements) = static_placements {
                // Mapping and formats are already resolved per column: no per-row allocation.
                for (column_index, &(position, cell_index)) in placements.iter().enumerate() {
                    if cell_index >= cells.len() {
                        continue;
                    }
                    if skip_ranges
                        .iter()
                        .any(|&(start, end)| position >= start && position <= end)
                    {
                        continue;
                    }
                    let format = static_formats
                        .and_then(|formats| formats.get(column_index))
                        .and_then(|format| format.as_ref());
                    // Move the cell value out so strings go straight into the worksheet without a
                    // second copy.
                    let cell = std::mem::replace(&mut cells[cell_index], CellValue::Empty);
                    write_cell(worksheet, row_index, position, cell, format)?;
                }
            } else {
                let sheet_headers = self.sheets[sheet_index].dynamic_headers.as_deref();
                match (sheet_headers, row_headers.as_deref()) {
                    (Some(sheet_headers), Some(row_headers)) => {
                        for (cell_index, header) in row_headers.iter().enumerate() {
                            if cell_index >= cells.len() {
                                continue;
                            }
                            if let Some(position) =
                                sheet_headers.iter().position(|candidate| candidate == header)
                            {
                                let cell =
                                    std::mem::replace(&mut cells[cell_index], CellValue::Empty);
                                write_cell(worksheet, row_index, position as u16, cell, None)?;
                            }
                        }
                    }
                    _ => {
                        for (cell_index, slot) in cells.iter_mut().enumerate() {
                            let cell = std::mem::replace(slot, CellValue::Empty);
                            write_cell(worksheet, row_index, cell_index as u16, cell, None)?;
                        }
                    }
                }
            }
        }

        // Advance loop-merge blocks and close the ones that just completed.
        let closing: Vec<(u32, u32, u16, u32, Option<Format>, CellValue)> = {
            let state = &mut self.sheets[sheet_index];
            let mut out = Vec::new();
            for lm in &mut state.loop_merges {
                if let Some(start) = lm.open_row {
                    lm.count += 1;
                    if lm.count >= lm.each_row {
                        let top = std::mem::replace(&mut lm.top_value, CellValue::Empty);
                        let format = lm.format.clone();
                        lm.open_row = None;
                        lm.count = 0;
                        if row_index > start || lm.extend > 0 {
                            out.push((start, row_index, lm.position, lm.extend, format, top));
                        }
                    }
                }
            }
            out
        };
        for (start, last, position, extend, format, top) in closing {
            let region = MergeRegion::new(start, last, position as u32, position as u32 + extend);
            self.apply_merge(sheet_index, region, format.as_ref(), Some((position, top)))?;
        }

        self.sheets[sheet_index].next_row = self.sheets[sheet_index].next_row.saturating_add(1);
        Ok(())
    }
}

fn csv_cell_text(cell: &CellValue) -> String {
    match cell {
        CellValue::Empty => String::new(),
        CellValue::Rich(rich) => csv_cell_text(&rich.value),
        other => other.to_string(),
    }
}

fn default_datetime_format(kind: DateTimeKind) -> &'static Format {
    static DATE: std::sync::OnceLock<Format> = std::sync::OnceLock::new();
    static TIME: std::sync::OnceLock<Format> = std::sync::OnceLock::new();
    static DATETIME: std::sync::OnceLock<Format> = std::sync::OnceLock::new();
    let slot = match kind {
        DateTimeKind::Date => &DATE,
        DateTimeKind::Time => &TIME,
        DateTimeKind::DateTime => &DATETIME,
    };
    slot.get_or_init(|| Format::new().set_num_format(kind.default_format()))
}

fn write_cell(
    worksheet: &mut Worksheet,
    row: u32,
    col: u16,
    cell: CellValue,
    format: Option<&Format>,
) -> Result<(), ExcelError> {
    match cell {
        CellValue::Empty => {
            if let Some(format) = format {
                worksheet.write_blank(row, col, format)?;
            }
            Ok(())
        }
        CellValue::String(value) => {
            match format {
                Some(format) => {
                    worksheet.write_string_with_format(row, col, value, format)?;
                }
                None => {
                    worksheet.write_string(row, col, value)?;
                }
            }
            Ok(())
        }
        CellValue::Number(value) => {
            if !value.is_finite() {
                let text = value.to_string();
                match format {
                    Some(format) => {
                        worksheet.write_string_with_format(row, col, text, format)?;
                    }
                    None => {
                        worksheet.write_string(row, col, text)?;
                    }
                }
                return Ok(());
            }
            match format {
                Some(format) => {
                    worksheet.write_number_with_format(row, col, value, format)?;
                }
                None => {
                    worksheet.write_number(row, col, value)?;
                }
            }
            Ok(())
        }
        CellValue::Bool(value) => {
            match format {
                Some(format) => {
                    worksheet.write_boolean_with_format(row, col, value, format)?;
                }
                None => {
                    worksheet.write_boolean(row, col, value)?;
                }
            }
            Ok(())
        }
        CellValue::DateTime { serial, kind } => {
            let format = format.unwrap_or_else(|| default_datetime_format(kind));
            worksheet.write_number_with_format(row, col, serial, format)?;
            Ok(())
        }
        CellValue::Rich(rich) => write_rich_cell(worksheet, row, col, *rich, format),
        CellValue::Formula { formula, .. } => {
            match format {
                Some(format) => {
                    worksheet.write_formula_with_format(row, col, formula.as_str(), format)?;
                }
                None => {
                    worksheet.write_formula(row, col, formula.as_str())?;
                }
            }
            Ok(())
        }
    }
}

fn write_rich_cell(
    worksheet: &mut Worksheet,
    row: u32,
    col: u16,
    rich: RichCell,
    format: Option<&Format>,
) -> Result<(), ExcelError> {
    let RichCell {
        value,
        formula,
        hyperlink,
        note,
        image,
    } = rich;

    if let Some(formula) = formula {
        match format {
            Some(format) => {
                worksheet.write_formula_with_format(row, col, formula.as_str(), format)?;
            }
            None => {
                worksheet.write_formula(row, col, formula.as_str())?;
            }
        }
    } else if let Some(link) = hyperlink {
        let text = link.text.or_else(|| match &value {
            CellValue::String(text) if !text.is_empty() => Some(text.clone()),
            _ => None,
        });
        let mut url = Url::new(link.url);
        if let Some(text) = text {
            url = url.set_text(text);
        }
        match format {
            Some(format) => {
                worksheet.write_url_with_format(row, col, url, format)?;
            }
            None => {
                worksheet.write_url(row, col, url)?;
            }
        }
    } else {
        write_cell(worksheet, row, col, value, format)?;
    }

    if let Some(note) = note {
        let note = Note::new(note);
        worksheet.insert_note(row, col, &note)?;
    }
    if let Some(image_data) = image {
        let mut image = match &image_data.source {
            ImageSource::Path(path) => Image::new(path)?,
            ImageSource::Bytes(bytes) => Image::new_from_buffer(bytes)?,
        };
        if let Some(width) = image_data.width {
            image = image.set_width(width);
        }
        if let Some(height) = image_data.height {
            image = image.set_height(height);
        }
        worksheet.insert_image(row, col, &image)?;
    }
    Ok(())
}
