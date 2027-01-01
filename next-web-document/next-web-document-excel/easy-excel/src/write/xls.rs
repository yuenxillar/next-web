//! `.xls` (BIFF8) writer backed by `easyexcel-model` + `easyexcel-xls`.
//!
//! Unlike the xlsx path this backend builds the whole worksheet model in memory and serializes
//! it in one pass at `finish`; values, styles, column widths, row heights, merged cells and
//! frozen panes are mapped to the `easyexcel-model` workbook model.

use std::io::Cursor;
use std::sync::Arc;

use easyexcel_model::styles::{
    BorderEdge, BorderStyle as ModelBorderStyle, Borders, CellStyle as ModelCellStyle, Color,
    Fill, FillPattern, HAlign, VAlign,
};
use easyexcel_model::{
    Cell, CellAddress, CellRange, CellValue as ModelCellValue, ColInfo, FrozenPanes, RowInfo,
    Workbook,
};

use crate::date::DateTimeKind;
use crate::error::ExcelError;
use crate::row::{CellValue, ExcelRow, ExcelRowData};
use crate::style::{BorderStyle, ExcelStyle, HorizontalAlign, VerticalAlign};

use super::writer::{StaticLayout, merged_column_style};
use super::WriteSheet;

struct XlsSheetState {
    name: String,
    started: bool,
    next_row: u32,
    dynamic_headers: Option<Arc<Vec<String>>>,
    content_row_height: Option<f64>,
    loop_merges: Vec<XlsLoopMerge>,
}

struct XlsLoopMerge {
    position: u16,
    extend: u32,
    each_row: u32,
    open_row: Option<u32>,
    count: u32,
}

impl XlsSheetState {
    fn new(name: String) -> Self {
        Self {
            name,
            started: false,
            next_row: 0,
            dynamic_headers: None,
            content_row_height: None,
            loop_merges: Vec::new(),
        }
    }
}

pub(crate) struct XlsState {
    workbook: Workbook,
    sheets: Vec<XlsSheetState>,
    date_style: u32,
    time_style: u32,
    datetime_style: u32,
}

impl XlsState {
    pub(crate) fn new() -> Self {
        let mut state = Self {
            workbook: Workbook::empty(),
            sheets: Vec::new(),
            date_style: 0,
            time_style: 0,
            datetime_style: 0,
        };
        let base = ExcelStyle::default();
        state.date_style =
            state.intern_style(&base, Some(DateTimeKind::Date.default_format()));
        state.time_style =
            state.intern_style(&base, Some(DateTimeKind::Time.default_format()));
        state.datetime_style = state.intern_style(&base, Some(DateTimeKind::DateTime.default_format()));
        state
    }

    fn intern_style(&mut self, style: &ExcelStyle, num_format: Option<&str>) -> u32 {
        self.workbook.styles.intern(model_style(style, num_format))
    }

    pub(crate) fn write_data<T: ExcelRow>(
        &mut self,
        data: &[T],
        write_sheet: &WriteSheet,
    ) -> Result<(), ExcelError> {
        self.reject_sheet_options(write_sheet)?;
        let layout = StaticLayout::new::<T>()?;
        let (head_styles, content_styles) = self.column_styles(&layout);
        let sheet_index = self.ensure_sheet(write_sheet)?;
        for item in data {
            let row = item.to_excel_row()?;
            self.write_prepared_row(
                sheet_index,
                &layout,
                &head_styles,
                &content_styles,
                row,
            )?;
        }
        Ok(())
    }

    pub(crate) fn write_data_owned<T, I>(
        &mut self,
        data: I,
        write_sheet: &WriteSheet,
    ) -> Result<(), ExcelError>
    where
        T: ExcelRow,
        I: IntoIterator<Item = T>,
    {
        self.reject_sheet_options(write_sheet)?;
        let layout = StaticLayout::new::<T>()?;
        let (head_styles, content_styles) = self.column_styles(&layout);
        let sheet_index = self.ensure_sheet(write_sheet)?;
        for item in data {
            let row = item.to_excel_row_owned()?;
            self.write_prepared_row(
                sheet_index,
                &layout,
                &head_styles,
                &content_styles,
                row,
            )?;
        }
        Ok(())
    }

