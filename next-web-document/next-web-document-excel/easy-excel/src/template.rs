//! Template filling (Fesod / EasyExcel `fill`): open an existing `.xlsx` template, replace
//! `{variable}` placeholders with values and expand `{.field}` / `{prefix.field}` list
//! placeholders into rows (or columns) while keeping the template's styles and other parts
//! intact.
//!
//! The template is edited at the OOXML level: only the target worksheet XML is rewritten (rows
//! are cloned, shifted and their cell references regenerated); every other zip entry is copied
//! through untouched.

use std::collections::{BTreeMap, HashMap};
use std::io::{Cursor, Read, Write};

use quick_xml::events::{BytesRef, BytesStart, Event};
use quick_xml::Reader as XmlReader;
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

use crate::error::ExcelError;
use crate::row::{CellValue, ExcelRow, ExcelRowMap};
use crate::write::WriteSheet;

/// Direction used when expanding a list placeholder.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum FillDirection {
    /// Repeat rows downwards (one row per list element, the default).
    #[default]
    Vertical,
    /// Repeat cells to the right (one column per list element).
    Horizontal,
}

/// Options for template list filling (mirrors Fesod's `FillConfig`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FillConfig {
    pub direction: FillDirection,
    /// Kept for Fesod compatibility. Template filling always inserts rows cleanly, so this does
    /// not change the output.
    pub force_new_row: bool,
    /// Copy the template placeholder cell style onto generated data cells (default `true`).
    pub auto_style: bool,
}

impl Default for FillConfig {
    fn default() -> Self {
        Self {
            direction: FillDirection::Vertical,
            force_new_row: false,
            auto_style: true,
        }
    }
}

impl FillConfig {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn direction(mut self, direction: FillDirection) -> Self {
        self.direction = direction;
        self
    }

    pub fn force_new_row(mut self, force_new_row: bool) -> Self {
        self.force_new_row = force_new_row;
        self
    }

    pub fn auto_style(mut self, auto_style: bool) -> Self {
        self.auto_style = auto_style;
        self
    }
}

/// Where the template workbook comes from.
pub(crate) enum TemplateSource {
    Path(std::path::PathBuf),
    Bytes(Vec<u8>),
}

pub(crate) struct TemplateWorkbook {
    entries: Vec<TemplateEntry>,
    /// Sheet index -> (display name, zip entry path).
    sheets: Vec<(String, String)>,
    shared_strings: Vec<String>,
    /// Parsed worksheet models, loaded lazily and keyed by sheet index.
    models: HashMap<usize, SheetModel>,
    /// Per sheet + collection prefix state so repeated `fill_list` calls append rows.
    list_states: HashMap<(usize, Option<String>), ListState>,
}

struct TemplateEntry {
    name: String,
    data: Vec<u8>,
}

impl TemplateWorkbook {
    pub(crate) fn open(source: TemplateSource) -> Result<Self, ExcelError> {
        let bytes = match source {
            TemplateSource::Path(path) => std::fs::read(&path).map_err(|error| {
                ExcelError::CommonError(format!(
                    "template: cannot read `{}`: {error}",
                    path.display()
                ))
            })?,
            TemplateSource::Bytes(bytes) => bytes,
        };

        let mut archive = ZipArchive::new(Cursor::new(bytes)).map_err(|error| {
            ExcelError::CommonError(format!("template: cannot open xlsx zip archive: {error}"))
        })?;

        let mut entries = Vec::with_capacity(archive.len());
        for index in 0..archive.len() {
            let mut file = archive
                .by_index(index)
                .map_err(|error| ExcelError::CommonError(format!("template: zip entry: {error}")))?;
            let name = file
                .name()
                .map_err(|error| {
                    ExcelError::CommonError(format!("template: zip entry name: {error}"))
                })?
                .into_owned();
            if name.ends_with('/') {
                continue;
            }
            let mut data = Vec::new();
            file.read_to_end(&mut data)?;
            entries.push(TemplateEntry { name, data });
        }

        let find_entry = |name: &str| -> Option<&TemplateEntry> {
            entries.iter().find(|entry| entry.name == name)
        };
        let read_text = |name: &str| -> Result<String, ExcelError> {
            let entry = find_entry(name).ok_or_else(|| {
                ExcelError::CommonError(format!("template: `{name}` is missing from the xlsx"))
            })?;
            String::from_utf8(entry.data.clone()).map_err(|_| {
                ExcelError::CommonError(format!("template: `{name}` is not valid UTF-8"))
            })
        };

        let workbook_xml = read_text("xl/workbook.xml")?;
        let rels_xml = read_text("xl/_rels/workbook.xml.rels")?;
        let sheet_list = parse_sheet_list(&workbook_xml)?;
        let relationships = parse_relationships(&rels_xml)?;
        let mut sheets = Vec::with_capacity(sheet_list.len());
        for (name, rid) in sheet_list {
            let target = relationships.get(&rid).ok_or_else(|| {
                ExcelError::CommonError(format!(
                    "template: relationship '{rid}' for sheet '{name}' was not found"
                ))
            })?;
            sheets.push((name, normalize_target(target)));
        }
        if sheets.is_empty() {
            return Err(ExcelError::CommonError(
                "template: workbook has no worksheets".to_owned(),
            ));
        }

        let shared_strings = if find_entry("xl/sharedStrings.xml").is_some() {
            let xml = read_text("xl/sharedStrings.xml")?;
            parse_shared_strings(&xml)?
        } else {
            Vec::new()
        };

        Ok(Self {
            entries,
            sheets,
            shared_strings,
            models: HashMap::new(),
            list_states: HashMap::new(),
        })
    }

    fn resolve_sheet(&self, sheet: &WriteSheet) -> Result<usize, ExcelError> {
        if let Some(name) = sheet.get_sheet_name() {
            return self
                .sheets
                .iter()
                .position(|(sheet_name, _)| sheet_name == name)
                .ok_or_else(|| {
                    ExcelError::CommonError(format!("template: sheet '{name}' not found"))
                });
        }
        let index = sheet.get_sheet_no().unwrap_or(0) as usize;
        if index < self.sheets.len() {
            Ok(index)
        } else {
            Err(ExcelError::CommonError(format!(
                "template: sheet index {index} out of range (workbook has {} sheets)",
                self.sheets.len()
            )))
        }
    }

    fn load_model(&mut self, sheet_index: usize) -> Result<(), ExcelError> {
        if self.models.contains_key(&sheet_index) {
            return Ok(());
        }
        let path = self.sheets[sheet_index].1.clone();
        let entry = self
            .entries
            .iter()
            .find(|entry| entry.name == path)
            .ok_or_else(|| {
                ExcelError::CommonError(format!("template: worksheet `{path}` is missing"))
            })?;
        let xml = String::from_utf8(entry.data.clone()).map_err(|_| {
            ExcelError::CommonError(format!("template: `{path}` is not valid UTF-8"))
        })?;
        let model = parse_sheet_xml(&xml, &self.shared_strings)?;
        self.models.insert(sheet_index, model);
        Ok(())
    }

