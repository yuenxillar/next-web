use std::io::{Read, Seek, SeekFrom};
use std::sync::Arc;

use calamine::{Data, Range, Reader as CalamineReader, Xls};

use crate::csv_format::{CsvFormat, DecodingReader, UTF8_BOM, resolve_charset};
use crate::date::DateTimeKind;
use crate::enums::ExcelType;
use crate::error::ExcelError;
use crate::row::{CellValue, ExcelRow, ResolvedColumn, resolve_columns};

use super::xlsx_stream::{RowControl, XlsxStreamReader};
use super::{AnalysisContext, ReadListener, ReadSheet, ReadWorkbook};

/// Reads a workbook and feeds every row to the registered [`ReadListener`]s.
///
/// * `.xlsx` is parsed as a streaming zip + XML reader (one row at a time, no full sheet in memory)
/// * `.xls` is parsed with calamine
/// * `.csv` is parsed record by record from the input stream
pub struct ExcelReader<T> {
    read_workbook: ReadWorkbook<T>,
    results: Vec<T>,
    collect_results: bool,
    finished: bool,
}

impl<T> ExcelReader<T> {
    pub fn new(read_workbook: ReadWorkbook<T>) -> Result<Self, ExcelError> {
        Ok(Self {
            read_workbook,
            results: Vec::new(),
            collect_results: false,
            finished: false,
        })
    }

    /// Also keep every mapped row in memory (`take_results` returns them).
    pub fn collect_results(&mut self, collect: bool) -> &mut Self {
        self.collect_results = collect;
        self
    }

    pub fn take_results(&mut self) -> Vec<T> {
        std::mem::take(&mut self.results)
    }

    pub fn results(&self) -> &[T] {
        &self.results
    }

    pub fn finish(&mut self) -> Result<(), ExcelError> {
        self.finished = true;
        Ok(())
    }
}