    pub(crate) fn finish(&mut self) -> Result<Vec<u8>, ExcelError> {
        if self.workbook.sheets.is_empty() {
            self.workbook.add_sheet("Sheet1");
        }
        let mut cursor = Cursor::new(Vec::new());
        easyexcel_xls::write(&self.workbook, &mut cursor)
            .map_err(|error| ExcelError::CommonError(format!("xls write error: {error}")))?;
        Ok(cursor.into_inner())
    }

    fn reject_sheet_options(&self, write_sheet: &WriteSheet) -> Result<(), ExcelError> {
        if write_sheet.get_autofilter().is_some()
            || !write_sheet.get_conditional_formats().is_empty()
            || !write_sheet.get_data_validations().is_empty()
        {
            return Err(ExcelError::Unsupported(
                "auto filter / conditional formats / data validations are only supported for .xlsx output"
                    .to_owned(),
            ));
        }
        Ok(())
    }

    fn column_styles(
        &mut self,
        layout: &StaticLayout,
    ) -> (Option<Vec<Option<u32>>>, Option<Vec<Option<u32>>>) {
        let Some(columns) = layout.columns.as_ref() else {
            return (None, None);
        };
        let head_styles = columns
            .iter()
            .map(|column| {
                merged_column_style(
                    layout.head_style.as_ref(),
                    column.column.head_style.as_ref(),
                )
                .map(|style| self.intern_style(&style, None))
            })
            .collect::<Vec<_>>();
        let content_styles = columns
            .iter()
            .map(|column| {
                let style = merged_column_style(
                    layout.content_style.as_ref(),
                    column.column.content_style.as_ref(),
                );
                match (&style, column.column.format.as_deref()) {
                    (None, None) => None,
                    (style, num_format) => Some(self.intern_style(
                        style.as_ref().unwrap_or(&ExcelStyle::default()),
                        num_format,
                    )),
                }
            })
            .collect::<Vec<_>>();
        (Some(head_styles), Some(content_styles))
    }

    fn ensure_sheet(&mut self, write_sheet: &WriteSheet) -> Result<usize, ExcelError> {
        if let Some(name) = write_sheet.get_sheet_name() {
            if let Some(index) = self.sheets.iter().position(|sheet| sheet.name == name) {
                return Ok(index);
            }
            let index = self.workbook.add_sheet(name);
            self.sheets.push(XlsSheetState::new(name.to_owned()));
            return Ok(index);
        }
        let target = write_sheet.get_sheet_no().map(|no| no as usize).unwrap_or(0);
        while self.workbook.sheets.len() <= target {
            let name = format!("Sheet{}", self.workbook.sheets.len() + 1);
            self.workbook.add_sheet(name.clone());
            self.sheets.push(XlsSheetState::new(name));
        }
        Ok(target)
    }

    fn write_prepared_row(
        &mut self,
        sheet_index: usize,
        layout: &StaticLayout,
        head_styles: &Option<Vec<Option<u32>>>,
        content_styles: &Option<Vec<Option<u32>>>,
        row: ExcelRowData,
    ) -> Result<(), ExcelError> {
        if !self.sheets[sheet_index].started {
            self.start_sheet(sheet_index, layout, head_styles, content_styles, &row)?;
        }
        self.write_row(sheet_index, layout, content_styles, row)
    }