    pub(crate) fn fill_variables(
        &mut self,
        sheet: &WriteSheet,
        data: &ExcelRowMap,
    ) -> Result<(), ExcelError> {
        let index = self.resolve_sheet(sheet)?;
        self.load_model(index)?;
        let model = self.models.get_mut(&index).expect("model was loaded");

        let pairs: Vec<(&str, &CellValue)> = data.iter().collect();
        for row in model.rows.values_mut() {
            for cell in &mut row.cells {
                let Some(text) = cell.text.clone() else {
                    continue;
                };
                let Some(parts) = parse_template_text(&text) else {
                    continue;
                };
                // Cells containing collection placeholders are handled by `fill_list`.
                if parts.iter().any(|part| {
                    matches!(
                        part,
                        TextPart::Var {
                            is_collection: true,
                            ..
                        }
                    )
                }) {
                    continue;
                }

                if parts.len() == 1 {
                    if let TextPart::Var { field, .. } = &parts[0] {
                        let value = lookup_pair(&pairs, field)
                            .cloned()
                            .unwrap_or(CellValue::Empty);
                        set_cell_value(cell, &value, true);
                        continue;
                    }
                }

                let mut output = String::new();
                for part in &parts {
                    match part {
                        TextPart::Literal(literal) => output.push_str(literal),
                        TextPart::Var { field, .. } => {
                            if let Some(value) = lookup_pair(&pairs, field) {
                                output.push_str(&value.to_string());
                            }
                        }
                    }
                }
                set_cell_value(cell, &CellValue::String(output), true);
            }
        }
        model.dirty = true;
        Ok(())
    }

    pub(crate) fn fill_list<T: ExcelRow>(
        &mut self,
        sheet: &WriteSheet,
        prefix: Option<&str>,
        data: &[T],
        config: &FillConfig,
    ) -> Result<(), ExcelError> {
        let index = self.resolve_sheet(sheet)?;
        self.load_model(index)?;
        if data.is_empty() {
            return Ok(());
        }

        let mut items = Vec::with_capacity(data.len());
        for item in data {
            items.push(row_item_values(item)?);
        }

        let key = (
            index,
            prefix.filter(|p| !p.is_empty()).map(str::to_owned),
        );

        let model = self.models.get_mut(&index).expect("model was loaded");
        let state = self.list_states.entry(key).or_insert_with(|| ListState::new());
        if config.direction == FillDirection::Horizontal {
            state.ensure_discovered_horizontal(model, prefix);
            if state.horizontal.is_empty() {
                return Ok(());
            }
            fill_horizontal(model, &mut state.horizontal, &items, prefix, config);
        } else {
            state.ensure_discovered_vertical(model, prefix);
            let Some(vertical) = state.vertical.as_mut() else {
                return Ok(());
            };
            fill_vertical(model, vertical, &items, prefix, config);
        }
        Ok(())
    }

    /// Serialize the modified template back into an xlsx package.
    pub(crate) fn finish(&mut self) -> Result<Vec<u8>, ExcelError> {
        let entries = std::mem::take(&mut self.entries);
        let mut output = Vec::with_capacity(entries.len());
        for entry in entries {
            let data = match self
                .sheets
                .iter()
                .enumerate()
                .find(|(index, (_, path))| {
                    path == &entry.name
                        && self
                            .models
                            .get(index)
                            .is_some_and(|model| model.dirty)
                }) {
                Some((index, _)) => {
                    let model = self.models.get(&index).expect("sheet model exists");
                    model.to_xml().into_bytes()
                }
                None => entry.data,
            };
            output.push(TemplateEntry {
                name: entry.name,
                data,
            });
        }

        let mut cursor = Cursor::new(Vec::new());
        {
            let mut writer = ZipWriter::new(&mut cursor);
            let options = SimpleFileOptions::default()
                .compression_method(CompressionMethod::Deflated);
            for entry in &output {
                writer
                    .start_file(entry.name.as_str(), options)
                    .map_err(|error| {
                        ExcelError::CommonError(format!(
                            "template: cannot write zip entry `{}`: {error}",
                            entry.name
                        ))
                    })?;
                writer.write_all(&entry.data)?;
            }
            writer.finish().map_err(|error| {
                ExcelError::CommonError(format!("template: cannot finish xlsx zip: {error}"))
            })?;
        }
        Ok(cursor.into_inner())
    }
}

// ---------------------------------------------------------------------------------------------
// Sheet model
// ---------------------------------------------------------------------------------------------

#[derive(Clone, Default)]
struct Row {
    /// Row attributes except `r` and `spans` (regenerated on serialize).
    attrs: Vec<(String, String)>,
    cells: Vec<Cell>,
}

#[derive(Clone, Default)]
struct Cell {
    col: u32,
    /// Cell attributes except `r`.
    attrs: Vec<(String, String)>,
    /// Raw XML inside `<c>...</c>`.
    inner: String,
    /// Decoded text for string-typed cells (used to find placeholders).
    text: Option<String>,
}

struct SheetModel {
    prefix: String,
    suffix: String,
    rows: BTreeMap<u32, Row>,
    dirty: bool,
}

impl SheetModel {
    fn to_xml(&self) -> String {
        let mut out = String::with_capacity(self.prefix.len() + self.suffix.len() + 1024);
        let mut prefix = self.prefix.clone();
        update_dimension(&mut prefix, &self.rows);
        out.push_str(&prefix);

        for (row_index, row) in &self.rows {
            out.push_str("<row");
            out.push_str(&format!(" r=\"{}\"", row_index + 1));
            for (key, value) in &row.attrs {
                out.push_str(&format!(" {key}=\"{value}\""));
            }
            if row.cells.is_empty() {
                out.push_str("/>");
                continue;
            }
            out.push('>');
            for cell in &row.cells {
                out.push_str("<c");
                out.push_str(&format!(" r=\"{}\"", cell_reference(cell.col, *row_index)));
                for (key, value) in &cell.attrs {
                    out.push_str(&format!(" {key}=\"{value}\""));
                }
                if cell.inner.is_empty() {
                    out.push_str("/>");
                } else {
                    out.push('>');
                    out.push_str(&cell.inner);
                    out.push_str("</c>");
                }
            }
            out.push_str("</row>");
        }

        out.push_str(&self.suffix);
        out
    }
}

