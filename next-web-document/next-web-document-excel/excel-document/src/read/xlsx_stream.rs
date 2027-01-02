use std::borrow::Cow;
use std::collections::HashMap;
use std::io::{BufReader, Read, Seek};

use quick_xml::events::{BytesRef, BytesStart, Event};
use quick_xml::Reader as XmlReader;
use zip::ZipArchive;

use crate::date::{DateTimeKind, builtin_date_format_kind, classify_format_code};
use crate::error::ExcelError;
use crate::row::CellValue;

/// Whether the sheet parser should keep reading rows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RowControl {
    Continue,
    Stop,
}

/// Streaming `.xlsx` reader.
///
/// The zip archive and every worksheet XML are streamed sequentially, so memory usage is roughly
/// `O(shared strings + one row)` instead of `O(whole sheet)`. For workbooks written in inline
/// string mode (for example by `rust_xlsxwriter`'s streaming mode) the shared string table is
/// empty and memory stays constant.
pub(crate) struct XlsxStreamReader<R: Read + Seek> {
    archive: ZipArchive<R>,
    sheets: Vec<(String, String)>,
    shared_strings: Vec<String>,
    /// For each `cellXfs` index, whether the style is a date / time / date-time format.
    style_date_kinds: Vec<Option<DateTimeKind>>,
}

impl<R: Read + Seek> XlsxStreamReader<R> {
    pub(crate) fn new(reader: R) -> Result<Self, ExcelError> {
        let mut archive = ZipArchive::new(reader)
            .map_err(|e| ExcelError::CommonError(format!("xlsx: cannot open zip archive: {e}")))?;

        let workbook_xml = read_entry_to_string(&mut archive, "xl/workbook.xml")?;
        let rels_xml = read_entry_to_string(&mut archive, "xl/_rels/workbook.xml.rels")?;

        let sheet_rids = parse_sheet_list(&workbook_xml)?;
        let relationships = parse_relationships(&rels_xml)?;

        let mut sheets = Vec::with_capacity(sheet_rids.len());
        for (name, rid) in sheet_rids {
            let target = relationships.get(&rid).ok_or_else(|| {
                ExcelError::CommonError(format!(
                    "xlsx: relationship '{rid}' for sheet '{name}' was not found"
                ))
            })?;
            sheets.push((name, normalize_target(target)));
        }

        let shared_strings = if archive.index_for_name("xl/sharedStrings.xml").is_some() {
            let file = archive
                .by_name("xl/sharedStrings.xml")
                .map_err(|e| zip_error("xl/sharedStrings.xml", e))?;
            read_shared_strings(file)?
        } else {
            Vec::new()
        };

        let style_date_kinds = if archive.index_for_name("xl/styles.xml").is_some() {
            let mut file = archive
                .by_name("xl/styles.xml")
                .map_err(|e| zip_error("xl/styles.xml", e))?;
            let mut xml = String::new();
            file.read_to_string(&mut xml)?;
            parse_style_date_kinds(&xml)
        } else {
            Vec::new()
        };

        Ok(Self {
            archive,
            sheets,
            shared_strings,
            style_date_kinds,
        })
    }

    pub(crate) fn sheet_names(&self) -> Vec<String> {
        self.sheets.iter().map(|(name, _)| name.clone()).collect()
    }

    pub(crate) fn sheet_path(&self, sheet_name: &str) -> Option<&str> {
        self.sheets
            .iter()
            .find(|(name, _)| name == sheet_name)
            .map(|(_, path)| path.as_str())
    }

    /// Stream the rows of one worksheet. The callback receives the reusable row cell buffer and
    /// must leave it in any state (the parser clears it afterwards).
    pub(crate) fn stream_sheet<F>(
        &mut self,
        sheet_path: &str,
        callback: &mut F,
    ) -> Result<(), ExcelError>
    where
        F: FnMut(u32, &mut Vec<(u32, CellValue)>) -> Result<RowControl, ExcelError>,
    {
        let file = self
            .archive
            .by_name(sheet_path)
            .map_err(|e| zip_error(sheet_path, e))?;
        stream_sheet_xml(file, &self.shared_strings, &self.style_date_kinds, callback)
    }
}

fn zip_error(name: &str, error: zip::result::ZipError) -> ExcelError {
    ExcelError::CommonError(format!("xlsx: failed to read `{name}`: {error}"))
}

