//! Layout-aware text extraction.
//!
//! A lightweight content-stream interpreter tracks the graphics state / text matrices
//! and emits text spans with coordinates, font size, font name and fill color.
//! Coordinates use PDF user space (points, origin bottom-left of the page).

use std::collections::HashMap;

use lopdf::content::{Content, Operation};
use lopdf::{Dictionary, Document, Object};

use crate::{
    PdfResult,
    core::page::{page_content_bytes, page_media_box, page_resources},
    error::pdf_error::PdfError,
    operation::PdfQuery,
};

#[derive(Debug, Clone, Default)]
pub struct TextLayoutOptions {
    /// 1-based page numbers to extract. `None` extracts all pages.
    pub pages: Option<Vec<u32>>,
}

/// A run of text emitted by one text-showing operation.
#[derive(Debug, Clone)]
pub struct ExtractedTextSpan {
    pub text: String,
    /// Start position in PDF user space (anchor/baseline origin), in points.
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    pub font_size: f32,
    pub font_name: String,
    /// Fill color in 0..=1 RGB.
    pub color: (f32, f32, f32),
}

#[derive(Debug, Clone)]
pub struct ExtractedPageText {
    pub page_number: u32,
    pub width: f32,
    pub height: f32,
    pub spans: Vec<ExtractedTextSpan>,
}

impl ExtractedPageText {
    pub fn full_text(&self) -> String {
        self.spans
            .iter()
            .map(|span| span.text.as_str())
            .collect::<Vec<_>>()
            .join(" ")
    }
}

#[derive(Debug, Clone, Default)]
pub struct ExtractedText {
    pub pages: Vec<ExtractedPageText>,
}

impl ExtractedText {
    pub fn full_text(&self) -> String {
        self.pages
            .iter()
            .map(ExtractedPageText::full_text)
            .collect::<Vec<_>>()
            .join("\n")
    }

    pub fn spans(&self) -> impl Iterator<Item = &ExtractedTextSpan> {
        self.pages.iter().flat_map(|page| page.spans.iter())
    }
}

pub struct ExtractTextLayoutOperation {
    pub options: TextLayoutOptions,
}

impl ExtractTextLayoutOperation {
    pub fn new(options: TextLayoutOptions) -> Self {
        Self { options }
    }

    pub fn all() -> Self {
        Self::new(TextLayoutOptions::default())
    }
}

impl PdfQuery<ExtractedText> for ExtractTextLayoutOperation {
    fn query(&self, doc: &Document) -> PdfResult<ExtractedText> {
        extract_text_layout(doc, &self.options)
    }
}

pub fn extract_text_layout(
    doc: &Document,
    options: &TextLayoutOptions,
) -> PdfResult<ExtractedText> {
    let pages = doc.get_pages();
    let selected: Vec<u32> = match &options.pages {
        Some(list) if !list.is_empty() => list.clone(),
        _ => pages.keys().copied().collect(),
    };
    let mut result = ExtractedText::default();
    for page_number in selected {
        let Some(&page_id) = pages.get(&page_number) else {
            return Err(PdfError::InvalidPageNumber(page_number));
        };
        let media = page_media_box(doc, page_id)?;
        let resources = page_resources(doc, page_id)?;
        let content = page_content_bytes(doc, page_id)?;
        let fonts = load_fonts(doc, &resources);
        let mut spans = Vec::new();
        if !content.is_empty() {
            let mut interpreter = Interpreter {
                doc,
                spans: &mut spans,
            };
            let initial = TextState::default();
            interpreter.interpret(&content, &resources, &fonts, initial, 0);
        }
        result.pages.push(ExtractedPageText {
            page_number,
            width: media.width as f32,
            height: media.height as f32,
            spans,
        });
    }
    Ok(result)
}