fn parse_sheet_xml(xml: &str, shared_strings: &[String]) -> Result<SheetModel, ExcelError> {
    let open_index = xml.find("<sheetData").ok_or_else(|| {
        ExcelError::CommonError("template: worksheet has no <sheetData> element".to_owned())
    })?;
    let open_end = open_index
        + xml[open_index..]
            .find('>')
            .ok_or_else(|| ExcelError::CommonError("template: malformed <sheetData>".to_owned()))?
        + 1;
    let open_tag = &xml[open_index..open_end];

    let (prefix, suffix, body) = if open_tag.ends_with("/>") {
        (
            format!("{}<sheetData>", &xml[..open_index]),
            format!("</sheetData>{}", &xml[open_end..]),
            "",
        )
    } else {
        let close_index = xml.rfind("</sheetData>").ok_or_else(|| {
            ExcelError::CommonError("template: worksheet has no </sheetData>".to_owned())
        })?;
        (
            xml[..open_end].to_owned(),
            xml[close_index..].to_owned(),
            &xml[open_end..close_index],
        )
    };

    let mut rows: BTreeMap<u32, Row> = BTreeMap::new();
    if !body.trim().is_empty() {
        let mut reader = XmlReader::from_str(body);
        let mut next_row: u32 = 0;
        let mut current: Option<(u32, Row)> = None;

        loop {
            match reader.read_event().map_err(xml_error)? {
                Event::Start(element) if local_name(element.name().as_ref()) == "row" => {
                    let attrs = row_attrs(&element);
                    let row_index = attr_u32(&attrs, "r")
                        .map(|r| r.saturating_sub(1))
                        .unwrap_or(next_row);
                    current = Some((
                        row_index,
                        Row {
                            attrs,
                            cells: Vec::new(),
                        },
                    ));
                }
                Event::Empty(element) if local_name(element.name().as_ref()) == "row" => {
                    let attrs = row_attrs(&element);
                    let row_index = attr_u32(&attrs, "r")
                        .map(|r| r.saturating_sub(1))
                        .unwrap_or(next_row);
                    next_row = row_index + 1;
                    rows.entry(row_index).or_insert_with(|| Row {
                        attrs,
                        cells: Vec::new(),
                    });
                }
                Event::End(element) if local_name(element.name().as_ref()) == "row" => {
                    if let Some((row_index, mut row)) = current.take() {
                        next_row = row_index + 1;
                        row.cells.sort_by_key(|cell| cell.col);
                        let entry = rows.entry(row_index).or_default();
                        entry.attrs = row.attrs;
                        entry.cells.append(&mut row.cells);
                        entry.cells.sort_by_key(|cell| cell.col);
                    }
                }
                Event::Start(element) if local_name(element.name().as_ref()) == "c" => {
                    let attrs = cell_attrs(&element);
                    let inner = read_cell_inner(&mut reader)?;
                    push_parsed_cell(&mut current, attrs, inner, shared_strings)?;
                }
                Event::Empty(element) if local_name(element.name().as_ref()) == "c" => {
                    let attrs = cell_attrs(&element);
                    push_parsed_cell(&mut current, attrs, String::new(), shared_strings)?;
                }
                Event::Eof => break,
                _ => {}
            }
        }
        if let Some((row_index, mut row)) = current.take() {
            next_row = row_index + 1;
            row.cells.sort_by_key(|cell| cell.col);
            let entry = rows.entry(row_index).or_default();
            entry.attrs = row.attrs;
            entry.cells.append(&mut row.cells);
            entry.cells.sort_by_key(|cell| cell.col);
        }
        let _ = next_row;
    }

    Ok(SheetModel {
        prefix,
        suffix,
        rows,
        dirty: false,
    })
}

fn push_parsed_cell(
    current: &mut Option<(u32, Row)>,
    attrs: Vec<(String, String)>,
    inner: String,
    shared_strings: &[String],
) -> Result<(), ExcelError> {
    let Some((_, row)) = current.as_mut() else {
        return Err(ExcelError::CommonError(
            "template: cell outside of a row".to_owned(),
        ));
    };
    let col = attr_value(&attrs, "r")
        .and_then(cell_reference_column)
        .unwrap_or_else(|| row.cells.last().map(|cell| cell.col + 1).unwrap_or(0));
    let text = decode_cell_text(&attrs, &inner, shared_strings);
    row.cells.push(Cell {
        col,
        attrs,
        inner,
        text,
    });
    Ok(())
}

/// Read everything inside `<c>...</c>` (the opening tag has already been consumed).
fn read_cell_inner(reader: &mut XmlReader<&[u8]>) -> Result<String, ExcelError> {
    let mut inner = String::new();
    let mut depth: u32 = 0;
    loop {
        match reader.read_event().map_err(xml_error)? {
            Event::Start(element) => {
                depth += 1;
                write_start_tag(&mut inner, &element, false);
            }
            Event::Empty(element) => write_start_tag(&mut inner, &element, true),
            Event::End(element) => {
                let name = element.name();
                let local = local_name(name.as_ref());
                if depth == 0 && local == "c" {
                    break;
                }
                depth = depth.saturating_sub(1);
                inner.push_str("</");
                inner.push_str(name.as_ref());
                inner.push('>');
            }
            Event::Text(text) => inner.push_str(text.as_ref()),
            Event::CData(text) => {
                inner.push_str("<![CDATA[");
                inner.push_str(&text.xml10_content());
                inner.push_str("]]>");
            }
            Event::GeneralRef(reference) => {
                inner.push('&');
                inner.push_str(reference.as_ref());
                inner.push(';');
            }
            Event::Eof => break,
            _ => {}
        }
    }
    Ok(inner)
}

fn write_start_tag(out: &mut String, element: &BytesStart<'_>, self_closing: bool) {
    out.push('<');
    out.push_str(element.name().as_ref());
    for (key, value) in attrs_from_start(element) {
        out.push(' ');
        out.push_str(&key);
        out.push_str("=\"");
        out.push_str(&value);
        out.push('"');
    }
    if self_closing {
        out.push_str("/>");
    } else {
        out.push('>');
    }
}

// ---------------------------------------------------------------------------------------------
// Placeholder parsing and evaluation
// ---------------------------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq)]
enum TextPart {
    Literal(String),
    Var {
        is_collection: bool,
        prefix: Option<String>,
        field: String,
    },
}

fn parse_template_text(text: &str) -> Option<Vec<TextPart>> {
    let chars: Vec<char> = text.chars().collect();
    let mut parts: Vec<TextPart> = Vec::new();
    let mut literal = String::new();
    let mut has_var = false;
    let mut index = 0;

    while index < chars.len() {
        let ch = chars[index];
        if ch == '\\' && index + 1 < chars.len() && matches!(chars[index + 1], '{' | '}') {
            literal.push(chars[index + 1]);
            index += 2;
            continue;
        }
        if ch == '{' {
            let mut probe = index + 1;
            let mut content = String::new();
            let mut closed = false;
            while probe < chars.len() {
                let current = chars[probe];
                if current == '\\'
                    && probe + 1 < chars.len()
                    && matches!(chars[probe + 1], '{' | '}')
                {
                    content.push(chars[probe + 1]);
                    probe += 2;
                    continue;
                }
                if current == '}' {
                    closed = true;
                    break;
                }
                if current == '{' {
                    break;
                }
                content.push(current);
                probe += 1;
            }
            if closed && !content.is_empty() {
                if !literal.is_empty() {
                    parts.push(TextPart::Literal(std::mem::take(&mut literal)));
                }
                if let Some(dot) = content.find('.') {
                    let prefix_part = &content[..dot];
                    let field = &content[dot + 1..];
                    if !field.is_empty() {
                        parts.push(TextPart::Var {
                            is_collection: true,
                            prefix: if prefix_part.is_empty() {
                                None
                            } else {
                                Some(prefix_part.to_owned())
                            },
                            field: field.to_owned(),
                        });
                        has_var = true;
                    }
                } else {
                    parts.push(TextPart::Var {
                        is_collection: false,
                        prefix: None,
                        field: content,
                    });
                    has_var = true;
                }
                index = probe + 1;
                continue;
            }
        }
        literal.push(ch);
        index += 1;
    }

    if !literal.is_empty() {
        parts.push(TextPart::Literal(literal));
    }
    if has_var { Some(parts) } else { None }
}