fn xml_error(error: impl std::fmt::Display) -> ExcelError {
    ExcelError::CommonError(format!("xlsx: invalid xml: {error}"))
}

fn read_entry_to_string<R: Read + Seek>(
    archive: &mut ZipArchive<R>,
    name: &str,
) -> Result<String, ExcelError> {
    let mut file = archive.by_name(name).map_err(|e| zip_error(name, e))?;
    let mut content = String::new();
    file.read_to_string(&mut content)?;
    Ok(content)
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

fn local_name(name: &str) -> &str {
    match name.rfind(':') {
        Some(index) => &name[index + 1..],
        None => name,
    }
}

/// Turn an attribute into its value, borrowing from the event buffer when no unescaping or
/// whitespace normalization is needed.
fn attr_value<'a>(
    attr: quick_xml::events::attributes::Attribute<'a>,
) -> Option<Cow<'a, str>> {
    if let Cow::Borrowed(raw) = &attr.value {
        if !raw
            .bytes()
            .any(|byte| matches!(byte, b'&' | b'\t' | b'\n' | b'\r'))
        {
            return Some(Cow::Borrowed(*raw));
        }
    }
    attr.normalized_value(quick_xml::XmlVersion::Implicit1_0).ok()
}

/// Look up an attribute by local name.
///
/// The common case (a plain value without entities or whitespace to normalize) borrows the value
/// straight from the event buffer, so no allocation happens per lookup. Duplicate-attribute
/// checking is disabled: it allocates a `Vec` of seen names on every `attributes()` call, and
/// well-formed spreadsheet XML has no duplicate attributes on one tag.
fn find_attr<'e>(element: &'e BytesStart<'_>, name: &str) -> Option<Cow<'e, str>> {
    let mut attributes = element.attributes();
    attributes.with_checks(false);
    for attr in attributes {
        let attr = attr.ok()?;
        if local_name(attr.key.as_ref()) == name {
            return attr_value(attr);
        }
    }
    None
}

/// Single pass over a `<c>` tag's attributes returning `(r, t, s)`.
fn cell_attrs<'e>(
    element: &'e BytesStart<'_>,
) -> (Option<Cow<'e, str>>, Option<Cow<'e, str>>, Option<u32>) {
    let mut reference = None;
    let mut kind = None;
    let mut style = None;
    let mut attributes = element.attributes();
    attributes.with_checks(false);
    for attr in attributes {
        let Ok(attr) = attr else { break };
        match local_name(attr.key.as_ref()) {
            "r" => reference = attr_value(attr),
            "t" => kind = attr_value(attr),
            "s" => style = attr_value(attr).and_then(|value| value.parse::<u32>().ok()),
            _ => {}
        }
        if reference.is_some() && kind.is_some() && style.is_some() {
            break;
        }
    }
    (reference, kind, style)
}

fn parse_num_fmt(element: &BytesStart<'_>, custom: &mut HashMap<u32, DateTimeKind>) {
    let id = find_attr(element, "numFmtId").and_then(|value| value.parse::<u32>().ok());
    let code = find_attr(element, "formatCode");
    if let (Some(id), Some(code)) = (id, code) {
        if let Some(kind) = classify_format_code(code.as_ref()) {
            custom.insert(id, kind);
        }
    }
}

fn xf_date_kind(element: &BytesStart<'_>, custom: &HashMap<u32, DateTimeKind>) -> Option<DateTimeKind> {
    let id = find_attr(element, "numFmtId").and_then(|value| value.parse::<u32>().ok())?;
    if let Some(kind) = custom.get(&id) {
        Some(*kind)
    } else {
        builtin_date_format_kind(id)
    }
}

/// Parse `xl/styles.xml` into the date/time kind of each `cellXfs` entry.
fn parse_style_date_kinds(xml: &str) -> Vec<Option<DateTimeKind>> {
    let mut reader = XmlReader::from_str(xml);
    let mut custom_formats: HashMap<u32, DateTimeKind> = HashMap::new();
    let mut kinds: Vec<Option<DateTimeKind>> = Vec::new();
    let mut in_cell_xfs = false;

    loop {
        match reader.read_event() {
            Ok(Event::Start(element)) => match element.local_name().as_ref() {
                "numFmt" => parse_num_fmt(&element, &mut custom_formats),
                "cellXfs" => in_cell_xfs = true,
                "xf" if in_cell_xfs => {
                    kinds.push(xf_date_kind(&element, &custom_formats));
                }
                _ => {}
            },
            Ok(Event::Empty(element)) => match element.local_name().as_ref() {
                "numFmt" => parse_num_fmt(&element, &mut custom_formats),
                "xf" if in_cell_xfs => {
                    kinds.push(xf_date_kind(&element, &custom_formats));
                }
                _ => {}
            },
            Ok(Event::End(element)) => {
                if element.local_name().as_ref() == "cellXfs" {
                    in_cell_xfs = false;
                }
            }
            Ok(Event::Eof) => break,
            Err(_) => break,
            _ => {}
        }
    }
    kinds
}