impl<T> ExcelReader<T>
where
    T: ExcelRow,
{
    /// Read the given sheets.
    pub fn read(&mut self, read_sheet_list: Vec<ReadSheet<T>>) -> Result<(), ExcelError> {
        self.analyze(Some(read_sheet_list))
    }

    /// Read all sheets in the workbook.
    pub fn read_all(&mut self) -> Result<(), ExcelError> {
        self.analyze(None)
    }

    fn analyze(&mut self, sheets: Option<Vec<ReadSheet<T>>>) -> Result<(), ExcelError> {
        let source = self.read_workbook.source.take().ok_or_else(|| {
            ExcelError::GenerateError(
                "No input source: use read_with_path / read_with_file / reader".to_owned(),
            )
        })?;

        let mut reader = source.open()?;

        // Detect the format from the first bytes, then rewind the stream.
        let mut magic = [0u8; 8];
        let mut filled = 0;
        while filled < magic.len() {
            match reader.read(&mut magic[filled..])? {
                0 => break,
                n => filled += n,
            }
        }
        reader.seek(SeekFrom::Start(0))?;
        let excel_type = self
            .read_workbook
            .excel_type
            .unwrap_or_else(|| ExcelType::from_bytes(&magic[..filled]));

        // Static column layout from `#[derive(ExcelRow)]`; `None` means dynamic rows.
        let static_columns: Option<Vec<ResolvedColumn>> = match T::excel_columns() {
            Some(columns) => Some(resolve_columns(columns)?),
            None => None,
        };
        let default_header_depth = match &static_columns {
            Some(columns) => columns
                .iter()
                .map(|column| column.column.headers.len().max(1) as u32)
                .max()
                .unwrap_or(1),
            None => 1,
        };

        let workbook_head_row_number = self.read_workbook.head_row_number;
        let default_start_row = self.read_workbook.start_row;
        let num_rows_default = self.read_workbook.num_rows;
        let ignore_empty_row = self.read_workbook.ignore_empty_row;
        let collect_results = self.collect_results;
        let csv_format = self.read_workbook.csv_format.clone();
        let charset = self.read_workbook.charset.clone();

        // Move state out so the row loop can borrow listeners/results/map concurrently.
        let mut listeners = std::mem::take(&mut self.read_workbook.listeners);
        let mut results = std::mem::take(&mut self.results);
        let mut context = AnalysisContext::default();

        let outcome: Result<(), ExcelError> = (|| {
            match excel_type {
                ExcelType::Xlsx => {
                    // Stream zip entries / worksheet XML row by row; the sheet is never loaded
                    // completely into memory.
                    let mut xlsx = XlsxStreamReader::new(reader)?;
                    let sheet_names = xlsx.sheet_names();
                    let targets = resolve_targets(&sheet_names, sheets)?;

                    for (sheet_index, sheet_name, spec) in &targets {
                        context.sheet_index = *sheet_index;
                        context.sheet_name = sheet_name.clone();
                        context.row_index = 0;

                        let Some(sheet_path) = xlsx.sheet_path(sheet_name).map(str::to_owned)
                        else {
                            continue;
                        };

                        let mut processor = SheetRowProcessor::<T>::new(
                            sheet_name,
                            spec.get_head_row_number()
                                .or(workbook_head_row_number)
                                .unwrap_or(default_header_depth),
                            spec.get_start_row().or(default_start_row).unwrap_or(0),
                            spec.get_num_rows().or(num_rows_default),
                            ignore_empty_row,
                            static_columns.as_deref(),
                            &mut listeners,
                            &mut results,
                            collect_results,
                            &mut context,
                        );

                        xlsx.stream_sheet(&sheet_path, &mut |row_index, cells| {
                            processor.on_row(row_index, cells)
                        })?;
                    }
                }
                ExcelType::Xls => {
                    let mut book = Xls::new(reader).map_err(|e| ExcelError::Calamine(e.into()))?;
                    let sheet_names = book.sheet_names();
                    let targets = resolve_targets(&sheet_names, sheets)?;

                    for (sheet_index, sheet_name, spec) in &targets {
                        let range = book
                            .worksheet_range(sheet_name)
                            .map_err(|e| ExcelError::Calamine(e.into()))?;

                        context.sheet_index = *sheet_index;
                        context.sheet_name = sheet_name.clone();
                        context.row_index = 0;

                        if range.start().is_none() {
                            continue;
                        }

                        let mut processor = SheetRowProcessor::<T>::new(
                            sheet_name,
                            spec.get_head_row_number()
                                .or(workbook_head_row_number)
                                .unwrap_or(default_header_depth),
                            spec.get_start_row().or(default_start_row).unwrap_or(0),
                            spec.get_num_rows().or(num_rows_default),
                            ignore_empty_row,
                            static_columns.as_deref(),
                            &mut listeners,
                            &mut results,
                            collect_results,
                            &mut context,
                        );

                        for_each_calamine_row(range, |row_index, cells| {
                            processor.on_row(row_index, cells)
                        })?;
                    }
                }
                ExcelType::Csv => {
                    csv_format.validate()?;
                    let encoding = resolve_charset(charset.as_deref())?;
                    let sheet_names = vec!["Sheet1".to_owned()];
                    let targets = resolve_targets(&sheet_names, sheets)?;

                    for (sheet_index, sheet_name, spec) in &targets {
                        context.sheet_index = *sheet_index;
                        context.sheet_name = sheet_name.clone();
                        context.row_index = 0;

                        let mut processor = SheetRowProcessor::<T>::new(
                            sheet_name,
                            spec.get_head_row_number()
                                .or(workbook_head_row_number)
                                .unwrap_or(default_header_depth),
                            spec.get_start_row().or(default_start_row).unwrap_or(0),
                            spec.get_num_rows().or(num_rows_default),
                            ignore_empty_row,
                            static_columns.as_deref(),
                            &mut listeners,
                            &mut results,
                            collect_results,
                            &mut context,
                        );

                        reader.seek(SeekFrom::Start(0))?;
                        match encoding {
                            Some(encoding) => {
                                let decoding = DecodingReader::new(&mut *reader, encoding);
                                for_each_csv_row(decoding, &csv_format, |row_index, cells| {
                                    processor.on_row(row_index, cells)
                                })?;
                            }
                            None => {
                                // Skip a leading UTF-8 BOM when present.
                                let mut bom = [0u8; 3];
                                let mut filled = 0;
                                while filled < bom.len() {
                                    match reader.read(&mut bom[filled..])? {
                                        0 => break,
                                        n => filled += n,
                                    }
                                }
                                let start = if filled == bom.len() && bom == UTF8_BOM {
                                    bom.len() as u64
                                } else {
                                    0
                                };
                                reader.seek(SeekFrom::Start(start))?;
                                for_each_csv_row(&mut *reader, &csv_format, |row_index, cells| {
                                    processor.on_row(row_index, cells)
                                })?;
                            }
                        }
                    }
                }
            }
            Ok(())
        })();

        match outcome {
            Ok(()) => {
                for listener in listeners.iter_mut() {
                    listener.do_after_all_analysed(&mut context);
                }
                self.read_workbook.listeners = listeners;
                self.results = results;
                Ok(())
            }
            Err(error) => {
                let message = error.to_string();
                let mut slot = Some(error);
                for listener in listeners.iter_mut() {
                    if let Some(current) = slot.take() {
                        if let Err(next) = listener.on_error(current, &mut context) {
                            slot = Some(next);
                        }
                    }
                }
                self.read_workbook.listeners = listeners;
                self.results = results;
                Err(slot.unwrap_or_else(|| {
                    ExcelError::CommonError(format!("read aborted: {message}"))
                }))
            }
        }
    }
}