fn lookup_pair<'a>(
    pairs: &'a [(&str, &'a CellValue)],
    field: &str,
) -> Option<&'a CellValue> {
    pairs
        .iter()
        .find(|(key, _)| *key == field)
        .map(|(_, value)| *value)
}

fn lookup_item<'a>(item: &'a [(String, CellValue)], field: &str) -> Option<&'a CellValue> {
    item.iter()
        .find(|(key, _)| key == field)
        .map(|(_, value)| value)
}

fn row_item_values<T: ExcelRow>(item: &T) -> Result<Vec<(String, CellValue)>, ExcelError> {
    let row = item.to_excel_row()?;
    if let Some(columns) = T::excel_columns() {
        return Ok(columns
            .into_iter()
            .zip(row.cells.into_iter())
            .map(|(column, value)| (column.name().to_owned(), value))
            .collect());
    }
    let headers = row.headers.clone().unwrap_or_default();
    Ok(headers
        .iter()
        .cloned()
        .zip(row.cells.into_iter())
        .collect())
}

fn placeholder_text(part: &TextPart) -> String {
    match part {
        TextPart::Literal(literal) => literal.clone(),
        TextPart::Var {
            is_collection,
            prefix,
            field,
        } => {
            if *is_collection {
                format!("{{{}.{field}}}", prefix.as_deref().unwrap_or(""))
            } else {
                format!("{{{field}}}")
            }
        }
    }
}

/// Replace the placeholders of one cell inside a repeated list row with the values of one item.
/// Cells without a matching collection placeholder are left untouched.
fn fill_collection_cell(
    cell: &mut Cell,
    item: &[(String, CellValue)],
    prefix: Option<&str>,
    config: &FillConfig,
) {
    let Some(text) = cell.text.clone() else {
        return;
    };
    let Some(parts) = parse_template_text(&text) else {
        return;
    };

    let matches_prefix = |var_prefix: &Option<String>| -> bool {
        match (var_prefix.as_deref(), prefix) {
            (None, None) => true,
            (None, Some("")) => true,
            (Some(left), Some(right)) => left == right,
            _ => false,
        }
    };

    let has_matching = parts.iter().any(|part| {
        matches!(part, TextPart::Var { is_collection: true, prefix: var_prefix, .. }
            if matches_prefix(var_prefix))
    });
    if !has_matching {
        return;
    }

    if parts.len() == 1 {
        if let TextPart::Var {
            is_collection: true,
            prefix: var_prefix,
            field,
        } = &parts[0]
        {
            if matches_prefix(var_prefix) {
                let value = lookup_item(item, field)
                    .cloned()
                    .unwrap_or(CellValue::Empty);
                set_cell_value(cell, &value, config.auto_style);
                return;
            }
        }
    }

    let mut output = String::new();
    for part in &parts {
        match part {
            TextPart::Literal(literal) => output.push_str(literal),
            TextPart::Var {
                is_collection: true,
                prefix: var_prefix,
                field,
            } if matches_prefix(var_prefix) => {
                if let Some(value) = lookup_item(item, field) {
                    output.push_str(&value.to_string());
                }
            }
            other => output.push_str(&placeholder_text(other)),
        }
    }
    set_cell_value(cell, &CellValue::String(output), config.auto_style);
}

// ---------------------------------------------------------------------------------------------
// List state and row/column expansion
// ---------------------------------------------------------------------------------------------

struct VerticalList {
    start_row: u32,
    template_rows: Vec<Row>,
    next_row: u32,
    first_done: bool,
}

struct HorizontalSlot {
    row: u32,
    col: u32,
    template: Cell,
    next_col: u32,
    first_done: bool,
}

struct ListState {
    vertical: Option<VerticalList>,
    horizontal: Vec<HorizontalSlot>,
}

impl ListState {
    fn new() -> Self {
        Self {
            vertical: None,
            horizontal: Vec::new(),
        }
    }

    fn ensure_discovered_vertical(&mut self, model: &SheetModel, prefix: Option<&str>) {
        if self.vertical.is_some() {
            return;
        }
        let mut matching_rows = Vec::new();
        for (row_index, row) in &model.rows {
            if row
                .cells
                .iter()
                .any(|cell| cell_matches(cell, prefix))
            {
                matching_rows.push(*row_index);
            }
        }
        if matching_rows.is_empty() {
            return;
        }
        let start_row = matching_rows[0];
        let end_row = *matching_rows.last().expect("non-empty");
        let mut template_rows = Vec::with_capacity((end_row - start_row + 1) as usize);
        for row_index in start_row..=end_row {
            template_rows.push(model.rows.get(&row_index).cloned().unwrap_or_default());
        }
        self.vertical = Some(VerticalList {
            start_row,
            template_rows,
            next_row: start_row,
            first_done: false,
        });
    }

    fn ensure_discovered_horizontal(&mut self, model: &SheetModel, prefix: Option<&str>) {
        if !self.horizontal.is_empty() {
            return;
        }
        for (row_index, row) in &model.rows {
            for cell in &row.cells {
                if cell_matches(cell, prefix) {
                    self.horizontal.push(HorizontalSlot {
                        row: *row_index,
                        col: cell.col,
                        template: cell.clone(),
                        next_col: cell.col,
                        first_done: false,
                    });
                }
            }
        }
    }
}

/// Whether a cell contains a collection placeholder matching `prefix` (`None` / `""` matches
/// `{.field}`, `Some("list")` matches `{list.field}`).
fn cell_matches(cell: &Cell, prefix: Option<&str>) -> bool {
    let Some(text) = &cell.text else {
        return false;
    };
    let Some(parts) = parse_template_text(text) else {
        return false;
    };
    let wanted = prefix.filter(|value| !value.is_empty());
    parts.iter().any(|part| {
        matches!(
            part,
            TextPart::Var {
                is_collection: true,
                prefix: var_prefix,
                ..
            } if var_prefix.as_deref() == wanted
        )
    })
}