    fn start_sheet(
        &mut self,
        sheet_index: usize,
        layout: &StaticLayout,
        head_styles: &Option<Vec<Option<u32>>>,
        _content_styles: &Option<Vec<Option<u32>>>,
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
                Some(headers) if !headers.is_empty() => 1,
                _ => 0,
            }
        };

        let loop_merges: Vec<XlsLoopMerge> = layout
            .loop_merges
            .iter()
            .map(|lm| XlsLoopMerge {
                position: lm.position,
                extend: lm.extend,
                each_row: lm.each_row,
                open_row: None,
                count: 0,
            })
            .collect();

        {
            let sheet = &mut self.workbook.sheets[sheet_index];
            if let Some(columns) = static_columns {
                for col in columns {
                    if let Some(width) = col.column.width {
                        sheet.columns.insert(
                            col.position,
                            ColInfo {
                                width: Some(width),
                                hidden: false,
                                style: None,
                            },
                        );
                    }
                }
                if let Some(height) = layout.head_height {
                    for row in 0..header_rows {
                        sheet.rows.insert(
                            row,
                            RowInfo {
                                height: Some(height),
                                hidden: false,
                                style: None,
                            },
                        );
                    }
                }
            }
            if let Some((rows, cols)) = layout.freeze_pane {
                sheet.frozen = FrozenPanes { rows, cols };
            }
            for region in &layout.merged_regions {
                if region.first_row == region.last_row && region.first_col == region.last_col {
                    continue;
                }
                sheet.merged.push(CellRange::new(
                    CellAddress::new(region.first_row, region.first_col),
                    CellAddress::new(region.last_row, region.last_col),
                ));
            }

            if let Some(columns) = static_columns {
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
                                sheet.set(row, col.position, Cell::Text(header.clone()));
                                if let Some(style) = head_styles
                                    .as_ref()
                                    .and_then(|styles| styles.get(column_index))
                                    .copied()
                                    .flatten()
                                {
                                    sheet.set_style(row, col.position, style);
                                }
                            }
                        }
                    }
                }
            } else if let Some(headers) = first_row.headers.as_ref() {
                for (position, header) in headers.iter().enumerate() {
                    if !header.is_empty() {
                        sheet.set(0, position as u32, Cell::Text(header.clone()));
                    }
                }
            }
        }

        let state = &mut self.sheets[sheet_index];
        state.started = true;
        state.next_row = header_rows;
        state.content_row_height = layout.content_height;
        state.loop_merges = loop_merges;
        state.dynamic_headers = if static_columns.is_some() {
            None
        } else {
            first_row.headers.as_ref().filter(|h| !h.is_empty()).cloned()
        };
        Ok(())
    }

    fn write_row(
        &mut self,
        sheet_index: usize,
        layout: &StaticLayout,
        content_styles: &Option<Vec<Option<u32>>>,
        row: ExcelRowData,
    ) -> Result<(), ExcelError> {
        let row_index = self.sheets[sheet_index].next_row;
        let content_height = self.sheets[sheet_index].content_row_height;
        let ExcelRowData {
            headers: row_headers,
            mut cells,
        } = row;

        let mut placements: Vec<(u32, usize, Option<u32>)> = Vec::new();
        if let Some(columns) = layout.columns.as_deref() {
            for (column_index, col) in columns.iter().enumerate() {
                let style = content_styles
                    .as_ref()
                    .and_then(|styles| styles.get(column_index))
                    .copied()
                    .flatten();
                placements.push((col.position, col.source_index, style));
            }
        } else {
            let state = &self.sheets[sheet_index];
            match (state.dynamic_headers.as_deref(), row_headers.as_ref()) {
                (Some(sheet_headers), Some(row_headers)) => {
                    for (cell_index, header) in row_headers.iter().enumerate() {
                        if let Some(position) =
                            sheet_headers.iter().position(|candidate| candidate == header)
                        {
                            placements.push((position as u32, cell_index, None));
                        }
                    }
                }
                _ => {
                    for cell_index in 0..cells.len() {
                        placements.push((cell_index as u32, cell_index, None));
                    }
                }
            }
        }

        let mut skip_ranges: Vec<(u16, u16)> = Vec::new();
        {
            let state = &mut self.sheets[sheet_index];
            for lm in &mut state.loop_merges {
                if lm.open_row.is_none() {
                    lm.open_row = Some(row_index);
                    lm.count = 0;
                    if lm.extend > 0 {
                        skip_ranges.push((lm.position + 1, lm.position + lm.extend as u16));
                    }
                } else {
                    skip_ranges.push((lm.position, lm.position + lm.extend as u16));
                }
            }
        }

        let _ = layout;

        let mut writes: Vec<(u32, Cell, Option<u32>)> = Vec::with_capacity(placements.len());
        for (position, cell_index, style) in placements {
            if cell_index >= cells.len() {
                continue;
            }
            if skip_ranges
                .iter()
                .any(|&(start, end)| position as u16 >= start && position as u16 <= end)
            {
                continue;
            }
            let cell = std::mem::replace(&mut cells[cell_index], CellValue::Empty);
            let (model_cell, style) = self.model_cell_for(cell, style)?;
            writes.push((position, model_cell, style));
        }

        let closing: Vec<(u32, u32, u16, u32)> = {
            let state = &mut self.sheets[sheet_index];
            let mut closing = Vec::new();
            for lm in &mut state.loop_merges {
                if let Some(start) = lm.open_row {
                    lm.count += 1;
                    if lm.count >= lm.each_row {
                        lm.open_row = None;
                        lm.count = 0;
                        if row_index > start || lm.extend > 0 {
                            closing.push((start, row_index, lm.position, lm.extend));
                        }
                    }
                }
            }
            closing
        };

        let sheet = &mut self.workbook.sheets[sheet_index];
        if let Some(height) = content_height {
            sheet.rows.insert(
                row_index,
                RowInfo {
                    height: Some(height),
                    hidden: false,
                    style: None,
                },
            );
        }
        for (position, cell, style) in writes {
            sheet.set(row_index, position, cell);
            if let Some(style) = style {
                sheet.set_style(row_index, position, style);
            }
        }
        for (start, last, position, extend) in closing {
            let end_col = position.saturating_add(extend as u16);
            sheet.merged.push(CellRange::new(
                CellAddress::new(start, position as u32),
                CellAddress::new(last, end_col as u32),
            ));
        }

        self.sheets[sheet_index].next_row = self.sheets[sheet_index].next_row.saturating_add(1);
        Ok(())
    }

    fn model_cell_for(
        &self,
        cell: CellValue,
        style: Option<u32>,
    ) -> Result<(Cell, Option<u32>), ExcelError> {
        match cell {
            CellValue::Empty => Ok((Cell::Empty, style)),
            CellValue::String(text) => Ok((Cell::Text(text), style)),
            CellValue::Number(number) => Ok((Cell::Number(number), style)),
            CellValue::Bool(flag) => Ok((Cell::Bool(flag), style)),
            CellValue::DateTime { serial, kind } => {
                let style = style.or(Some(match kind {
                    DateTimeKind::Date => self.date_style,
                    DateTimeKind::Time => self.time_style,
                    DateTimeKind::DateTime => self.datetime_style,
                }));
                Ok((Cell::Number(serial), style))
            }
            CellValue::Rich(rich) => {
                let rich = *rich;
                if rich.hyperlink.is_some() || rich.note.is_some() || rich.image.is_some() {
                    return Err(ExcelError::Unsupported(
                        "hyperlinks, notes and images are not supported when writing .xls"
                            .to_owned(),
                    ));
                }
                if let Some(formula) = rich.formula {
                    let cached = to_model_cell_value(&rich.value);
                    return Ok((Cell::Formula { expr: formula, cached }, style));
                }
                self.model_cell_for(rich.value, style)
            }
            CellValue::Formula { formula, value } => Ok((
                Cell::Formula {
                    expr: formula,
                    cached: to_model_cell_value(&value),
                },
                style,
            )),
        }
    }
}