fn resolve_targets<T>(
    sheet_names: &[String],
    sheets: Option<Vec<ReadSheet<T>>>,
) -> Result<Vec<(usize, String, ReadSheet<T>)>, ExcelError> {
    let default_sheet = ReadSheet::<T>::default();
    match sheets {
        None => Ok(sheet_names
            .iter()
            .enumerate()
            .map(|(index, name)| (index, name.clone(), default_sheet.clone()))
            .collect()),
        Some(list) => {
            let mut resolved = Vec::with_capacity(list.len());
            for sheet in list {
                let (index, name) = match (sheet.get_sheet_name(), sheet.get_sheet_no()) {
                    (Some(name), _) => {
                        let index = sheet_names.iter().position(|n| n == name).ok_or_else(|| {
                            ExcelError::CommonError(format!(
                                "sheet '{name}' not found; available sheets: {sheet_names:?}"
                            ))
                        })?;
                        (index, name.to_owned())
                    }
                    (None, Some(sheet_no)) => {
                        let index = sheet_no as usize;
                        let name = sheet_names.get(index).cloned().ok_or_else(|| {
                            ExcelError::CommonError(format!(
                                "sheet index {sheet_no} is out of range (workbook has {} sheets)",
                                sheet_names.len()
                            ))
                        })?;
                        (index, name)
                    }
                    (None, None) => (0, sheet_names[0].clone()),
                };
                resolved.push((index, name, sheet));
            }
            Ok(resolved)
        }
    }
}

fn for_each_csv_row<R, F>(input: R, format: &CsvFormat, mut callback: F) -> Result<(), ExcelError>
where
    R: Read,
    F: FnMut(u32, &mut Vec<(u32, CellValue)>) -> Result<RowControl, ExcelError>,
{
    let mut builder = csv::ReaderBuilder::new();
    builder
        .has_headers(false)
        .flexible(true)
        .delimiter(format.delimiter)
        .quote(format.quote)
        .terminator(format.read_terminator());
    match format.escape {
        Some(escape) => {
            builder.double_quote(false).escape(Some(escape));
        }
        None => {
            builder.double_quote(true);
        }
    }
    let mut csv_reader = builder.from_reader(input);
    let mut row_index: u32 = 0;
    let mut cells: Vec<(u32, CellValue)> = Vec::with_capacity(16);
    for record in csv_reader.records() {
        let record = record?;
        cells.clear();
        for (col, field) in record.iter().enumerate() {
            if !field.is_empty() {
                cells.push((col as u32, CellValue::String(field.to_owned())));
            }
        }
        let stop = !cells.is_empty() && callback(row_index, &mut cells)? == RowControl::Stop;
        row_index += 1;
        if stop {
            break;
        }
    }
    Ok(())
}

fn data_to_cell(data: &Data) -> CellValue {
    match data {
        Data::Empty => CellValue::Empty,
        Data::Int(value) => CellValue::Number(*value as f64),
        Data::Float(value) => CellValue::Number(*value),
        Data::String(value) => CellValue::String(value.clone()),
        Data::Bool(value) => CellValue::Bool(*value),
        Data::DateTime(value) => {
            let serial = value.as_f64();
            let kind = if value.is_datetime() {
                if serial.fract() == 0.0 {
                    DateTimeKind::Date
                } else {
                    DateTimeKind::DateTime
                }
            } else {
                DateTimeKind::Time
            };
            CellValue::DateTime { serial, kind }
        }
        Data::DateTimeIso(value) | Data::DurationIso(value) => CellValue::String(value.clone()),
        Data::Error(value) => CellValue::String(value.to_string()),
    }
}