fn fill_vertical(
    model: &mut SheetModel,
    state: &mut VerticalList,
    items: &[Vec<(String, CellValue)>],
    prefix: Option<&str>,
    config: &FillConfig,
) {
    let height = state.template_rows.len() as u32;
    if height == 0 {
        return;
    }
    let count = items.len() as u32;
    let generated_count = count * height;

    if !state.first_done {
        let base = state.start_row;
        let generated = build_vertical_rows(&state.template_rows, items, prefix, config, base);
        let delta = generated_count - height;
        if delta > 0 {
            // Rows after the template block move down by `delta`: shift merged ranges, filters,
            // validation ranges and formula references that point into the moved region.
            shift_sheet_references(model, base + height, delta);
        }

        let mut below = model.rows.split_off(&base);
        for row_index in base..base + height {
            below.remove(&row_index);
        }
        if delta > 0 {
            for (row_index, row) in below {
                model.rows.insert(row_index + delta, row);
            }
        } else {
            model.rows.extend(below);
        }
        for (row_index, row) in generated {
            model.rows.insert(row_index, row);
        }
        state.first_done = true;
        state.next_row = base + generated_count;
    } else {
        let base = state.next_row;
        let generated = build_vertical_rows(&state.template_rows, items, prefix, config, base);
        if generated_count > 0 {
            shift_sheet_references(model, base, generated_count);
        }
        let below = model.rows.split_off(&base);
        for (row_index, row) in below {
            model.rows.insert(row_index + generated_count, row);
        }
        for (row_index, row) in generated {
            model.rows.insert(row_index, row);
        }
        state.next_row = base + generated_count;
    }
    model.dirty = true;
}

fn build_vertical_rows(
    template_rows: &[Row],
    items: &[Vec<(String, CellValue)>],
    prefix: Option<&str>,
    config: &FillConfig,
    base_row: u32,
) -> Vec<(u32, Row)> {
    let height = template_rows.len() as u32;
    let mut generated = Vec::with_capacity(items.len() * template_rows.len());
    for (item_index, item) in items.iter().enumerate() {
        for (offset, template_row) in template_rows.iter().enumerate() {
            let mut row = template_row.clone();
            for cell in &mut row.cells {
                fill_collection_cell(cell, item, prefix, config);
            }
            let row_index = base_row + item_index as u32 * height + offset as u32;
            generated.push((row_index, row));
        }
    }
    generated
}

fn fill_horizontal(
    model: &mut SheetModel,
    slots: &mut [HorizontalSlot],
    items: &[Vec<(String, CellValue)>],
    prefix: Option<&str>,
    config: &FillConfig,
) {
    let count = items.len() as u32;
    for slot in slots.iter_mut() {
        let base_col = if slot.first_done {
            slot.next_col
        } else {
            slot.col
        };
        let row = model.rows.entry(slot.row).or_default();
        for (item_index, item) in items.iter().enumerate() {
            let mut cell = slot.template.clone();
            fill_collection_cell(&mut cell, item, prefix, config);
            cell.col = base_col + item_index as u32;
            upsert_cell(row, cell);
        }
        slot.first_done = true;
        slot.next_col = base_col + count;
    }
    model.dirty = true;
}

fn upsert_cell(row: &mut Row, cell: Cell) {
    match row
        .cells
        .binary_search_by_key(&cell.col, |existing| existing.col)
    {
        Ok(index) => row.cells[index] = cell,
        Err(index) => row.cells.insert(index, cell),
    }
}

// ---------------------------------------------------------------------------------------------
// Cell value writing
// ---------------------------------------------------------------------------------------------

fn set_cell_value(cell: &mut Cell, value: &CellValue, auto_style: bool) {
    if !auto_style {
        remove_attr(&mut cell.attrs, "s");
    }
    let value = match value {
        CellValue::Rich(rich) => &rich.value,
        other => other,
    };
    remove_attr(&mut cell.attrs, "t");
    match value {
        CellValue::Empty => {
            cell.inner.clear();
            cell.text = None;
        }
        CellValue::String(text) => {
            set_attr(&mut cell.attrs, "t", "inlineStr");
            cell.inner = format!(
                "<is><t xml:space=\"preserve\">{}</t></is>",
                escape_xml(text)
            );
            cell.text = Some(text.clone());
        }
        CellValue::Number(number) if number.is_finite() => {
            cell.inner = format!("<v>{}</v>", format_number(*number));
            cell.text = None;
        }
        CellValue::Number(number) => {
            let text = number.to_string();
            set_attr(&mut cell.attrs, "t", "inlineStr");
            cell.inner = format!(
                "<is><t xml:space=\"preserve\">{}</t></is>",
                escape_xml(&text)
            );
            cell.text = Some(text);
        }
        CellValue::Bool(flag) => {
            set_attr(&mut cell.attrs, "t", "b");
            cell.inner = format!("<v>{}</v>", if *flag { 1 } else { 0 });
            cell.text = None;
        }
        CellValue::DateTime { serial, .. } => {
            cell.inner = format!("<v>{}</v>", format_number(*serial));
            cell.text = None;
        }
        CellValue::Formula { formula, value } => {
            let expression = formula.strip_prefix('=').unwrap_or(formula);
            remove_attr(&mut cell.attrs, "t");
            let cached = match value.plain() {
                CellValue::Empty => String::new(),
                CellValue::String(text) => {
                    set_attr(&mut cell.attrs, "t", "str");
                    format!("<v>{}</v>", escape_xml(text))
                }
                CellValue::Number(number) if number.is_finite() => {
                    format!("<v>{}</v>", format_number(*number))
                }
                CellValue::Number(number) => {
                    set_attr(&mut cell.attrs, "t", "str");
                    format!("<v>{}</v>", escape_xml(&number.to_string()))
                }
                CellValue::Bool(flag) => {
                    set_attr(&mut cell.attrs, "t", "b");
                    format!("<v>{}</v>", if *flag { 1 } else { 0 })
                }
                CellValue::DateTime { serial, .. } => {
                    format!("<v>{}</v>", format_number(*serial))
                }
                CellValue::Rich(_) | CellValue::Formula { .. } => {
                    unreachable!("plain() unwraps rich and formula cells")
                }
            };
            cell.inner = format!("<f>{}</f>{}", escape_xml(expression), cached);
            cell.text = None;
        }
        CellValue::Rich(_) => unreachable!("unwrapped above"),
    }
}

fn format_number(value: f64) -> String {
    if value.is_finite() && value.fract() == 0.0 && value.abs() < 1e15 {
        format!("{}", value as i64)
    } else {
        value.to_string()
    }
}

fn escape_xml(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            other => out.push(other),
        }
    }
    out
}

// ---------------------------------------------------------------------------------------------
// XML helpers
// ---------------------------------------------------------------------------------------------

fn xml_error(error: impl std::fmt::Display) -> ExcelError {
    ExcelError::CommonError(format!("template: invalid xml: {error}"))
}