#[derive(Clone)]
struct TextState {
    ctm: [f32; 6],
    font: Option<String>,
    font_size: f32,
    char_spacing: f32,
    word_spacing: f32,
    horizontal_scale: f32,
    leading: f32,
    color: (f32, f32, f32),
}

impl Default for TextState {
    fn default() -> Self {
        Self {
            ctm: [1.0, 0.0, 0.0, 1.0, 0.0, 0.0],
            font: None,
            font_size: 12.0,
            char_spacing: 0.0,
            word_spacing: 0.0,
            horizontal_scale: 1.0,
            leading: 0.0,
            color: (0.0, 0.0, 0.0),
        }
    }
}

fn num(object: &Object) -> f32 {
    match object {
        Object::Integer(value) => *value as f32,
        Object::Real(value) => *value,
        _ => 0.0,
    }
}

fn name_string(object: &Object) -> Option<String> {
    match object {
        Object::Name(bytes) => Some(String::from_utf8_lossy(bytes).into_owned()),
        _ => None,
    }
}

fn mat_mul(m1: [f32; 6], m2: [f32; 6]) -> [f32; 6] {
    [
        m1[0] * m2[0] + m1[1] * m2[2],
        m1[0] * m2[1] + m1[1] * m2[3],
        m1[2] * m2[0] + m1[3] * m2[2],
        m1[2] * m2[1] + m1[3] * m2[3],
        m1[4] * m2[0] + m1[5] * m2[2] + m2[4],
        m1[4] * m2[1] + m1[5] * m2[3] + m2[5],
    ]
}

fn transform(m: [f32; 6], x: f32, y: f32) -> (f32, f32) {
    (
        m[0] * x + m[2] * y + m[4],
        m[1] * x + m[3] * y + m[5],
    )
}

fn read_matrix(operands: &[Object]) -> Option<[f32; 6]> {
    if operands.len() < 6 {
        return None;
    }
    Some([
        num(&operands[0]),
        num(&operands[1]),
        num(&operands[2]),
        num(&operands[3]),
        num(&operands[4]),
        num(&operands[5]),
    ])
}

fn resolve<'a>(doc: &'a Document, object: &'a Object) -> Option<&'a Object> {
    match object {
        Object::Reference(id) => doc.get_object(*id).ok(),
        other => Some(other),
    }
}

struct Interpreter<'a> {
    doc: &'a Document,
    spans: &'a mut Vec<ExtractedTextSpan>,
}