fn for_each_calamine_row<F>(range: Range<Data>, mut callback: F) -> Result<(), ExcelError>
where
    F: FnMut(u32, &mut Vec<(u32, CellValue)>) -> Result<RowControl, ExcelError>,
{
    let Some((start_row, start_col)) = range.start() else {
        return Ok(());
    };

    let mut cells: Vec<(u32, CellValue)> = Vec::with_capacity(32);
    for (offset, row) in range.rows().enumerate() {
        let row_index = start_row + offset as u32;
        cells.clear();
        for (column_offset, data) in row.iter().enumerate() {
            let cell = data_to_cell(data);
            if !cell.is_empty() {
                cells.push((start_col + column_offset as u32, cell));
            }
        }
        if cells.is_empty() {
            continue;
        }
        if callback(row_index, &mut cells)? == RowControl::Stop {
            break;
        }
    }

    Ok(())
}

#[derive(Debug, Clone, Copy)]
enum HeaderPlan {
    /// `head_row_number == 0`: the first row is already data.
    Positional,
    Headered { header_row: u32 },
}

/// Per-sheet state machine that turns raw sparse rows into typed rows and drives the listeners.
struct SheetRowProcessor<'a, T: ExcelRow> {
    sheet_name: &'a str,
    head_row_number: u32,
    start_row: u32,
    num_rows: Option<u32>,
    ignore_empty_row: bool,
    static_columns: Option<&'a [ResolvedColumn]>,
    listeners: &'a mut Vec<Box<dyn ReadListener<T>>>,
    results: &'a mut Vec<T>,
    collect_results: bool,
    context: &'a mut AnalysisContext,

    initialized: bool,
    plan: HeaderPlan,
    file_columns: Vec<(u32, String)>,
    headers_ready: bool,
    static_targets: Option<Vec<(u32, usize)>>,
    dynamic_positions: Vec<u32>,
    /// Header names shared with dynamic rows via `Arc` (no per-row clone).
    dynamic_headers: Arc<Vec<String>>,
    /// Reusable cell buffer for the current output row (keeps its allocation between rows).
    scratch_cells: Vec<CellValue>,
    data_cursor: u32,
    done: bool,
}

impl<'a, T: ExcelRow> SheetRowProcessor<'a, T> {
    #[allow(clippy::too_many_arguments)]
    fn new(
        sheet_name: &'a str,
        head_row_number: u32,
        start_row: u32,
        num_rows: Option<u32>,
        ignore_empty_row: bool,
        static_columns: Option<&'a [ResolvedColumn]>,
        listeners: &'a mut Vec<Box<dyn ReadListener<T>>>,
        results: &'a mut Vec<T>,
        collect_results: bool,
        context: &'a mut AnalysisContext,
    ) -> Self {
        Self {
            sheet_name,
            head_row_number,
            start_row,
            num_rows,
            ignore_empty_row,
            static_columns,
            listeners,
            results,
            collect_results,
            context,
            initialized: false,
            plan: HeaderPlan::Positional,
            file_columns: Vec::new(),
            headers_ready: false,
            static_targets: None,
            dynamic_positions: Vec::new(),
            dynamic_headers: Arc::new(Vec::new()),
            scratch_cells: Vec::new(),
            data_cursor: 0,
            done: false,
        }
    }

    fn on_row(
        &mut self,
        row_index: u32,
        cells: &mut Vec<(u32, CellValue)>,
    ) -> Result<RowControl, ExcelError> {
        if self.done {
            return Ok(RowControl::Stop);
        }

        if !self.initialized {
            self.initialized = true;
            self.plan = if self.head_row_number == 0 {
                HeaderPlan::Positional
            } else {
                let header_row = (self.head_row_number - 1).max(row_index);
                HeaderPlan::Headered { header_row }
            };
        }

        if let HeaderPlan::Headered { header_row } = self.plan {
            if row_index < header_row {
                return Ok(RowControl::Continue);
            }
            if row_index == header_row {
                self.capture_headers(cells);
                return Ok(RowControl::Continue);
            }
        }

        self.process_data_row(row_index, cells)
    }

    fn capture_headers(&mut self, cells: &[(u32, CellValue)]) {
        let mut columns = Vec::new();
        for (column, cell) in cells {
            let name = cell.to_string();
            if !name.is_empty() {
                columns.push((*column, name));
            }
        }
        if columns.is_empty() {
            // Header row exists but is empty: positional fallback happens on the first data row.
            self.headers_ready = false;
            return;
        }
        self.dynamic_positions = columns.iter().map(|(column, _)| *column).collect();
        self.dynamic_headers = Arc::new(columns.iter().map(|(_, name)| name.clone()).collect());
        self.file_columns = columns;
        self.headers_ready = true;
    }