fn parse_sheet_list(workbook_xml: &str) -> Result<Vec<(String, String)>, ExcelError> {
    let mut reader = XmlReader::from_str(workbook_xml);
    let mut sheets = Vec::new();
    loop {
        match reader.read_event().map_err(xml_error)? {
            Event::Start(element) | Event::Empty(element) => {
                if local_name(element.name().as_ref()) == "sheet" {
                    let attrs = attrs_from_start(&element);
                    let name = attr_value(&attrs, "name").unwrap_or("").to_owned();
                    let rid = attr_value(&attrs, "id").unwrap_or("").to_owned();
                    if !name.is_empty() && !rid.is_empty() {
                        sheets.push((name, rid));
                    }
                }
            }
            Event::Eof => break,
            _ => {}
        }
    }
    Ok(sheets)
}

fn parse_relationships(rels_xml: &str) -> Result<HashMap<String, String>, ExcelError> {
    let mut reader = XmlReader::from_str(rels_xml);
    let mut relationships = HashMap::new();
    loop {
        match reader.read_event().map_err(xml_error)? {
            Event::Start(element) | Event::Empty(element) => {
                if local_name(element.name().as_ref()) == "Relationship" {
                    let attrs = attrs_from_start(&element);
                    let id = attr_value(&attrs, "Id").unwrap_or("").to_owned();
                    let target = attr_value(&attrs, "Target").unwrap_or("").to_owned();
                    if !id.is_empty() && !target.is_empty() {
                        relationships.insert(id, target);
                    }
                }
            }
            Event::Eof => break,
            _ => {}
        }
    }
    Ok(relationships)
}

fn parse_shared_strings(xml: &str) -> Result<Vec<String>, ExcelError> {
    let mut reader = XmlReader::from_str(xml);
    let mut strings = Vec::new();
    let mut current = String::new();
    let mut in_si = false;
    let mut in_t = false;
    let mut skip_depth: u32 = 0;

    loop {
        match reader.read_event().map_err(xml_error)? {
            Event::Start(element) => match local_name(element.name().as_ref()) {
                "si" => {
                    in_si = true;
                    current.clear();
                }
                "rPh" => skip_depth += 1,
                "t" => {
                    if in_si && skip_depth == 0 {
                        in_t = true;
                    }
                }
                _ => {}
            },
            Event::Empty(element) => {
                if local_name(element.name().as_ref()) == "si" {
                    strings.push(String::new());
                }
            }
            Event::End(element) => match local_name(element.name().as_ref()) {
                "si" => {
                    if in_si {
                        strings.push(std::mem::take(&mut current));
                        in_si = false;
                    }
                }
                "rPh" => skip_depth = skip_depth.saturating_sub(1),
                "t" => in_t = false,
                _ => {}
            },
            Event::Text(text) => {
                if in_t {
                    current.push_str(&text.xml10_content());
                }
            }
            Event::CData(text) => {
                if in_t {
                    current.push_str(&text.xml10_content());
                }
            }
            Event::GeneralRef(reference) => {
                if in_t {
                    append_entity_text(&mut current, &reference)?;
                }
            }
            Event::Eof => break,
            _ => {}
        }
    }
    Ok(strings)
}

fn append_entity_text(out: &mut String, reference: &BytesRef<'_>) -> Result<(), ExcelError> {
    let name: &str = reference.as_ref();
    if let Some(resolved) = quick_xml::escape::resolve_xml_entity(name) {
        out.push_str(resolved);
        return Ok(());
    }
    if let Some(ch) = reference.resolve_char_ref().map_err(xml_error)? {
        out.push(ch);
        return Ok(());
    }
    out.push('&');
    out.push_str(name);
    out.push(';');
    Ok(())
}

fn extract_tag_text(xml: &str, tag: &str) -> String {
    let mut reader = XmlReader::from_str(xml);
    let mut out = String::new();
    let mut inside = false;
    let mut skip_depth: u32 = 0;
    loop {
        match reader.read_event() {
            Ok(Event::Start(element)) => {
                let raw = element.name();
                let name = local_name(raw.as_ref());
                if name == "rPh" {
                    skip_depth += 1;
                } else if name == tag && skip_depth == 0 {
                    inside = true;
                }
            }
            Ok(Event::End(element)) => {
                let raw = element.name();
                let name = local_name(raw.as_ref());
                if name == "rPh" {
                    skip_depth = skip_depth.saturating_sub(1);
                } else if name == tag {
                    inside = false;
                }
            }
            Ok(Event::Text(text)) => {
                if inside && skip_depth == 0 {
                    out.push_str(text.as_ref());
                }
            }
            Ok(Event::CData(text)) => {
                if inside && skip_depth == 0 {
                    out.push_str(&text.xml10_content());
                }
            }
            Ok(Event::GeneralRef(reference)) => {
                if inside && skip_depth == 0 {
                    let _ = append_entity_text(&mut out, &reference);
                }
            }
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
    out
}

fn decode_cell_text(
    attrs: &[(String, String)],
    inner: &str,
    shared_strings: &[String],
) -> Option<String> {
    match attr_value(attrs, "t")? {
        "s" => {
            let index: usize = extract_tag_text(inner, "v").trim().parse().ok()?;
            shared_strings.get(index).cloned()
        }
        "inlineStr" => Some(extract_tag_text(inner, "t")),
        "str" => Some(extract_tag_text(inner, "v")),
        _ => None,
    }
}

fn attrs_from_start(element: &BytesStart<'_>) -> Vec<(String, String)> {
    let mut attributes = element.attributes();
    attributes.with_checks(false);
    let mut out = Vec::new();
    for attr in attributes.flatten() {
        out.push((attr.key.as_ref().to_owned(), attr.value.to_string()));
    }
    out
}

fn row_attrs(element: &BytesStart<'_>) -> Vec<(String, String)> {
    attrs_from_start(element)
        .into_iter()
        .filter(|(key, _)| !matches!(local_name(key), "r" | "spans"))
        .collect()
}

fn cell_attrs(element: &BytesStart<'_>) -> Vec<(String, String)> {
    attrs_from_start(element)
        .into_iter()
        .filter(|(key, _)| local_name(key) != "r")
        .collect()
}

fn attr_value<'a>(attrs: &'a [(String, String)], name: &str) -> Option<&'a str> {
    attrs
        .iter()
        .find(|(key, _)| local_name(key) == name)
        .map(|(_, value)| value.as_str())
}

fn attr_u32(attrs: &[(String, String)], name: &str) -> Option<u32> {
    attr_value(attrs, name).and_then(|value| value.trim().parse().ok())
}

fn set_attr(attrs: &mut Vec<(String, String)>, name: &str, value: impl Into<String>) {
    if let Some(slot) = attrs
        .iter_mut()
        .find(|(key, _)| local_name(key) == name)
    {
        slot.1 = value.into();
    } else {
        attrs.push((name.to_owned(), value.into()));
    }
}

fn remove_attr(attrs: &mut Vec<(String, String)>, name: &str) {
    attrs.retain(|(key, _)| local_name(key) != name);
}

fn local_name(name: &str) -> &str {
    match name.rfind(':') {
        Some(index) => &name[index + 1..],
        None => name,
    }
}

