use std::fs::File;
use std::io::Write;
use std::sync::{Arc, Mutex};

use rust_xlsxwriter::{Format, Worksheet};

use crate::error::ExcelError;
use crate::row::{CellValue, ExcelRow, ExcelRowData, ResolvedColumn, resolve_columns};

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

struct SheetState {
    name: String,
    /// Whether the header rows / column layout have been decided.
    started: bool,
    /// Next row to write (data rows start right after the header rows).
    next_row: u32,
    /// Header names of a dynamically written sheet (`ExcelRowMap`), if any.
    dynamic_headers: Option<Arc<Vec<String>>>,
    content_row_height: Option<f64>,
}

/// Per row type layout resolved once per `write_data` call (columns, per-column formats and the
/// sheet-column -> cell-index mapping), so the per-row path does no sorting or allocation for it.
struct StaticLayout {
    columns: Option<Vec<ResolvedColumn>>,
    formats: Option<Vec<Option<Format>>>,
    placements: Option<Vec<(u16, usize)>>,
    head_height: Option<f64>,
    content_height: Option<f64>,
}

impl StaticLayout {
    fn new<T: ExcelRow>() -> Result<Self, ExcelError> {
        let columns = match T::excel_columns() {
            Some(columns) => Some(resolve_columns(columns)?),
            None => None,
        };
        let formats = columns.as_ref().map(|columns| {
            columns
                .iter()
                .map(|column| {
                    column
                        .column
                        .format
                        .as_deref()
                        .map(|format| Format::new().set_num_format(format))
                })
                .collect()
        });
        let placements = columns.as_ref().map(|columns| {
            columns
                .iter()
                .map(|column| (column.position as u16, column.source_index))
                .collect()
        });
        Ok(Self {
            columns,
            formats,
            placements,
            head_height: T::excel_head_row_height(),
            content_height: T::excel_content_row_height(),
        })
    }
}

/// Low level xlsx writer wrapping `rust_xlsxwriter`.
///
/// Create it from an [`crate::write::ExcelWriterBuilder`] or directly with [`ExcelWriter::new`],
/// call [`ExcelWriter::write_data`] one or more times and finish with [`ExcelWriter::finish`].
pub struct ExcelWriter {
    workbook: rust_xlsxwriter::Workbook,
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
        if let Some(excel_type) = write_workbook.excel_type {
            if excel_type != crate::ExcelType::Xlsx {
                return Err(ExcelError::Unsupported(format!(
                    "writing {excel_type:?} is not supported, only xlsx can be written"
                )));
            }
        }

        let streaming = write_workbook.streaming;
        let mut target = write_workbook.target.unwrap_or(WriteTarget::Buffer);
        let owns_buffer = matches!(target, WriteTarget::Buffer);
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
        let sheet_index = self.prepare_sheet(&write_sheet)?;
        let layout = StaticLayout::new::<T>()?;
        for item in data {
            let row = item.to_excel_row_owned()?;
            self.write_prepared_row(sheet_index, &layout, row)?;
        }
        Ok(())
    }

    /// Validate the target sheet (creating it if needed) and enforce streaming sheet order.
    fn prepare_sheet(&mut self, write_sheet: &WriteSheet) -> Result<usize, ExcelError> {
        let sheet_index = self.ensure_sheet(write_sheet)?;

        if self.streaming {
            match self.active_streaming_sheet {
                Some(active) if active != sheet_index => {
                    return Err(ExcelError::GenerateError(
                        "streaming mode writes one sheet at a time in order: finish the current sheet instead of writing back to an earlier one"
                            .to_owned(),
                    ));
                }
                _ => self.active_streaming_sheet = Some(sheet_index),
            }
        }

        Ok(sheet_index)
    }

    fn write_prepared_row(
        &mut self,
        sheet_index: usize,
        layout: &StaticLayout,
        row: ExcelRowData,
    ) -> Result<(), ExcelError> {
        if !self.sheets[sheet_index].started {
            self.start_sheet(
                sheet_index,
                layout.columns.as_deref(),
                &row,
                layout.head_height,
                layout.content_height,
            )?;
        }
        self.write_row(
            sheet_index,
            layout.placements.as_deref(),
            layout.formats.as_deref(),
            row,
        )
    }

    /// Save/finish the workbook. Calling it more than once is a no-op.
    pub fn finish(&mut self) -> Result<(), ExcelError> {
        if self.finished {
            return Ok(());
        }
        self.finished = true;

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
        static_columns: Option<&[ResolvedColumn]>,
        first_row: &ExcelRowData,
        head_height: Option<f64>,
        content_height: Option<f64>,
    ) -> Result<(), ExcelError> {
        let header_rows = if let Some(columns) = static_columns {
            let header_rows = columns
                .iter()
                .map(|col| col.column.headers.len().max(1) as u32)
                .max()
                .unwrap_or(1);
            {
                let worksheet = self.workbook.worksheet_from_index(sheet_index)?;

                // Layout settings must come before any cell data (required by streaming mode).
                for col in columns {
                    if let Some(width) = col.column.width {
                        worksheet.set_column_width(col.position as u16, width)?;
                    }
                }
                if let Some(height) = head_height {
                    for row in 0..header_rows {
                        worksheet.set_row_height(row, height)?;
                    }
                }

                // Headers are written row-major so streaming row order stays increasing.
                for row in 0..header_rows {
                    for col in columns {
                        let depth = col.column.headers.len().max(1) as u32;
                        let offset = header_rows - depth;
                        if row < offset {
                            continue;
                        }
                        let level = (row - offset) as usize;
                        if let Some(header) = col.column.headers.get(level) {
                            if !header.is_empty() {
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
            self.sheets[sheet_index].dynamic_headers = None;
            header_rows
        } else {
            match &first_row.headers {
                Some(headers) if !headers.is_empty() => {
                    if headers.len() > MAX_COLUMNS {
                        return Err(ExcelError::GenerateError(format!(
                            "too many columns: {} exceeds the Excel limit of {MAX_COLUMNS}",
                            headers.len()
                        )));
                    }
                    {
                        let worksheet = self.workbook.worksheet_from_index(sheet_index)?;
                        for (position, header) in headers.iter().enumerate() {
                            worksheet.write_string(0, position as u16, header.as_str())?;
                        }
                    }
                    self.sheets[sheet_index].dynamic_headers = Some(headers.clone());
                    1
                }
                _ => {
                    self.sheets[sheet_index].dynamic_headers = None;
                    0
                }
            }
        };

        let state = &mut self.sheets[sheet_index];
        state.started = true;
        state.next_row = header_rows;
        state.content_row_height = content_height;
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
        let ExcelRowData { headers: row_headers, mut cells } = row;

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

        self.sheets[sheet_index].next_row = self.sheets[sheet_index].next_row.saturating_add(1);
        Ok(())
    }
}

fn write_cell(
    worksheet: &mut Worksheet,
    row: u32,
    col: u16,
    cell: CellValue,
    format: Option<&Format>,
) -> Result<(), ExcelError> {
    match cell {
        CellValue::Empty => Ok(()),
        CellValue::String(value) => {
            worksheet.write_string(row, col, value)?;
            Ok(())
        }
        CellValue::Number(value) => {
            if !value.is_finite() {
                worksheet.write_string(row, col, value.to_string())?;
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
            worksheet.write_boolean(row, col, value)?;
            Ok(())
        }
    }
}