impl<'a> Interpreter<'a> {
    fn interpret(
        &mut self,
        content: &[u8],
        resources: &Dictionary,
        fonts: &HashMap<String, FontInfo>,
        initial: TextState,
        depth: usize,
    ) {
        if depth > 8 {
            return;
        }
        let Ok(parsed) = Content::decode(content) else {
            return;
        };
        let mut state = initial;
        let mut stack: Vec<TextState> = Vec::new();
        let mut tm = [1.0f32, 0.0, 0.0, 1.0, 0.0, 0.0];
        let mut tlm = tm;

        for operation in parsed.operations {
            self.execute(
                operation,
                resources,
                fonts,
                &mut state,
                &mut stack,
                &mut tm,
                &mut tlm,
                depth,
            );
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn execute(
        &mut self,
        operation: Operation,
        resources: &Dictionary,
        fonts: &HashMap<String, FontInfo>,
        state: &mut TextState,
        stack: &mut Vec<TextState>,
        tm: &mut [f32; 6],
        tlm: &mut [f32; 6],
        depth: usize,
    ) {
        let operator = operation.operator.as_str();
        let operands = &operation.operands;
        match operator {
            "q" => stack.push(state.clone()),
            "Q" => {
                if let Some(previous) = stack.pop() {
                    *state = previous;
                }
            }
            "cm" => {
                if let Some(matrix) = read_matrix(operands) {
                    state.ctm = mat_mul(matrix, state.ctm);
                }
            }
            "rg" => {
                if operands.len() >= 3 {
                    state.color = (num(&operands[0]), num(&operands[1]), num(&operands[2]));
                }
            }
            "g" => {
                if let Some(value) = operands.first() {
                    let gray = num(value);
                    state.color = (gray, gray, gray);
                }
            }
            "k" => {
                if operands.len() >= 4 {
                    let c = num(&operands[0]);
                    let m = num(&operands[1]);
                    let y = num(&operands[2]);
                    let k = num(&operands[3]);
                    state.color = ((1.0 - c) * (1.0 - k), (1.0 - m) * (1.0 - k), (1.0 - y) * (1.0 - k));
                }
            }
            "Tf" => {
                if let Some(name) = operands.first().and_then(name_string) {
                    state.font = Some(name);
                }
                if let Some(size) = operands.get(1) {
                    state.font_size = num(size).max(0.01);
                }
            }
            "Tc" => {
                if let Some(value) = operands.first() {
                    state.char_spacing = num(value);
                }
            }
            "Tw" => {
                if let Some(value) = operands.first() {
                    state.word_spacing = num(value);
                }
            }
            "Tz" => {
                if let Some(value) = operands.first() {
                    state.horizontal_scale = num(value) / 100.0;
                }
            }
            "TL" => {
                if let Some(value) = operands.first() {
                    state.leading = num(value);
                }
            }
            "BT" => {
                *tm = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];
                *tlm = *tm;
            }
            "ET" => {}
            "Tm" => {
                if let Some(matrix) = read_matrix(operands) {
                    *tm = matrix;
                    *tlm = matrix;
                }
            }
            "Td" | "TD" => {
                let tx = operands.first().map(num).unwrap_or(0.0);
                let ty = operands.get(1).map(num).unwrap_or(0.0);
                if operator == "TD" {
                    state.leading = -ty;
                }
                let moved = mat_mul([1.0, 0.0, 0.0, 1.0, tx, ty], *tlm);
                *tlm = moved;
                *tm = moved;
            }
            "T*" => {
                let moved = mat_mul([1.0, 0.0, 0.0, 1.0, 0.0, -state.leading], *tlm);
                *tlm = moved;
                *tm = moved;
            }
            "Tj" | "'" | "\"" | "TJ" => {
                if operator == "'" || operator == "\"" {
                    let moved = mat_mul([1.0, 0.0, 0.0, 1.0, 0.0, -state.leading], *tlm);
                    *tlm = moved;
                    *tm = moved;
                }
                self.show_text(operator, operands, state, fonts, tm);
            }
            "Do" => {
                let Some(name) = operands.first().and_then(name_string) else {
                    return;
                };
                let xobject = resources
                    .get(b"XObject")
                    .ok()
                    .and_then(|object| resolve(self.doc, object))
                    .and_then(|object| object.as_dict().ok())
                    .and_then(|xobjects| xobjects.get(name.as_bytes()).ok())
                    .and_then(|object| resolve(self.doc, object))
                    .and_then(|object| object.as_stream().ok());
                let Some(stream) = xobject else {
                    return;
                };
                let subtype = stream
                    .dict
                    .get(b"Subtype")
                    .ok()
                    .and_then(name_string)
                    .unwrap_or_default();
                if subtype != "Form" {
                    return;
                }
                let matrix = stream
                    .dict
                    .get(b"Matrix")
                    .ok()
                    .and_then(|object| resolve(self.doc, object))
                    .and_then(|object| object.as_array().ok())
                    .and_then(|array| read_matrix(array))
                    .unwrap_or([1.0, 0.0, 0.0, 1.0, 0.0, 0.0]);
                let form_resources: Dictionary = stream
                    .dict
                    .get(b"Resources")
                    .ok()
                    .and_then(|object| resolve(self.doc, object))
                    .and_then(|object| object.as_dict().ok())
                    .cloned()
                    .unwrap_or_else(|| resources.clone());
                let Some(content) = decode_stream(stream) else {
                    return;
                };
                let form_fonts = load_fonts(self.doc, &form_resources);
                let mut child_state = state.clone();
                child_state.ctm = mat_mul(matrix, state.ctm);
                self.interpret(&content, &form_resources, &form_fonts, child_state, depth + 1);
            }
            _ => {}
        }
    }

    fn show_text(
        &mut self,
        operator: &str,
        operands: &[Object],
        state: &TextState,
        fonts: &HashMap<String, FontInfo>,
        tm: &mut [f32; 6],
    ) {
        let font_name = state.font.clone().unwrap_or_default();
        let font = fonts.get(&font_name);
        let default_font = FontInfo::fallback(true);
        let font = font.unwrap_or(&default_font);

        let mut text = String::new();
        let mut advance = 0.0f32;

        let consume_string = |bytes: &[u8], text: &mut String, advance: &mut f32| {
            for code in font.decode_codes(bytes) {
                let mapped = font.to_unicode.get(&code);
                let is_space = match mapped {
                    Some(value) => value == " ",
                    None => code == 32,
                };
                if let Some(value) = mapped {
                    text.push_str(value);
                } else if let Some(ch) = char::from_u32(code) {
                    if code >= 32 {
                        text.push(ch);
                    }
                }
                let width_units = font
                    .widths
                    .get(&code)
                    .copied()
                    .unwrap_or(font.default_width);
                let mut displacement = width_units / 1000.0 * state.font_size;
                displacement += state.char_spacing;
                if is_space {
                    displacement += state.word_spacing;
                }
                *advance += displacement * state.horizontal_scale;
            }
        };

        match operator {
            "TJ" => {
                if let Some(Object::Array(items)) = operands.first() {
                    for item in items {
                        match item {
                            Object::String(bytes, _) => {
                                consume_string(bytes, &mut text, &mut advance)
                            }
                            Object::Integer(_) | Object::Real(_) => {
                                advance -= num(item) / 1000.0 * state.font_size * state.horizontal_scale;
                            }
                            _ => {}
                        }
                    }
                }
            }
            "'" | "\"" => {
                if let Some(last) = operands.last() {
                    if let Object::String(bytes, _) = last {
                        consume_string(bytes, &mut text, &mut advance);
                    }
                }
            }
            _ => {
                if let Some(Object::String(bytes, _)) = operands.first() {
                    consume_string(bytes, &mut text, &mut advance);
                }
            }
        }

        if !text.is_empty() {
            let combined = mat_mul(*tm, state.ctm);
            let start = transform(combined, 0.0, 0.0);
            let end = transform(combined, advance, 0.0);
            let scale_y = (combined[2] * combined[2] + combined[3] * combined[3]).sqrt().max(0.01);
            let width = ((end.0 - start.0).powi(2) + (end.1 - start.1).powi(2)).sqrt();
            self.spans.push(ExtractedTextSpan {
                text,
                x: start.0,
                y: start.1,
                width,
                height: state.font_size * scale_y * 1.2,
                font_size: state.font_size * scale_y,
                font_name,
                color: state.color,
            });
        }

        // Advance the text matrix by the total displacement.
        let advanced = mat_mul([1.0, 0.0, 0.0, 1.0, advance, 0.0], *tm);
        *tm = advanced;
    }
}

fn decode_stream(stream: &lopdf::Stream) -> Option<Vec<u8>> {
    stream
        .decompressed_content()
        .ok()
        .or_else(|| Some(stream.content.clone()))
}

// ---------------------------------------------------------------------------
// Font metadata parsing
// ---------------------------------------------------------------------------

struct FontInfo {
    two_byte: bool,
    to_unicode: HashMap<u32, String>,
    widths: HashMap<u32, f32>,
    default_width: f32,
}

impl FontInfo {
    fn fallback(two_byte: bool) -> Self {
        Self {
            two_byte,
            to_unicode: HashMap::new(),
            widths: HashMap::new(),
            default_width: if two_byte { 1000.0 } else { 500.0 },
        }
    }