fn normalize_target(target: &str) -> String {
    if let Some(stripped) = target.strip_prefix('/') {
        stripped.to_owned()
    } else if target.starts_with("xl/") {
        target.to_owned()
    } else {
        format!("xl/{target}")
    }
}

fn cell_reference_column(reference: &str) -> Option<u32> {
    let mut column: u32 = 0;
    let mut any = false;
    for byte in reference.bytes() {
        if byte.is_ascii_alphabetic() {
            any = true;
            column = column
                .checked_mul(26)?
                .checked_add((byte.to_ascii_uppercase() - b'A' + 1) as u32)?;
        } else {
            break;
        }
    }
    if any {
        column.checked_sub(1)
    } else {
        None
    }
}

fn column_letters(mut column: u32) -> String {
    // `column` is 1-based.
    let mut letters = Vec::new();
    while column > 0 {
        let remainder = (column - 1) % 26;
        letters.push(b'A' + remainder as u8);
        column = (column - 1) / 26;
    }
    letters.reverse();
    String::from_utf8(letters).unwrap_or_default()
}

fn cell_reference(col: u32, row: u32) -> String {
    format!("{}{}", column_letters(col + 1), row + 1)
}

fn update_dimension(prefix: &mut String, rows: &BTreeMap<u32, Row>) {
    let Some(tag_start) = prefix.find("<dimension") else {
        return;
    };
    let Some(tag_rel_end) = prefix[tag_start..].find('>') else {
        return;
    };
    let tag_end = tag_start + tag_rel_end + 1;
    let tag = &prefix[tag_start..tag_end];
    let Some(ref_start_rel) = tag.find("ref=\"") else {
        return;
    };
    let value_start = tag_start + ref_start_rel + 5;
    let Some(value_end_rel) = prefix[value_start..].find('"') else {
        return;
    };
    let value_end = value_start + value_end_rel;

    let mut max_row: Option<u32> = None;
    let mut max_col: Option<u32> = None;
    for (row_index, row) in rows {
        if row.cells.is_empty() {
            continue;
        }
        max_row = Some(max_row.map_or(*row_index, |current| current.max(*row_index)));
        for cell in &row.cells {
            max_col = Some(max_col.map_or(cell.col, |current| current.max(cell.col)));
        }
    }
    let reference = match (max_row, max_col) {
        (Some(row), Some(col)) => format!("A1:{}", cell_reference(col, row)),
        _ => "A1".to_owned(),
    };
    prefix.replace_range(value_start..value_end, &reference);
}

// ---------------------------------------------------------------------------------------------
// Row shift reference maintenance
// ---------------------------------------------------------------------------------------------

/// Shift merged ranges, filter/validation ranges and formula references after `delta` rows are
/// inserted at zero-based row `first_row` (all rows `>= first_row` moved down by `delta`).
fn shift_sheet_references(model: &mut SheetModel, first_row: u32, delta: u32) {
    if delta == 0 {
        return;
    }
    model.prefix = shift_range_refs_in_xml(&model.prefix, first_row, delta);
    model.suffix = shift_range_refs_in_xml(&model.suffix, first_row, delta);
    for row in model.rows.values_mut() {
        for cell in &mut row.cells {
            if cell.inner.contains("<f") {
                cell.inner = shift_formulas_in_inner(&cell.inner, first_row, delta);
            }
        }
    }
}

/// Rewrite `ref` / `sqref` attributes of sheet level elements (`mergeCell`, `conditionalFormatting`,
/// `dataValidation`, `hyperlink`, `autoFilter`, ...) whose rows fall at or after `first_row`.
fn shift_range_refs_in_xml(xml: &str, first_row: u32, delta: u32) -> String {
    let mut out = String::with_capacity(xml.len() + 32);
    let mut rest = xml;
    while let Some(lt) = rest.find('<') {
        out.push_str(&rest[..lt]);
        let after = &rest[lt..];
        if let Some(end) = special_markup_len(after) {
            out.push_str(&after[..end]);
            rest = &after[end..];
            continue;
        }
        let Some(tag_end) = find_tag_end(after) else {
            out.push_str(after);
            rest = "";
            break;
        };
        let tag = &after[..tag_end];
        if !tag.starts_with("</") && !tag.starts_with("<!") && !tag.starts_with("<?") {
            let content = &tag[1..];
            let name_len = content
                .find(|c: char| c.is_whitespace() || c == '/' || c == '>')
                .unwrap_or(content.len());
            let local = local_name(&content[..name_len]);
            let attr = match local {
                "mergeCell" | "hyperlink" | "autoFilter" => Some("ref"),
                "conditionalFormatting" | "dataValidation" | "protectedRange" | "ignoredError" => {
                    Some("sqref")
                }
                _ => None,
            };
            match attr {
                Some(attr) => out.push_str(&rewrite_attr_value(tag, attr, |value| {
                    shift_ref_list(value, first_row, delta)
                })),
                None => out.push_str(tag),
            }
        } else {
            out.push_str(tag);
        }
        rest = &after[tag_end..];
    }
    out.push_str(rest);
    out
}

/// Length of a comment / CDATA / processing instruction block starting at `s`.
fn special_markup_len(s: &str) -> Option<usize> {
    if s.starts_with("<!--") {
        return s.find("-->").map(|end| end + 3);
    }
    if s.starts_with("<![CDATA[") {
        return s.find("]]>").map(|end| end + 3);
    }
    if s.starts_with("<?") {
        return s.find("?>").map(|end| end + 2);
    }
    if s.starts_with("<!") {
        return find_tag_end(s);
    }
    None
}

/// Find the closing `>` of a tag, ignoring `>` inside quoted attribute values.
fn find_tag_end(s: &str) -> Option<usize> {
    let mut quote: Option<u8> = None;
    for (index, byte) in s.bytes().enumerate() {
        match quote {
            Some(active) if byte == active => quote = None,
            Some(_) => {}
            None if byte == b'"' || byte == b'\'' => quote = Some(byte),
            None if byte == b'>' => return Some(index + 1),
            _ => {}
        }
    }
    None
}

/// Replace the value of `attr_name="..."` inside a single start/empty tag.
fn rewrite_attr_value(tag: &str, attr_name: &str, map: impl Fn(&str) -> String) -> String {
    let needle = format!("{attr_name}=\"");
    let mut out = String::with_capacity(tag.len() + 16);
    let mut rest = tag;
    while let Some(pos) = rest.find(&needle) {
        let boundary = rest[..pos]
            .chars()
            .next_back()
            .is_some_and(|ch| ch.is_whitespace());
        if !boundary {
            let end = pos + needle.len();
            out.push_str(&rest[..end]);
            rest = &rest[end..];
            continue;
        }
        out.push_str(&rest[..pos + needle.len()]);
        let after = &rest[pos + needle.len()..];
        match after.find('"') {
            Some(end) => {
                out.push_str(&map(&after[..end]));
                out.push('"');
                rest = &after[end + 1..];
            }
            None => {
                out.push_str(after);
                rest = "";
                break;
            }
        }
    }
    out.push_str(rest);
    out
}