    fn ensure_dynamic_fallback(&mut self, cells: &[(u32, CellValue)]) {
        if self.headers_ready {
            return;
        }
        let Some((min_col, max_col)) = cells.iter().map(|(column, _)| *column).fold(
            None,
            |acc, column| match acc {
                None => Some((column, column)),
                Some((min, max)) => Some((min.min(column), max.max(column))),
            },
        ) else {
            return;
        };
        self.dynamic_positions = (min_col..=max_col).collect();
        self.dynamic_headers = Arc::new(
            (0..self.dynamic_positions.len())
                .map(|index| index.to_string())
                .collect(),
        );
        self.headers_ready = true;
    }

    fn process_data_row(
        &mut self,
        row_index: u32,
        cells: &mut Vec<(u32, CellValue)>,
    ) -> Result<RowControl, ExcelError> {
        if let Some(columns) = self.static_columns {
            if self.static_targets.is_none() {
                let mut targets: Vec<(u32, usize)> = columns
                    .iter()
                    .map(|column| {
                        let target = if column.column.index.is_some() {
                            column.position
                        } else {
                            self.file_columns
                                .iter()
                                .find(|(_, name)| name == column.column.name())
                                .map(|(file_column, _)| *file_column)
                                .unwrap_or(column.position)
                        };
                        (target, column.source_index)
                    })
                    .collect();
                targets.sort_by_key(|(target, _)| *target);
                self.static_targets = Some(targets);
            }
            let targets = self.static_targets.as_deref().expect("targets were computed");

            self.scratch_cells.clear();
            self.scratch_cells.resize(columns.len(), CellValue::Empty);
            let mut has_value = false;
            for (column, cell) in cells.iter_mut() {
                if let Ok(position) = targets.binary_search_by_key(column, |(target, _)| *target)
                {
                    let source_index = targets[position].1;
                    if !cell.is_empty() {
                        has_value = true;
                        self.scratch_cells[source_index] =
                            std::mem::replace(cell, CellValue::Empty);
                    }
                }
            }
            if self.ignore_empty_row && !has_value {
                return Ok(RowControl::Continue);
            }
            self.emit(row_index, None)
        } else {
            self.ensure_dynamic_fallback(cells);

            let positions = &self.dynamic_positions;
            self.scratch_cells.clear();
            self.scratch_cells.resize(positions.len(), CellValue::Empty);
            let mut has_value = false;
            for (column, cell) in cells.iter_mut() {
                if let Ok(index) = positions.binary_search(column) {
                    if !cell.is_empty() {
                        has_value = true;
                        self.scratch_cells[index] = std::mem::replace(cell, CellValue::Empty);
                    }
                }
            }
            if self.ignore_empty_row && !has_value {
                return Ok(RowControl::Continue);
            }
            let headers = Some(self.dynamic_headers.clone());
            self.emit(row_index, headers)
        }
    }

    fn emit(
        &mut self,
        row_index: u32,
        headers: Option<Arc<Vec<String>>>,
    ) -> Result<RowControl, ExcelError> {
        let cursor = self.data_cursor;
        self.data_cursor = self.data_cursor.saturating_add(1);

        if cursor < self.start_row {
            return Ok(RowControl::Continue);
        }

        let offset = cursor - self.start_row;
        if let Some(limit) = self.num_rows {
            if offset >= limit {
                self.done = true;
                return Ok(RowControl::Stop);
            }
        }

        // Convert while lending the reusable scratch cell buffer to the row type. Implementations
        // that only borrow the cells (derived structs) give the buffer back untouched; dynamic
        // rows take ownership of it and return an empty buffer.
        let cells = std::mem::take(&mut self.scratch_cells);
        let (item, leftover) = match T::from_excel_row_parts(headers, cells) {
            Ok((item, leftover)) => (item, leftover),
            Err(error) => {
                return Err(ExcelError::DataConvertError(format!(
                    "sheet '{}' row {}: {error}",
                    self.sheet_name,
                    row_index + 1
                )));
            }
        };
        self.scratch_cells = leftover;

        self.context.row_index = row_index as u64;
        for listener in self.listeners.iter_mut() {
            listener.invoke(&item, &mut *self.context)?;
        }
        if self.collect_results {
            self.results.push(item);
        } else if let Some(recycled) = T::recycle_cells(item) {
            // Dynamic rows hand their cell buffer back so the next row reuses the allocation.
            self.scratch_cells = recycled;
        }

        if let Some(limit) = self.num_rows {
            if offset + 1 >= limit {
                self.done = true;
                return Ok(RowControl::Stop);
            }
        }
        Ok(RowControl::Continue)
    }
}