fn to_model_cell_value(value: &CellValue) -> ModelCellValue {
    match value.plain() {
        CellValue::Empty => ModelCellValue::Empty,
        CellValue::String(text) => ModelCellValue::Text(text.clone()),
        CellValue::Number(number) => ModelCellValue::Number(*number),
        CellValue::Bool(flag) => ModelCellValue::Bool(*flag),
        CellValue::DateTime { serial, .. } => ModelCellValue::Number(*serial),
        CellValue::Rich(_) | CellValue::Formula { .. } => {
            unreachable!("plain() unwraps rich and formula cells")
        }
    }
}

fn model_style(style: &ExcelStyle, num_format_override: Option<&str>) -> ModelCellStyle {
    let mut out = ModelCellStyle::default();
    if let Some(name) = &style.font_name {
        out.font.name = name.clone();
    }
    if let Some(size) = style.font_size {
        out.font.size = size;
    }
    if let Some(bold) = style.bold {
        out.font.bold = bold;
    }
    if let Some(italic) = style.italic {
        out.font.italic = italic;
    }
    if let Some(underline) = style.underline {
        out.font.underline = underline;
    }
    if let Some(color) = style.font_color {
        out.font.color = argb(color);
    }
    if let Some(background) = style.background_color {
        out.fill = Fill {
            pattern: FillPattern::Solid,
            fg: argb(background),
            bg: Color::AUTO,
        };
    }
    let border_color = style.border_color.map(argb);
    out.borders = Borders {
        left: border_edge(style.border_left.or(style.border), border_color),
        right: border_edge(style.border_right.or(style.border), border_color),
        top: border_edge(style.border_top.or(style.border), border_color),
        bottom: border_edge(style.border_bottom.or(style.border), border_color),
    };
    if let Some(align) = style.horizontal_align {
        out.halign = match align {
            HorizontalAlign::General => HAlign::General,
            HorizontalAlign::Left => HAlign::Left,
            HorizontalAlign::Center => HAlign::Center,
            HorizontalAlign::Right => HAlign::Right,
            HorizontalAlign::Fill => HAlign::Fill,
            HorizontalAlign::Justify => HAlign::Justify,
            HorizontalAlign::CenterAcross => HAlign::CenterContinuous,
            HorizontalAlign::Distributed => HAlign::Distributed,
        };
    }
    if let Some(align) = style.vertical_align {
        out.valign = match align {
            VerticalAlign::Top => VAlign::Top,
            VerticalAlign::Center => VAlign::Center,
            VerticalAlign::Bottom => VAlign::Bottom,
            VerticalAlign::Justify => VAlign::Justify,
            VerticalAlign::Distributed => VAlign::Distributed,
        };
    }
    if let Some(wrap) = style.wrap_text {
        out.wrap_text = wrap;
    }
    if let Some(code) = num_format_override.or(style.num_format.as_deref()) {
        out.number_format = code.to_owned();
    }
    out
}

fn argb(rgb: u32) -> Color {
    Color::rgb(0xFF00_0000 | (rgb & 0x00FF_FFFF))
}

fn border_edge(style: Option<BorderStyle>, color: Option<Color>) -> BorderEdge {
    let style = match style.unwrap_or(BorderStyle::None) {
        BorderStyle::None => ModelBorderStyle::None,
        BorderStyle::Thin => ModelBorderStyle::Thin,
        BorderStyle::Medium => ModelBorderStyle::Medium,
        BorderStyle::Dashed
        | BorderStyle::MediumDashed
        | BorderStyle::DashDot
        | BorderStyle::MediumDashDot
        | BorderStyle::DashDotDot
        | BorderStyle::MediumDashDotDot
        | BorderStyle::SlantDashDot => ModelBorderStyle::Dashed,
        BorderStyle::Dotted => ModelBorderStyle::Dotted,
        BorderStyle::Thick => ModelBorderStyle::Thick,
        BorderStyle::Double => ModelBorderStyle::Double,
        BorderStyle::Hair => ModelBorderStyle::Hair,
    };
    BorderEdge {
        style,
        color: color.unwrap_or(Color::AUTO),
    }
}