fn shift_ref_list(value: &str, first_row: u32, delta: u32) -> String {
    let parts: Vec<String> = value
        .split_whitespace()
        .map(|token| {
            if token.contains('!') {
                return token.to_owned();
            }
            match token.split_once(':') {
                Some((start, end)) => format!(
                    "{}:{}",
                    shift_a1_endpoint(start, first_row, delta),
                    shift_a1_endpoint(end, first_row, delta)
                ),
                None => shift_a1_endpoint(token, first_row, delta),
            }
        })
        .collect();
    if parts.is_empty() {
        value.to_owned()
    } else {
        parts.join(" ")
    }
}

fn shift_a1_endpoint(text: &str, first_row: u32, delta: u32) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mut index = 0;
    let mut prefix = String::new();
    if chars.first() == Some(&'$') {
        prefix.push('$');
        index += 1;
    }
    let letters_start = index;
    while index < chars.len() && chars[index].is_ascii_alphabetic() {
        index += 1;
    }
    if index == letters_start {
        return text.to_owned();
    }
    prefix.extend(&chars[letters_start..index]);
    if chars.get(index) == Some(&'$') {
        prefix.push('$');
        index += 1;
    }
    let digits_start = index;
    while index < chars.len() && chars[index].is_ascii_digit() {
        index += 1;
    }
    if index == digits_start || index != chars.len() {
        return text.to_owned();
    }
    let Ok(row) = chars[digits_start..index]
        .iter()
        .collect::<String>()
        .parse::<u32>()
    else {
        return text.to_owned();
    };
    if row == 0 {
        return text.to_owned();
    }
    let new_row = if row - 1 >= first_row {
        row.saturating_add(delta)
    } else {
        row
    };
    format!("{prefix}{new_row}")
}

/// Shift references inside every `<f>` formula element contained in a cell's raw XML.
fn shift_formulas_in_inner(inner: &str, first_row: u32, delta: u32) -> String {
    let mut out = String::with_capacity(inner.len() + 16);
    let mut pos = 0;
    while let Some(rel) = inner[pos..].find("<f") {
        let start = pos + rel;
        let after_name = &inner[start + 2..];
        let tag_like = after_name.starts_with('>')
            || after_name.starts_with('/')
            || after_name.starts_with(|ch: char| ch.is_whitespace());
        if !tag_like {
            out.push_str(&inner[pos..start + 2]);
            pos = start + 2;
            continue;
        }
        let Some(open_end_rel) = inner[start..].find('>') else {
            break;
        };
        let open_end = start + open_end_rel + 1;
        let open_tag = &inner[start..open_end];
        out.push_str(&inner[pos..open_end]);
        if open_tag.ends_with("/>") {
            pos = open_end;
            continue;
        }
        let Some(close_rel) = inner[open_end..].find("</f>") else {
            pos = open_end;
            continue;
        };
        let close_start = open_end + close_rel;
        let content = &inner[open_end..close_start];
        out.push_str(&shift_formula_text(content, first_row, delta));
        out.push_str("</f>");
        pos = close_start + 4;
    }
    out.push_str(&inner[pos..]);
    out
}

/// Shift A1 references in formula text whose row is at or after `first_row`.
///
/// String literals and quoted sheet names are skipped; function names such as `LOG10(` and
/// identifiers are left untouched. Absolute/mixed `$` markers are preserved.
fn shift_formula_text(formula: &str, first_row: u32, delta: u32) -> String {
    let chars: Vec<char> = formula.chars().collect();
    let mut out = String::with_capacity(formula.len() + 16);
    let mut index = 0;
    while index < chars.len() {
        let ch = chars[index];
        if ch == '"' {
            out.push(ch);
            index += 1;
            while index < chars.len() {
                let current = chars[index];
                out.push(current);
                index += 1;
                if current == '"' {
                    if chars.get(index) == Some(&'"') {
                        out.push('"');
                        index += 1;
                    } else {
                        break;
                    }
                }
            }
            continue;
        }
        if ch == '\'' {
            out.push(ch);
            index += 1;
            while index < chars.len() {
                let current = chars[index];
                out.push(current);
                index += 1;
                if current == '\'' {
                    if chars.get(index) == Some(&'\'') {
                        out.push('\'');
                        index += 1;
                    } else {
                        break;
                    }
                }
            }
            continue;
        }
        if (ch == '$' || ch.is_ascii_alphabetic()) && ref_start_boundary(&chars, index) {
            if let Some((end, text)) = parse_formula_ref(&chars, index, first_row, delta) {
                out.push_str(&text);
                index = end;
                continue;
            }
        }
        out.push(ch);
        index += 1;
    }
    out
}

fn ref_start_boundary(chars: &[char], index: usize) -> bool {
    match index.checked_sub(1).and_then(|prev| chars.get(prev)) {
        Some(prev) => !(prev.is_ascii_alphanumeric() || matches!(prev, '_' | '.' | '$')),
        None => true,
    }
}

/// Parse an A1 reference starting at `start`; returns the end index and shifted text when it is
/// a valid reference.
fn parse_formula_ref(
    chars: &[char],
    start: usize,
    first_row: u32,
    delta: u32,
) -> Option<(usize, String)> {
    let mut index = start;
    let mut prefix = String::new();
    if chars.get(index) == Some(&'$') {
        prefix.push('$');
        index += 1;
    }
    let letters_start = index;
    while index < chars.len() && chars[index].is_ascii_alphabetic() {
        index += 1;
    }
    let letter_count = index - letters_start;
    if letter_count == 0 || letter_count > 3 {
        return None;
    }
    let mut column: u32 = 0;
    for ch in &chars[letters_start..index] {
        column = column
            .checked_mul(26)?
            .checked_add((ch.to_ascii_uppercase() as u32) - ('A' as u32) + 1)?;
    }
    if column == 0 || column > 16_384 {
        return None;
    }
    prefix.extend(&chars[letters_start..index]);
    if chars.get(index) == Some(&'$') {
        prefix.push('$');
        index += 1;
    }
    let digits_start = index;
    while index < chars.len() && chars[index].is_ascii_digit() {
        index += 1;
    }
    if index == digits_start {
        return None;
    }
    if let Some(next) = chars.get(index) {
        if next.is_ascii_alphanumeric() || matches!(next, '_' | '.' | '!' | '(') {
            return None;
        }
    }
    let row_text: String = chars[digits_start..index].iter().collect();
    let row: u64 = row_text.parse().ok()?;
    if row == 0 || row > 1_048_576 {
        return None;
    }
    let original: String = chars[start..index].iter().collect();
    if (row - 1) as u32 >= first_row {
        let new_row = row.checked_add(delta as u64)?;
        if new_row > 1_048_576 {
            return Some((index, original));
        }
        Some((index, format!("{prefix}{new_row}")))
    } else {
        Some((index, original))
    }
}