    fn decode_codes(&self, bytes: &[u8]) -> Vec<u32> {
        if self.two_byte {
            bytes
                .chunks(2)
                .filter(|chunk| chunk.len() == 2)
                .map(|chunk| u32::from(u16::from_be_bytes([chunk[0], chunk[1]])))
                .collect()
        } else {
            bytes.iter().map(|byte| u32::from(*byte)).collect()
        }
    }
}

fn load_fonts(doc: &Document, resources: &Dictionary) -> HashMap<String, FontInfo> {
    let mut result = HashMap::new();
    let Some(font_dict) = resources
        .get(b"Font")
        .ok()
        .and_then(|object| resolve(doc, object))
        .and_then(|object| object.as_dict().ok())
    else {
        return result;
    };
    for (name, object) in font_dict.iter() {
        let Some(font_obj) = resolve(doc, object) else {
            continue;
        };
        let Ok(dict) = font_obj.as_dict() else {
            continue;
        };
        let key = String::from_utf8_lossy(name).into_owned();
        result.insert(key, parse_font(doc, dict));
    }
    result
}

fn parse_font(doc: &Document, dict: &Dictionary) -> FontInfo {
    let subtype = dict
        .get(b"Subtype")
        .ok()
        .and_then(name_string)
        .unwrap_or_default();
    let two_byte = subtype == "Type0";
    let mut info = FontInfo::fallback(two_byte);

    if two_byte {
        if let Some(descendant) = dict
            .get(b"DescendantFonts")
            .ok()
            .and_then(|object| resolve(doc, object))
            .and_then(|object| object.as_array().ok())
            .and_then(|array| array.first())
            .and_then(|object| resolve(doc, object))
            .and_then(|object| object.as_dict().ok())
        {
            if let Some(dw) = descendant.get(b"DW").ok() {
                info.default_width = num(dw);
            }
            if let Some(w_array) = descendant
                .get(b"W")
                .ok()
                .and_then(|object| resolve(doc, object))
                .and_then(|object| object.as_array().ok())
            {
                parse_w_array(doc, w_array, &mut info.widths);
            }
        }
    } else if let Some(widths_obj) = dict
        .get(b"Widths")
        .ok()
        .and_then(|object| resolve(doc, object))
    {
        if let Ok(widths) = widths_obj.as_array() {
            let first = dict
                .get(b"FirstChar")
                .ok()
                .map(|object| num(object) as u32)
                .unwrap_or(0);
            for (index, width) in widths.iter().enumerate() {
                info.widths.insert(first + index as u32, num(width));
            }
        }
    }

    if let Some(to_unicode) = dict
        .get(b"ToUnicode")
        .ok()
        .and_then(|object| resolve(doc, object))
        .and_then(|object| object.as_stream().ok())
    {
        if let Some(bytes) = decode_stream(to_unicode) {
            info.to_unicode = parse_to_unicode(&bytes);
        }
    }

    // Basic encoding fallback for simple fonts without ToUnicode.
    if !two_byte && info.to_unicode.is_empty() {
        for code in 32u32..=126 {
            if let Some(ch) = char::from_u32(code) {
                info.to_unicode.insert(code, ch.to_string());
            }
        }
        for code in 160u32..=255 {
            if let Some(ch) = char::from_u32(code) {
                info.to_unicode.insert(code, ch.to_string());
            }
        }
    }
    info
}

fn parse_w_array(doc: &Document, array: &[Object], widths: &mut HashMap<u32, f32>) {
    let mut index = 0usize;
    while index < array.len() {
        let first = num(&array[index]) as u32;
        let Some(next) = array.get(index + 1) else {
            break;
        };
        let resolved = resolve(doc, next).unwrap_or(next);
        if let Ok(list) = resolved.as_array() {
            for (offset, width) in list.iter().enumerate() {
                widths.insert(first + offset as u32, num(width));
            }
            index += 2;
        } else {
            let Some(width_obj) = array.get(index + 2) else {
                break;
            };
            let last = num(next) as u32;
            let width = num(width_obj);
            if last >= first && last - first < 65_536 {
                for code in first..=last {
                    widths.insert(code, width);
                }
            }
            index += 3;
        }
    }
}

fn extract_hex_tokens(line: &str) -> Vec<Vec<u8>> {
    let bytes = line.as_bytes();
    let mut tokens = Vec::new();
    let mut index = 0usize;
    while index < bytes.len() {
        if bytes[index] == b'<' && bytes.get(index + 1) != Some(&b'<') {
            let start = index + 1;
            let mut end = start;
            while end < bytes.len() && bytes[end] != b'>' {
                end += 1;
            }
            if end < bytes.len() {
                let hex: String = line[start..end]
                    .chars()
                    .filter(|ch| ch.is_ascii_hexdigit())
                    .collect();
                if hex.len() >= 2 {
                    let mut decoded = Vec::with_capacity(hex.len() / 2);
                    let hex_bytes = hex.as_bytes();
                    let mut k = 0;
                    while k + 1 < hex_bytes.len() {
                        if let Ok(value) = u8::from_str_radix(&hex[k..k + 2], 16) {
                            decoded.push(value);
                        }
                        k += 2;
                    }
                    tokens.push(decoded);
                }
            }
            index = end + 1;
        } else {
            index += 1;
        }
    }
    tokens
}

fn bytes_to_u32(bytes: &[u8]) -> u32 {
    bytes.iter().fold(0u32, |acc, byte| (acc << 8) | u32::from(*byte))
}

fn utf16be_to_string(bytes: &[u8]) -> String {
    if bytes.len() >= 2 && bytes.len() % 2 == 0 {
        let units: Vec<u16> = bytes
            .chunks_exact(2)
            .map(|chunk| u16::from_be_bytes([chunk[0], chunk[1]]))
            .collect();
        String::from_utf16_lossy(&units)
    } else {
        String::from_utf8_lossy(bytes).into_owned()
    }
}

fn parse_to_unicode(data: &[u8]) -> HashMap<u32, String> {
    let text = String::from_utf8_lossy(data);
    let mut map = HashMap::new();
    let mut mode = 0u8;
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.contains("beginbfchar") {
            mode = 1;
            continue;
        }
        if trimmed.contains("beginbfrange") {
            mode = 2;
            continue;
        }
        if trimmed.contains("endbfchar") || trimmed.contains("endbfrange") {
            mode = 0;
            continue;
        }
        if mode == 1 {
            let tokens = extract_hex_tokens(trimmed);
            if tokens.len() >= 2 {
                map.insert(bytes_to_u32(&tokens[0]), utf16be_to_string(&tokens[1]));
            }
        } else if mode == 2 {
            let tokens = extract_hex_tokens(trimmed);
            if tokens.len() >= 3 {
                let start = bytes_to_u32(&tokens[0]);
                let end = bytes_to_u32(&tokens[1]);
                let destination = bytes_to_u32(&tokens[2]);
                if end >= start && end - start < 65_536 {
                    for offset in 0..=(end - start) {
                        if let Some(ch) = char::from_u32(destination + offset) {
                            map.insert(start + offset, ch.to_string());
                        }
                    }
                }
            } else if trimmed.starts_with('[') {
                let tokens = extract_hex_tokens(trimmed);
                // Array form handled per range below only when first two tokens exist.
                if tokens.len() >= 2 {
                    let start = bytes_to_u32(&tokens[0]);
                    for (offset, token) in tokens[1..].iter().enumerate() {
                        map.insert(start + offset as u32, utf16be_to_string(token));
                    }
                }
            }
        }
    }
    map
}