fn parse_sheet_list(workbook_xml: &str) -> Result<Vec<(String, String)>, ExcelError> {
    let mut reader = XmlReader::from_str(workbook_xml);
    let mut sheets = Vec::new();
    loop {
        match reader.read_event().map_err(xml_error)? {
            Event::Start(element) | Event::Empty(element) => {
                if element.local_name().as_ref() == "sheet" {
                    let name = find_attr(&element, "name")
                        .unwrap_or(Cow::Borrowed(""))
                        .into_owned();
                    let rid = find_attr(&element, "id")
                        .unwrap_or(Cow::Borrowed(""))
                        .into_owned();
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
                if element.local_name().as_ref() == "Relationship" {
                    let id = find_attr(&element, "Id")
                        .unwrap_or(Cow::Borrowed(""))
                        .into_owned();
                    let target = find_attr(&element, "Target")
                        .unwrap_or(Cow::Borrowed(""))
                        .into_owned();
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

fn append_entity(out: &mut String, reference: &BytesRef<'_>) -> Result<(), ExcelError> {
    let name: &str = reference.as_ref();
    if let Some(resolved) = quick_xml::escape::resolve_xml_entity(name) {
        out.push_str(resolved);
        return Ok(());
    }
    if let Some(ch) = reference.resolve_char_ref().map_err(xml_error)? {
        out.push(ch);
        return Ok(());
    }
    // Unknown entity: keep the raw text instead of failing the whole read.
    out.push('&');
    out.push_str(name);
    out.push(';');
    Ok(())
}

fn read_shared_strings<R: Read>(file: R) -> Result<Vec<String>, ExcelError> {
    let mut reader = XmlReader::from_reader(BufReader::new(file));
    let mut buf = Vec::with_capacity(16 * 1024);
    let mut strings = Vec::new();
    let mut current = String::new();
    let mut in_si = false;
    let mut in_t = false;
    let mut skip_depth: u32 = 0;

    loop {
        match reader.read_event_into(&mut buf).map_err(xml_error)? {
            Event::Start(element) => match element.local_name().as_ref() {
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
                if element.local_name().as_ref() == "si" {
                    strings.push(String::new());
                }
            }
            Event::End(element) => match element.local_name().as_ref() {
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
                    append_entity(&mut current, &reference)?;
                }
            }
            Event::Eof => break,
            _ => {}
        }
        buf.clear();
    }

    Ok(strings)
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
    if any { Some(column - 1) } else { None }
}

#[derive(Clone, Copy)]
enum CellKind {
    Number,
    SharedString,
    InlineString,
    FormulaString,
    Boolean,
    Error,
    IsoDate,
}

impl CellKind {
    /// Kinds whose cell value is the cell text as an owned `String`. Their text is collected
    /// straight into the final `String` (one allocation, one copy) instead of going through the
    /// reused scratch buffer first.
    fn uses_owned_string(self) -> bool {
        matches!(
            self,
            CellKind::InlineString | CellKind::FormulaString | CellKind::Error | CellKind::IsoDate
        )
    }
}

#[derive(Clone, Copy)]
struct CellBuilder {
    column: u32,
    kind: CellKind,
    style: Option<u32>,
}

fn start_cell(
    element: &BytesStart<'_>,
    next_column: &mut u32,
    cell: &mut Option<CellBuilder>,
    cell_text: &mut String,
    cell_string: &mut Option<String>,
) {
    let (reference, kind_attr, style) = cell_attrs(element);
    let column = reference
        .as_deref()
        .and_then(cell_reference_column)
        .unwrap_or(*next_column);
    *next_column = column + 1;

    let kind = match kind_attr.as_deref() {
        Some("s") => CellKind::SharedString,
        Some("inlineStr") => CellKind::InlineString,
        Some("str") => CellKind::FormulaString,
        Some("b") => CellKind::Boolean,
        Some("e") => CellKind::Error,
        Some("d") => CellKind::IsoDate,
        _ => CellKind::Number,
    };

    cell_text.clear();
    *cell_string = None;
    *cell = Some(CellBuilder {
        column,
        kind,
        style,
    });
}

/// Append a text chunk to the current cell's buffer (scratch buffer for numeric/shared cells,
/// final owned string for inline strings).
fn append_cell_text(
    kind: CellKind,
    content: Cow<'_, str>,
    cell_text: &mut String,
    cell_string: &mut Option<String>,
) {
    if kind.uses_owned_string() {
        match cell_string {
            // `into_owned` moves an already owned buffer; only borrowed content copies once.
            None => *cell_string = Some(content.into_owned()),
            Some(buffer) => buffer.push_str(&content),
        }
    } else {
        cell_text.push_str(&content);
    }
}

fn finish_cell(
    state: CellBuilder,
    text: &str,
    owned_text: Option<String>,
    shared_strings: &[String],
    style_date_kinds: &[Option<DateTimeKind>],
    formula_text: &str,
) -> Result<Option<CellValue>, ExcelError> {
    let cached = match state.kind {
        CellKind::Number => {
            let trimmed = text.trim();
            if trimmed.is_empty() {
                None
            } else {
                match trimmed.parse::<f64>() {
                    Ok(number) => {
                        if let Some(kind) = state
                            .style
                            .and_then(|index| style_date_kinds.get(index as usize))
                            .copied()
                            .flatten()
                        {
                            Some(CellValue::DateTime {
                                serial: number,
                                kind,
                            })
                        } else {
                            Some(CellValue::Number(number))
                        }
                    }
                    Err(_) => Some(CellValue::String(trimmed.to_owned())),
                }
            }
        }
        CellKind::SharedString => {
            let trimmed = text.trim();
            if trimmed.is_empty() {
                None
            } else {
                let index: usize = trimmed.parse().map_err(|_| {
                    ExcelError::CommonError(format!(
                        "xlsx: invalid shared string index `{trimmed}`"
                    ))
                })?;
                let value = shared_strings.get(index).cloned().ok_or_else(|| {
                    ExcelError::CommonError(format!(
                        "xlsx: shared string index {index} out of range (table has {} entries)",
                        shared_strings.len()
                    ))
                })?;
                Some(CellValue::String(value))
            }
        }
        CellKind::InlineString
        | CellKind::FormulaString
        | CellKind::Error
        | CellKind::IsoDate => Some(CellValue::String(owned_text.unwrap_or_default())),
        CellKind::Boolean => {
            let value = matches!(text.trim(), "1" | "true" | "TRUE" | "True");
            Some(CellValue::Bool(value))
        }
    };

    let formula_text = formula_text.trim();
    if formula_text.is_empty() {
        return Ok(cached);
    }
    let formula = if formula_text.starts_with('=') {
        formula_text.to_owned()
    } else {
        format!("={formula_text}")
    };
    Ok(Some(CellValue::Formula {
        formula,
        value: Box::new(cached.unwrap_or(CellValue::Empty)),
    }))
}

fn stream_sheet_xml<R: Read, F>(
    file: R,
    shared_strings: &[String],
    style_date_kinds: &[Option<DateTimeKind>],
    callback: &mut F,
) -> Result<(), ExcelError>
where
    F: FnMut(u32, &mut Vec<(u32, CellValue)>) -> Result<RowControl, ExcelError>,
{
    let mut reader = XmlReader::from_reader(BufReader::new(file));
    let mut buf = Vec::with_capacity(16 * 1024);

    let mut next_row_index: u32 = 0;
    let mut current_row: Option<u32> = None;
    // Reused across rows: keeps its allocation instead of allocating per row.
    let mut cells: Vec<(u32, CellValue)> = Vec::with_capacity(64);
    let mut next_column: u32 = 0;
    let mut cell: Option<CellBuilder> = None;
    // Reused text buffer for `<v>` / `<t>` content: numeric cells don't allocate at all.
    let mut cell_text = String::with_capacity(32);
    // Owned text of the current string cell, built in place (one allocation per string cell).
    let mut cell_string: Option<String> = None;
    // Text inside `<f>` (formula) and `<rPh>` (phonetic hints) must not leak into the cell value.
    let mut skip_text_depth: u32 = 0;
    // Formula text of the current cell when it has a `<f>` child.
    let mut formula_text = String::with_capacity(32);
    let mut in_formula = false;
    // Track whether cells arrived out of column order so we only sort when necessary.
    let mut last_column: Option<u32> = None;
    let mut needs_sort = false;

    loop {
        match reader.read_event_into(&mut buf).map_err(xml_error)? {
            Event::Start(element) => match element.local_name().as_ref() {
                "row" => {
                    let row_index = find_attr(&element, "r")
                        .and_then(|value| value.parse::<u32>().ok())
                        .map(|one_based| one_based.saturating_sub(1))
                        .unwrap_or(next_row_index);
                    next_row_index = row_index + 1;
                    current_row = Some(row_index);
                    cells.clear();
                    next_column = 0;
                    cell = None;
                    cell_string = None;
                    last_column = None;
                    needs_sort = false;
                    skip_text_depth = 0;
                    formula_text.clear();
                    in_formula = false;
                }
                "c" => {
                    start_cell(
                        &element,
                        &mut next_column,
                        &mut cell,
                        &mut cell_text,
                        &mut cell_string,
                    );
                    formula_text.clear();
                    in_formula = false;
                }
                "f" => {
                    if cell.is_some() {
                        in_formula = true;
                    }
                    skip_text_depth += 1;
                }
                "rPh" => skip_text_depth += 1,
                _ => {}
            },
            Event::Empty(element) => match element.local_name().as_ref() {
                "row" => {
                    if let Some(one_based) = find_attr(&element, "r")
                        .and_then(|value| value.parse::<u32>().ok())
                    {
                        next_row_index = one_based;
                    }
                    current_row = None;
                }
                "c" => {
                    if let Some(column) = find_attr(&element, "r")
                        .as_deref()
                        .and_then(cell_reference_column)
                    {
                        next_column = column + 1;
                    } else {
                        next_column += 1;
                    }
                }
                _ => {}
            },
            Event::End(element) => match element.local_name().as_ref() {
                "c" => {
                    if let Some(state) = cell.take() {
                        if let Some(value) = finish_cell(
                            state,
                            &cell_text,
                            cell_string.take(),
                            shared_strings,
                            style_date_kinds,
                            &formula_text,
                        )? {
                            if !value.is_empty() {
                                if let Some(previous) = last_column {
                                    if state.column < previous {
                                        needs_sort = true;
                                    }
                                }
                                last_column = Some(state.column);
                                cells.push((state.column, value));
                            }
                        }
                    }
                }
                "row" => {
                    if let Some(row_index) = current_row.take() {
                        if !cells.is_empty() {
                            if needs_sort {
                                cells.sort_by_key(|(column, _)| *column);
                            }
                            let control = callback(row_index, &mut cells)?;
                            cells.clear();
                            if control == RowControl::Stop {
                                return Ok(());
                            }
                        }
                    }
                }
                "f" => {
                    in_formula = false;
                    skip_text_depth = skip_text_depth.saturating_sub(1);
                }
                "rPh" => skip_text_depth = skip_text_depth.saturating_sub(1),
                _ => {}
            },
            Event::Text(text) => {
                if in_formula {
                    formula_text.push_str(&text.xml10_content());
                } else if skip_text_depth == 0 {
                    if let Some(state) = cell {
                        append_cell_text(
                            state.kind,
                            text.xml10_content(),
                            &mut cell_text,
                            &mut cell_string,
                        );
                    }
                }
            }
            Event::CData(text) => {
                if in_formula {
                    formula_text.push_str(&text.xml10_content());
                } else if skip_text_depth == 0 {
                    if let Some(state) = cell {
                        append_cell_text(
                            state.kind,
                            text.xml10_content(),
                            &mut cell_text,
                            &mut cell_string,
                        );
                    }
                }
            }
            Event::GeneralRef(reference) => {
                if in_formula {
                    append_entity(&mut formula_text, &reference)?;
                } else if skip_text_depth == 0 {
                    if let Some(state) = cell {
                        if state.kind.uses_owned_string() {
                            let buffer = cell_string.get_or_insert_with(String::new);
                            append_entity(buffer, &reference)?;
                        } else {
                            append_entity(&mut cell_text, &reference)?;
                        }
                    }
                }
            }
            Event::Eof => break,
            _ => {}
        }
        buf.clear();
    }

    Ok(())
}
