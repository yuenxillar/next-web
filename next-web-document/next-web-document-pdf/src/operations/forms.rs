//! AcroForm field inspection, filling, flattening and FDF/XFDF interchange.

use std::collections::HashMap;

use lopdf::content::{Content, Operation};
use lopdf::{Dictionary, Document, Object, ObjectId, Stream, dictionary};

use crate::{
    PdfResult,
    core::{
        content::{append_operations, register_resource, unique_resource_name},
        page::{page_ids, page_resources, set_page_resources},
    },
    error::pdf_error::PdfError,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FormFieldType {
    Text,
    Checkbox,
    Radio,
    Choice,
    ListBox,
    Signature,
    Unknown,
}

/// Value to assign to a form field.
#[derive(Debug, Clone, PartialEq)]
pub enum FieldValue {
    Text(String),
    Checked(bool),
    /// Selected export value (radio/dropdown/single list box).
    Selected(String),
    /// Multiple selected values (multi-select list box).
    SelectedList(Vec<String>),
}

impl From<&str> for FieldValue {
    fn from(value: &str) -> Self {
        Self::Text(value.to_string())
    }
}

impl From<String> for FieldValue {
    fn from(value: String) -> Self {
        Self::Text(value)
    }
}

impl From<bool> for FieldValue {
    fn from(value: bool) -> Self {
        Self::Checked(value)
    }
}

/// A form field discovered in the document.
#[derive(Debug, Clone)]
pub struct FormField {
    /// Fully qualified field name (parent.child).
    pub name: String,
    pub field_type: FormFieldType,
    pub value: Option<FieldValue>,
    /// Export/display options for choice and radio fields.
    pub options: Vec<String>,
    pub read_only: bool,
}

struct FieldRef {
    id: ObjectId,
    name: String,
    ft: Option<String>,
    widget_ids: Vec<ObjectId>,
}

fn resolve<'a>(doc: &'a Document, object: &'a Object) -> Option<&'a Object> {
    match object {
        Object::Reference(id) => doc.get_object(*id).ok(),
        other => Some(other),
    }
}

fn name_of(object: &Object) -> Option<String> {
    match object {
        Object::Name(bytes) => Some(String::from_utf8_lossy(bytes).into_owned()),
        _ => None,
    }
}

fn object_to_i64(object: &Object) -> i64 {
    match object {
        Object::Integer(value) => *value,
        Object::Real(value) => *value as i64,
        _ => 0,
    }
}

fn object_to_f32(object: &Object) -> f32 {
    match object {
        Object::Integer(value) => *value as f32,
        Object::Real(value) => *value,
        _ => 0.0,
    }
}

fn decode_pdf_string(object: &Object) -> Option<String> {
    match object {
        Object::String(bytes, _) => {
            if bytes.len() >= 2 && bytes.len() % 2 == 0 && bytes[0] == 0xFE && bytes[1] == 0xFF {
                let units: Vec<u16> = bytes[2..]
                    .chunks_exact(2)
                    .map(|chunk| u16::from_be_bytes([chunk[0], chunk[1]]))
                    .collect();
                Some(String::from_utf16_lossy(&units))
            } else {
                Some(String::from_utf8_lossy(bytes).into_owned())
            }
        }
        Object::Name(bytes) => Some(String::from_utf8_lossy(bytes).into_owned()),
        _ => None,
    }
}

fn encode_pdf_text(value: &str) -> Object {
    if value.is_ascii() {
        Object::string_literal(value.to_string())
    } else {
        let mut bytes = vec![0xFEu8, 0xFFu8];
        for unit in value.encode_utf16() {
            bytes.extend_from_slice(&unit.to_be_bytes());
        }
        Object::String(bytes, lopdf::StringFormat::Hexadecimal)
    }
}

fn acroform_id(doc: &Document) -> Option<ObjectId> {
    let catalog = doc.catalog().ok()?;
    catalog
        .get(b"AcroForm")
        .ok()
        .and_then(|object| object.as_reference().ok())
}

fn collect_field_refs(
    doc: &Document,
    fields: &[Object],
    prefix: &str,
    inherited_ft: Option<String>,
    out: &mut Vec<FieldRef>,
) {
    for item in fields {
        let Ok(id) = item.as_reference() else {
            continue;
        };
        let Some(dict) = doc.get_object(id).ok().and_then(|o| o.as_dict().ok()) else {
            continue;
        };
        let part = dict
            .get(b"T")
            .ok()
            .and_then(decode_pdf_string)
            .unwrap_or_default();
        let name = if prefix.is_empty() {
            part
        } else if part.is_empty() {
            prefix.to_string()
        } else {
            format!("{prefix}.{part}")
        };
        let ft = dict
            .get(b"FT")
            .ok()
            .and_then(name_of)
            .or_else(|| inherited_ft.clone());

        let mut widget_ids = Vec::new();
        let mut child_refs: Vec<Object> = Vec::new();
        if let Some(kids) = dict
            .get(b"Kids")
            .ok()
            .and_then(|object| resolve(doc, object))
            .and_then(|object| object.as_array().ok())
        {
            for kid in kids {
                let Some(kid_obj) = resolve(doc, kid) else {
                    continue;
                };
                let Ok(kid_dict) = kid_obj.as_dict() else {
                    continue;
                };
                let is_widget = kid_dict
                    .get(b"Subtype")
                    .ok()
                    .and_then(name_of)
                    .as_deref()
                    == Some("Widget");
                let has_name = kid_dict.get(b"T").is_ok();
                if let Ok(kid_id) = kid.as_reference() {
                    if is_widget && !has_name {
                        widget_ids.push(kid_id);
                    } else {
                        child_refs.push(kid.clone());
                    }
                }
            }
        }

        if !child_refs.is_empty() {
            collect_field_refs(doc, &child_refs, &name, ft, out);
        } else {
            let is_widget_self = dict
                .get(b"Subtype")
                .ok()
                .and_then(name_of)
                .as_deref()
                == Some("Widget");
            if is_widget_self && widget_ids.is_empty() {
                widget_ids.push(id);
            }
            out.push(FieldRef {
                id,
                name,
                ft,
                widget_ids,
            });
        }
    }
}

fn all_field_refs(doc: &Document) -> Vec<FieldRef> {
    let Some(acroform_id) = acroform_id(doc) else {
        return Vec::new();
    };
    let Some(fields) = doc
        .get_object(acroform_id)
        .ok()
        .and_then(|object| object.as_dict().ok())
        .and_then(|dict| dict.get(b"Fields").ok())
        .and_then(|object| resolve(doc, object))
        .and_then(|object| object.as_array().ok())
    else {
        return Vec::new();
    };
    let mut out = Vec::new();
    collect_field_refs(doc, fields, "", None, &mut out);
    out
}

fn classify(ft: &str, flags: i64) -> FormFieldType {
    match ft {
        "Tx" => FormFieldType::Text,
        "Btn" => {
            if flags & (1 << 16) != 0 {
                FormFieldType::Unknown
            } else if flags & (1 << 15) != 0 {
                FormFieldType::Radio
            } else {
                FormFieldType::Checkbox
            }
        }
        "Ch" => {
            if flags & (1 << 17) != 0 {
                FormFieldType::Choice
            } else {
                FormFieldType::ListBox
            }
        }
        "Sig" => FormFieldType::Signature,
        _ => FormFieldType::Unknown,
    }
}

fn choice_options(doc: &Document, dict: &Dictionary) -> Vec<String> {
    let Some(opt) = dict.get(b"Opt").ok() else {
        return Vec::new();
    };
    let Some(array) = resolve(doc, opt).and_then(|object| object.as_array().ok()) else {
        return Vec::new();
    };
    let mut result = Vec::new();
    for item in array {
        match resolve(doc, item) {
            Some(Object::Array(pair)) => {
                // [export display] pairs: use display text when available.
                let value = pair
                    .get(1)
                    .or(pair.first())
                    .and_then(|object| decode_pdf_string(object));
                if let Some(value) = value {
                    result.push(value);
                }
            }
            Some(other) => {
                if let Some(value) = decode_pdf_string(other) {
                    result.push(value);
                }
            }
            None => {}
        }
    }
    result
}

fn radio_options(doc: &Document, widget_ids: &[ObjectId]) -> Vec<String> {
    let mut options = Vec::new();
    for widget_id in widget_ids {
        if let Some(dict) = doc.get_object(*widget_id).ok().and_then(|o| o.as_dict().ok()) {
            if let Some(ap) = dict
                .get(b"AP")
                .ok()
                .and_then(|object| resolve(doc, object))
                .and_then(|object| object.as_dict().ok())
                .and_then(|ap| ap.get(b"N").ok())
                .and_then(|object| resolve(doc, object))
                .and_then(|object| object.as_dict().ok())
            {
                for (key, _) in ap.iter() {
                    let name = String::from_utf8_lossy(key).into_owned();
                    if name != "Off" && !options.contains(&name) {
                        options.push(name);
                    }
                }
            }
        }
    }
    options.sort();
    options
}

fn read_field_value(doc: &Document, field: &FieldRef, field_type: FormFieldType) -> Option<FieldValue> {
    let dict = doc.get_object(field.id).ok().and_then(|o| o.as_dict().ok())?;
    let value = dict.get(b"V").ok()?;
    let value = resolve(doc, value).unwrap_or(value);
    match field_type {
        FormFieldType::Text => decode_pdf_string(value).map(FieldValue::Text),
        FormFieldType::Checkbox => {
            let checked = match value {
                Object::Name(name) => !name.eq_ignore_ascii_case(b"Off"),
                _ => decode_pdf_string(value)
                    .map(|text| !text.eq_ignore_ascii_case("off") && text != "false")
                    .unwrap_or(false),
            };
            Some(FieldValue::Checked(checked))
        }
        FormFieldType::Radio | FormFieldType::Choice => {
            decode_pdf_string(value).map(FieldValue::Selected)
        }
        FormFieldType::ListBox => match value {
            Object::Array(items) => Some(FieldValue::SelectedList(
                items
                    .iter()
                    .filter_map(|item| decode_pdf_string(resolve(doc, item).unwrap_or(item)))
                    .collect(),
            )),
            _ => decode_pdf_string(value).map(FieldValue::Selected),
        },
        _ => None,
    }
}

/// List all form fields with their current values.
pub fn list_fields(doc: &Document) -> PdfResult<Vec<FormField>> {
    let mut fields = Vec::new();
    for field in all_field_refs(doc) {
        let Some(dict) = doc.get_object(field.id).ok().and_then(|o| o.as_dict().ok()) else {
            continue;
        };
        let flags = dict.get(b"Ff").ok().map(object_to_i64).unwrap_or(0);
        let ft = field.ft.clone().unwrap_or_default();
        let field_type = classify(&ft, flags);
        let options = match field_type {
            FormFieldType::Radio => radio_options(doc, &field.widget_ids),
            FormFieldType::Choice | FormFieldType::ListBox => choice_options(doc, dict),
            _ => Vec::new(),
        };
        fields.push(FormField {
            name: field.name.clone(),
            field_type,
            value: read_field_value(doc, &field, field_type),
            options,
            read_only: flags & 1 != 0,
        });
    }
    Ok(fields)
}

fn widget_rect(doc: &Document, widget_id: ObjectId) -> Option<[f32; 4]> {
    let dict = doc.get_object(widget_id).ok().and_then(|o| o.as_dict().ok())?;
    let rect = dict.get(b"Rect").ok()?;
    let rect = resolve(doc, rect).unwrap_or(rect);
    let array = rect.as_array().ok()?;
    if array.len() < 4 {
        return None;
    }
    Some([
        object_to_f32(&array[0]),
        object_to_f32(&array[1]),
        object_to_f32(&array[2]),
        object_to_f32(&array[3]),
    ])
}

fn widget_appearance_states(doc: &Document, widget_id: ObjectId) -> (bool, bool) {
    let Some(dict) = doc.get_object(widget_id).ok().and_then(|o| o.as_dict().ok()) else {
        return (false, false);
    };
    let Some(n_dict) = dict
        .get(b"AP")
        .ok()
        .and_then(|object| resolve(doc, object))
        .and_then(|object| object.as_dict().ok())
        .and_then(|ap| ap.get(b"N").ok())
        .and_then(|object| resolve(doc, object))
        .and_then(|object| object.as_dict().ok())
    else {
        return (false, false);
    };
    (n_dict.get(b"Off").is_ok(), n_dict.len() > 1 || (n_dict.len() == 1 && n_dict.get(b"Off").is_err()))
}

fn widget_on_state_name(doc: &Document, widget_id: ObjectId) -> Option<String> {
    let dict = doc.get_object(widget_id).ok().and_then(|o| o.as_dict().ok())?;
    let n_dict = dict
        .get(b"AP")
        .ok()
        .and_then(|object| resolve(doc, object))
        .and_then(|object| object.as_dict().ok())
        .and_then(|ap| ap.get(b"N").ok())
        .and_then(|object| resolve(doc, object))
        .and_then(|object| object.as_dict().ok())?;
    for (key, _) in n_dict.iter() {
        let name = String::from_utf8_lossy(key).into_owned();
        if name != "Off" {
            return Some(name);
        }
    }
    None
}

fn make_form_stream(
    doc: &mut Document,
    width: f32,
    height: f32,
    resources: Dictionary,
    operations: Vec<Operation>,
) -> PdfResult<ObjectId> {
    let content = Content { operations }.encode()?;
    let dict = dictionary! {
        "Type" => "XObject",
        "Subtype" => "Form",
        "FormType" => 1,
        "BBox" => vec![0.into(), 0.into(), width.into(), height.into()],
        "Resources" => resources,
    };
    Ok(doc.add_object(Stream::new(dict, content)))
}

fn is_win_ansi(text: &str) -> bool {
    text.chars().all(|ch| (ch as u32) <= 0xFF)
}

fn win_ansi_bytes(text: &str) -> Vec<u8> {
    text.chars().map(|ch| ch as u32 as u8).collect()
}

/// Build a text appearance form XObject and attach it to `widget_id` as `/AP /N`.
fn set_text_appearance(doc: &mut Document, widget_id: ObjectId, text: &str) -> PdfResult<()> {
    let rect = widget_rect(doc, widget_id).unwrap_or([0.0, 0.0, 120.0, 20.0]);
    let width = (rect[2] - rect[0]).abs().max(1.0);
    let height = (rect[3] - rect[1]).abs().max(1.0);

    let mut font_size = (height * 0.62).clamp(6.0, 14.0);
    let estimated_em: f32 = text
        .chars()
        .map(|ch| if (ch as u32) < 0x80 { 0.55 } else { 1.0 })
        .sum::<f32>()
        .max(1.0);
    let max_text_width = (width - 4.0).max(4.0);
    if estimated_em * font_size > max_text_width {
        font_size = (max_text_width / estimated_em).max(4.0);
    }

    let mut operations = vec![Operation::new("q", vec![])];
    let mut font_resources = Dictionary::new();

    if is_win_ansi(text) {
        let helvetica = doc.add_object(dictionary! {
            "Type" => "Font",
            "Subtype" => "Type1",
            "BaseFont" => "Helvetica",
            "Encoding" => "WinAnsiEncoding",
        });
        font_resources.set("F1", Object::Reference(helvetica));
        let bytes = win_ansi_bytes(text);
        operations.extend(text_ops("F1", font_size, height, Object::String(bytes, lopdf::StringFormat::Literal)));
    } else {
        #[cfg(feature = "html")]
        {
            let embedded = crate::html::paint::embed_text_font(
                doc,
                &crate::html::HtmlToPdfOptions::default(),
                text,
                "F1",
            )?;
            font_resources.set(
                embedded.resource_name.as_str(),
                Object::Reference(embedded.object_id),
            );
            let mut bytes = Vec::with_capacity(text.chars().count() * 2);
            for ch in text.chars() {
                let gid = embedded.char_to_gid.get(&ch).copied().unwrap_or(0);
                bytes.extend_from_slice(&gid.to_be_bytes());
            }
            operations.extend(text_ops(
                "F1",
                font_size,
                height,
                Object::String(bytes, lopdf::StringFormat::Hexadecimal),
            ));
        }
        #[cfg(not(feature = "html"))]
        {
            let replaced: String = text
                .chars()
                .map(|ch| if ch.is_ascii() { ch } else { '?' })
                .collect();
            let helvetica = doc.add_object(dictionary! {
                "Type" => "Font",
                "Subtype" => "Type1",
                "BaseFont" => "Helvetica",
            });
            font_resources.set("F1", Object::Reference(helvetica));
            let bytes = win_ansi_bytes(&replaced);
            operations.extend(text_ops("F1", font_size, height, Object::String(bytes, lopdf::StringFormat::Literal)));
        }
    }
    operations.push(Operation::new("Q", vec![]));

    let mut resources = Dictionary::new();
    resources.set("Font", font_resources);
    let stream_id = make_form_stream(doc, width, height, resources, operations)?;
    let widget = doc
        .get_object_mut(widget_id)
        .and_then(|object| object.as_dict_mut())
        .map_err(|error| PdfError::AnalysisError(format!("widget {widget_id:?}: {error}")))?;
    let mut ap = Dictionary::new();
    ap.set("N", Object::Reference(stream_id));
    widget.set("AP", Object::Dictionary(ap));
    Ok(())
}

fn text_ops(font_name: &str, font_size: f32, height: f32, text: Object) -> Vec<Operation> {
    let baseline = ((height - font_size) / 2.0 + font_size * 0.8).max(font_size * 0.8);
    vec![
        Operation::new("BT", vec![]),
        Operation::new("Tf", vec![Object::Name(font_name.as_bytes().to_vec()), font_size.into()]),
        Operation::new("Td", vec![2.0.into(), baseline.into()]),
        Operation::new("Tj", vec![text]),
        Operation::new("ET", vec![]),
    ]
}

fn append_rect(ops: &mut Vec<Operation>, x: f32, y: f32, w: f32, h: f32) {
    ops.push(Operation::new("re", vec![x.into(), y.into(), w.into(), h.into()]));
}

fn append_circle(ops: &mut Vec<Operation>, cx: f32, cy: f32, r: f32) {
    let k = r * 0.552_284_8;
    ops.push(Operation::new("m", vec![(cx + r).into(), cy.into()]));
    ops.push(Operation::new(
        "c",
        vec![
            (cx + r).into(),
            (cy + k).into(),
            (cx + k).into(),
            (cy + r).into(),
            cx.into(),
            (cy + r).into(),
        ],
    ));
    ops.push(Operation::new(
        "c",
        vec![
            (cx - k).into(),
            (cy + r).into(),
            (cx - r).into(),
            (cy + k).into(),
            (cx - r).into(),
            cy.into(),
        ],
    ));
    ops.push(Operation::new(
        "c",
        vec![
            (cx - r).into(),
            (cy - k).into(),
            (cx - k).into(),
            (cy - r).into(),
            cx.into(),
            (cy - r).into(),
        ],
    ));
    ops.push(Operation::new(
        "c",
        vec![
            (cx + k).into(),
            (cy - r).into(),
            (cx + r).into(),
            (cy - k).into(),
            (cx + r).into(),
            cy.into(),
        ],
    ));
    ops.push(Operation::new("h", vec![]));
}

/// Ensure checkbox / radio widget has `/AP /N` states and return its on-state name.
fn ensure_toggle_appearance(
    doc: &mut Document,
    widget_id: ObjectId,
    is_radio: bool,
) -> PdfResult<String> {
    if let Some(on_name) = widget_on_state_name(doc, widget_id) {
        let (has_off, has_on) = widget_appearance_states(doc, widget_id);
        if has_on && has_off {
            return Ok(on_name);
        }
    }
    let rect = widget_rect(doc, widget_id).unwrap_or([0.0, 0.0, 12.0, 12.0]);
    let width = (rect[2] - rect[0]).abs().max(1.0);
    let height = (rect[3] - rect[1]).abs().max(1.0);
    let line_width = (width.min(height) * 0.08).clamp(0.5, 1.5);

    let mut off_ops = vec![
        Operation::new("q", vec![]),
        Operation::new("G", vec![0.into()]),
        Operation::new("w", vec![line_width.into()]),
    ];
    if is_radio {
        let r = (width.min(height) / 2.0 - line_width).max(1.0);
        append_circle(&mut off_ops, width / 2.0, height / 2.0, r);
        off_ops.push(Operation::new("S", vec![]));
    } else {
        let inset = line_width / 2.0;
        append_rect(&mut off_ops, inset, inset, width - line_width, height - line_width);
        off_ops.push(Operation::new("S", vec![]));
    }
    off_ops.push(Operation::new("Q", vec![]));

    let mut on_ops = off_ops.clone();
    if is_radio {
        let mut dot = Vec::new();
        let r = (width.min(height) / 4.0).max(1.0);
        append_circle(&mut dot, width / 2.0, height / 2.0, r);
        dot.push(Operation::new("f", vec![]));
        on_ops.splice(off_ops.len() - 1..off_ops.len() - 1, dot);
    } else {
        let mut mark = vec![
            Operation::new("G", vec![0.into()]),
            Operation::new("w", vec![(line_width * 1.4).into()]),
        ];
        mark.push(Operation::new("m", vec![(width * 0.2).into(), (height * 0.5).into()]));
        mark.push(Operation::new("l", vec![(width * 0.42).into(), (height * 0.25).into()]));
        mark.push(Operation::new("l", vec![(width * 0.82).into(), (height * 0.78).into()]));
        mark.push(Operation::new("S", vec![]));
        on_ops.splice(off_ops.len() - 1..off_ops.len() - 1, mark);
    }

    let resources = Dictionary::new();
    let off_id = make_form_stream(doc, width, height, resources.clone(), off_ops)?;
    let on_id = make_form_stream(doc, width, height, resources, on_ops)?;
    let on_name = widget_on_state_name(doc, widget_id).unwrap_or_else(|| "Yes".to_string());
    let mut n_dict = Dictionary::new();
    n_dict.set("Off", Object::Reference(off_id));
    n_dict.set(on_name.clone(), Object::Reference(on_id));
    let ap = dictionary! { "N" => Object::Dictionary(n_dict) };
    if let Some(widget) = doc.get_object_mut(widget_id).ok().and_then(|o| o.as_dict_mut().ok()) {
        widget.set("AP", Object::Dictionary(ap));
    }
    Ok(on_name)
}

fn is_checked_text(value: &str) -> bool {
    matches!(
        value.trim().to_ascii_lowercase().as_str(),
        "true" | "1" | "yes" | "on" | "checked" | "✓"
    )
}

fn set_widget_state(doc: &mut Document, widget_id: ObjectId, state: &str) {
    if let Some(widget) = doc.get_object_mut(widget_id).ok().and_then(|o| o.as_dict_mut().ok()) {
        widget.set("AS", Object::Name(state.as_bytes().to_vec()));
    }
}

/// Fill fields with explicit typed values. Returns the number of fields updated.
pub fn fill_form(doc: &mut Document, values: &HashMap<String, FieldValue>) -> PdfResult<usize> {
    if values.is_empty() {
        return Ok(0);
    }
    let fields = all_field_refs(doc);
    let mut updated = 0usize;

    for field in &fields {
        let Some(value) = values.get(&field.name) else {
            continue;
        };
        let Some(dict) = doc
            .get_object(field.id)
            .ok()
            .and_then(|o| o.as_dict().ok())
            .cloned()
        else {
            continue;
        };
        let flags = dict.get(b"Ff").ok().map(object_to_i64).unwrap_or(0);
        let ft = field.ft.clone().unwrap_or_default();
        let field_type = classify(&ft, flags);

        match field_type {
            FormFieldType::Text => {
                let text = match value {
                    FieldValue::Text(text) => text.clone(),
                    FieldValue::Selected(text) => text.clone(),
                    FieldValue::Checked(flag) => flag.to_string(),
                    FieldValue::SelectedList(items) => items.join(", "),
                };
                if let Some(field_dict) = doc.get_object_mut(field.id).ok().and_then(|o| o.as_dict_mut().ok()) {
                    field_dict.set("V", encode_pdf_text(&text));
                }
                for widget_id in &field.widget_ids {
                    set_text_appearance(doc, *widget_id, &text)?;
                }
                updated += 1;
            }
            FormFieldType::Checkbox => {
                let checked = match value {
                    FieldValue::Checked(flag) => *flag,
                    FieldValue::Text(text) => is_checked_text(text),
                    FieldValue::Selected(text) => is_checked_text(text),
                    FieldValue::SelectedList(items) => !items.is_empty(),
                };
                let mut state_name = "Yes".to_string();
                for widget_id in &field.widget_ids {
                    state_name = ensure_toggle_appearance(doc, *widget_id, false)?;
                    let state = if checked { state_name.as_str() } else { "Off" };
                    set_widget_state(doc, *widget_id, state);
                }
                if let Some(field_dict) = doc.get_object_mut(field.id).ok().and_then(|o| o.as_dict_mut().ok()) {
                    field_dict.set(
                        "V",
                        Object::Name(if checked { state_name.as_bytes().to_vec() } else { b"Off".to_vec() }),
                    );
                }
                updated += 1;
            }
            FormFieldType::Radio => {
                let selected = match value {
                    FieldValue::Selected(name) => name.clone(),
                    FieldValue::Text(name) => name.clone(),
                    FieldValue::Checked(true) => String::new(),
                    _ => String::new(),
                };
                let mut chosen_state: Option<String> = None;
                for widget_id in &field.widget_ids {
                    let on_name = ensure_toggle_appearance(doc, *widget_id, true)?;
                    let is_match = if selected.is_empty() {
                        chosen_state.is_none()
                    } else {
                        on_name.eq_ignore_ascii_case(&selected) || selected == "*"
                    };
                    let state = if is_match {
                        chosen_state = Some(on_name.clone());
                        on_name.as_str()
                    } else {
                        "Off"
                    };
                    set_widget_state(doc, *widget_id, state);
                }
                if let Some(field_dict) = doc.get_object_mut(field.id).ok().and_then(|o| o.as_dict_mut().ok()) {
                    let state = chosen_state.unwrap_or_else(|| "Off".to_string());
                    field_dict.set("V", Object::Name(state.into_bytes()));
                }
                updated += 1;
            }
            FormFieldType::Choice | FormFieldType::ListBox => {
                let selected = match value {
                    FieldValue::Selected(text) => text.clone(),
                    FieldValue::Text(text) => text.clone(),
                    FieldValue::SelectedList(items) => items.first().cloned().unwrap_or_default(),
                    FieldValue::Checked(flag) => flag.to_string(),
                };
                let options = choice_options(doc, &dict);
                let display = options
                    .iter()
                    .find(|option| option.eq_ignore_ascii_case(&selected))
                    .cloned()
                    .unwrap_or_else(|| selected.clone());
                if let Some(field_dict) = doc.get_object_mut(field.id).ok().and_then(|o| o.as_dict_mut().ok()) {
                    field_dict.set("V", encode_pdf_text(&display));
                    if let Some(index) = options.iter().position(|option| option.eq_ignore_ascii_case(&selected)) {
                        field_dict.set("I", Object::Array(vec![Object::Integer(index as i64)]));
                    }
                }
                for widget_id in &field.widget_ids {
                    set_text_appearance(doc, *widget_id, &display)?;
                }
                updated += 1;
            }
            _ => {}
        }
    }

    if let Some(acroform_id) = acroform_id(doc) {
        if let Some(acroform) = doc.get_object_mut(acroform_id).ok().and_then(|o| o.as_dict_mut().ok()) {
            acroform.set("NeedAppearances", false);
        }
    }
    Ok(updated)
}

/// Fill fields from plain string values; conversion depends on the field type.
pub fn fill_form_text(doc: &mut Document, values: &[(&str, &str)]) -> PdfResult<usize> {
    let fields = list_fields(doc)?;
    let mut map = HashMap::new();
    for (name, raw) in values {
        let field_type = fields
            .iter()
            .find(|field| field.name == *name)
            .map(|field| field.field_type)
            .unwrap_or(FormFieldType::Text);
        let value = match field_type {
            FormFieldType::Checkbox => FieldValue::Checked(is_checked_text(raw)),
            FormFieldType::Radio | FormFieldType::Choice | FormFieldType::ListBox => {
                FieldValue::Selected((*raw).to_string())
            }
            _ => FieldValue::Text((*raw).to_string()),
        };
        map.insert((*name).to_string(), value);
    }
    fill_form(doc, &map)
}

/// Flatten all form fields: draw widget appearances onto pages and remove the form.
pub fn flatten_form(doc: &mut Document) -> PdfResult<()> {
    // Make sure every widget has an appearance stream.
    let fields = all_field_refs(doc);
    for field in &fields {
        let Some(dict) = doc
            .get_object(field.id)
            .ok()
            .and_then(|o| o.as_dict().ok())
            .cloned()
        else {
            continue;
        };
        let flags = dict.get(b"Ff").ok().map(object_to_i64).unwrap_or(0);
        let ft = field.ft.clone().unwrap_or_default();
        let field_type = classify(&ft, flags);
        match field_type {
            FormFieldType::Text => {
                let value = dict
                    .get(b"V")
                    .ok()
                    .and_then(|object| decode_pdf_string(resolve(doc, object).unwrap_or(object)))
                    .unwrap_or_default();
                for widget_id in &field.widget_ids {
                    if widget_appearance_states(doc, *widget_id) == (false, false) {
                        // No /AP /N dictionary: create a plain appearance if it's a text widget.
                        let has_stream_ap = dict
                            .get(b"AP")
                            .ok()
                            .and_then(|o| doc.get_object(o.as_reference().ok()?).ok())
                            .and_then(|o| o.as_dict().ok())
                            .and_then(|ap| ap.get(b"N").ok())
                            .and_then(|o| doc.get_object(o.as_reference().ok()?).ok())
                            .and_then(|o| o.as_stream().ok())
                            .is_some();
                        if !has_stream_ap {
                            set_text_appearance(doc, *widget_id, &value)?;
                        }
                    }
                }
            }
            FormFieldType::Checkbox | FormFieldType::Radio => {
                for widget_id in &field.widget_ids {
                    let _ = ensure_toggle_appearance(doc, *widget_id, field_type == FormFieldType::Radio)?;
                }
            }
            FormFieldType::Choice | FormFieldType::ListBox => {
                let value = dict
                    .get(b"V")
                    .ok()
                    .and_then(|object| decode_pdf_string(resolve(doc, object).unwrap_or(object)))
                    .unwrap_or_default();
                for widget_id in &field.widget_ids {
                    set_text_appearance(doc, *widget_id, &value)?;
                }
            }
            _ => {}
        }
    }

    // Stamp widget appearances onto pages and remove widget annotations.
    let pages: Vec<(u32, ObjectId)> = page_ids(doc);
    for (_, page_id) in pages {
        let page = doc
            .get_object(page_id)
            .ok()
            .and_then(|object| object.as_dict().ok())
            .cloned();
        let Some(page_dict) = page else {
            continue;
        };
        let Some(annots) = page_dict
            .get(b"Annots")
            .ok()
            .and_then(|object| resolve(doc, object))
            .and_then(|object| object.as_array().ok())
            .cloned()
        else {
            continue;
        };

        let mut kept_annots: Vec<Object> = Vec::new();
        let mut page_operations: Vec<Operation> = Vec::new();
        let mut page_xobjects: Vec<(String, ObjectId)> = Vec::new();

        for annot in &annots {
            let Some(annot_id) = annot.as_reference().ok() else {
                kept_annots.push(annot.clone());
                continue;
            };
            let Some(annot_dict) = doc
                .get_object(annot_id)
                .ok()
                .and_then(|object| object.as_dict().ok())
                .cloned()
            else {
                kept_annots.push(annot.clone());
                continue;
            };
            let is_widget = annot_dict
                .get(b"Subtype")
                .ok()
                .and_then(name_of)
                .as_deref()
                == Some("Widget");
            if !is_widget {
                kept_annots.push(annot.clone());
                continue;
            }
            let Some(rect) = widget_rect(doc, annot_id) else {
                continue;
            };
            let Some(ap_stream_id) = resolve_widget_appearance(doc, &annot_dict) else {
                continue;
            };
            let Some(ap_stream) = doc
                .get_object(ap_stream_id)
                .ok()
                .and_then(|object| object.as_stream().ok())
                .cloned()
            else {
                continue;
            };
            let bbox = ap_stream
                .dict
                .get(b"BBox")
                .ok()
                .and_then(|object| resolve(doc, object))
                .and_then(|object| object.as_array().ok())
                .map(|array| {
                    (
                        object_to_f32(&array[0]),
                        object_to_f32(&array[1]),
                        object_to_f32(&array[2]),
                        object_to_f32(&array[3]),
                    )
                })
                .unwrap_or((0.0, 0.0, (rect[2] - rect[0]).abs(), (rect[3] - rect[1]).abs()));
            let (bbox_x0, bbox_y0, bbox_x1, bbox_y1) = bbox;
            let bbox_w = (bbox_x1 - bbox_x0).abs().max(1.0);
            let bbox_h = (bbox_y1 - bbox_y0).abs().max(1.0);
            let rect_w = (rect[2] - rect[0]).abs().max(1.0);
            let rect_h = (rect[3] - rect[1]).abs().max(1.0);
            let sx = rect_w / bbox_w;
            let sy = rect_h / bbox_h;
            let tx = rect[0].min(rect[2]) - bbox_x0 * sx;
            let ty = rect[1].min(rect[3]) - bbox_y0 * sy;
            let name = format!("Fm{}", page_xobjects.len() + 1);
            page_operations.push(Operation::new("q", vec![]));
            page_operations.push(Operation::new(
                "cm",
                vec![sx.into(), 0.into(), 0.into(), sy.into(), tx.into(), ty.into()],
            ));
            page_operations.push(Operation::new(
                "Do",
                vec![Object::Name(name.as_bytes().to_vec())],
            ));
            page_operations.push(Operation::new("Q", vec![]));
            page_xobjects.push((name, ap_stream_id));
        }

        if !page_xobjects.is_empty() {
            let mut resources = page_resources(doc, page_id)?;
            for (name, stream_id) in &page_xobjects {
                // Guarantee unique names even when a page already has XObjects.
                let unique = unique_resource_name(&resources, "XObject", name);
                register_resource(
                    &mut resources,
                    "XObject",
                    &unique,
                    Object::Reference(*stream_id),
                );
                // Fix the Do operand in the last emitted block if the name changed.
                if unique != *name {
                    for operation in page_operations.iter_mut().rev().take(4) {
                        if operation.operator == "Do" {
                            operation.operands = vec![Object::Name(unique.as_bytes().to_vec())];
                            break;
                        }
                    }
                }
            }
            set_page_resources(doc, page_id, resources)?;
            append_operations(doc, page_id, page_operations)?;
        }

        if let Some(page_mut) = doc.get_object_mut(page_id).ok().and_then(|o| o.as_dict_mut().ok()) {
            if kept_annots.is_empty() {
                page_mut.remove(b"Annots");
            } else {
                page_mut.set("Annots", Object::Array(kept_annots));
            }
        }
    }

    // Remove the AcroForm from the catalog.
    if let Some(acroform_id) = acroform_id(doc) {
        if let Ok(root_ref) = doc.trailer.get(b"Root").and_then(|object| object.as_reference()) {
            let _ = acroform_id;
            if let Some(catalog) = doc.get_object_mut(root_ref).ok().and_then(|o| o.as_dict_mut().ok()) {
                catalog.remove(b"AcroForm");
            }
        }
    }
    Ok(())
}

fn resolve_widget_appearance(doc: &Document, widget: &Dictionary) -> Option<ObjectId> {
    let ap = widget
        .get(b"AP")
        .ok()
        .and_then(|object| resolve(doc, object))
        .and_then(|object| object.as_dict().ok())?;
    let normal = ap.get(b"N").ok()?;
    match resolve(doc, normal) {
        Some(Object::Stream(_)) => normal.as_reference().ok(),
        Some(Object::Dictionary(states)) => {
            let state_name = widget
                .get(b"AS")
                .ok()
                .and_then(name_of)
                .unwrap_or_else(|| "Off".to_string());
            let chosen = states
                .get(state_name.as_bytes())
                .ok()
                .or_else(|| states.get(b"Off").ok())
                .or_else(|| states.iter().next().map(|(_, value)| value))?;
            chosen.as_reference().ok()
        }
        _ => None,
    }
}

// ---------------------------------------------------------------------------
// FDF / XFDF
// ---------------------------------------------------------------------------

fn fields_with_values(doc: &Document) -> PdfResult<Vec<FormField>> {
    let fields = list_fields(doc)?;
    Ok(fields.into_iter().filter(|field| field.value.is_some()).collect())
}

fn pdf_literal(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 2);
    out.push('(');
    for ch in text.chars() {
        match ch {
            '(' | ')' | '\\' => {
                out.push('\\');
                out.push(ch);
            }
            _ => out.push(ch),
        }
    }
    out.push(')');
    out
}

fn fdf_pdf_string(text: &str) -> String {
    if text.is_ascii() {
        pdf_literal(text)
    } else {
        let mut hex = String::from("FEFF");
        for unit in text.encode_utf16() {
            hex.push_str(&format!("{unit:04X}"));
        }
        format!("<{hex}>")
    }
}

/// Serialize field values as an FDF document.
pub fn export_fdf(doc: &Document) -> PdfResult<Vec<u8>> {
    let fields = fields_with_values(doc)?;
    let mut field_entries = String::new();
    for field in &fields {
        let Some(value) = &field.value else { continue };
        let value_token = match value {
            FieldValue::Text(text) => fdf_pdf_string(text),
            FieldValue::Checked(flag) => {
                if *flag {
                    "/Yes".to_string()
                } else {
                    "/Off".to_string()
                }
            }
            FieldValue::Selected(text) => fdf_pdf_string(text),
            FieldValue::SelectedList(items) => {
                let inner: Vec<String> = items.iter().map(|item| fdf_pdf_string(item)).collect();
                format!("[{}]", inner.join(" "))
            }
        };
        field_entries.push_str(&format!(
            "<< /T {} /V {} >>\n",
            fdf_pdf_string(&field.name),
            value_token
        ));
    }
    let body = format!(
        "%FDF-1.2\n%\u{e2}\u{e3}\u{cf}\u{d3}\n1 0 obj\n<< /FDF << /Fields [\n{field_entries}] >> >>\nendobj\ntrailer\n<< /Root 1 0 R >>\n%%EOF\n"
    );
    Ok(body.into_bytes())
}

fn pdf_string_escape(text: &str) -> String {
    let mut out = String::new();
    for ch in text.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            _ => out.push(ch),
        }
    }
    out
}

fn xml_unescape(text: &str) -> String {
    text.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&amp;", "&")
}

/// Serialize field values as an XFDF XML document.
pub fn export_xfdf(doc: &Document) -> PdfResult<String> {
    let fields = fields_with_values(doc)?;
    let mut xml = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<xfdf xmlns=\"http://ns.adobe.com/xfdf/\">\n  <fields>\n",
    );
    for field in &fields {
        let Some(value) = &field.value else { continue };
        let value_text = match value {
            FieldValue::Text(text) => text.clone(),
            FieldValue::Checked(flag) => if *flag { "Yes" } else { "Off" }.to_string(),
            FieldValue::Selected(text) => text.clone(),
            FieldValue::SelectedList(items) => items.join(","),
        };
        xml.push_str(&format!(
            "    <field name=\"{}\"><value>{}</value></field>\n",
            pdf_string_escape(&field.name),
            pdf_string_escape(&value_text)
        ));
    }
    xml.push_str("  </fields>\n</xfdf>\n");
    Ok(xml)
}

/// Read a PDF token (string, hex string or name) starting at `index` in `text`.
fn read_pdf_token(text: &str, mut index: usize) -> Option<(String, usize, bool)> {
    let bytes = text.as_bytes();
    while index < bytes.len() && bytes[index].is_ascii_whitespace() {
        index += 1;
    }
    if index >= bytes.len() {
        return None;
    }
    match bytes[index] {
        b'/' => {
            let start = index + 1;
            let mut end = start;
            while end < bytes.len() && !bytes[end].is_ascii_whitespace() && bytes[end] != b']' && bytes[end] != b'>' {
                end += 1;
            }
            Some((format!("/{}", &text[start..end]), end, false))
        }
        b'(' => {
            let mut depth = 1usize;
            let mut result = String::new();
            index += 1;
            while index < bytes.len() && depth > 0 {
                let byte = bytes[index];
                match byte {
                    b'\\' if index + 1 < bytes.len() => {
                        index += 1;
                        let escaped = bytes[index];
                        result.push(match escaped {
                            b'n' => '\n',
                            b'r' => '\r',
                            b't' => '\t',
                            b'(' => '(',
                            b')' => ')',
                            b'\\' => '\\',
                            other => other as char,
                        });
                    }
                    b'(' => {
                        depth += 1;
                        result.push('(');
                    }
                    b')' => {
                        depth -= 1;
                        if depth > 0 {
                            result.push(')');
                        }
                    }
                    _ => result.push(byte as char),
                }
                index += 1;
            }
            Some((result, index, true))
        }
        b'<' => {
            let start = index + 1;
            let mut end = start;
            while end < bytes.len() && bytes[end] != b'>' {
                end += 1;
            }
            let hex: String = text[start..end]
                .chars()
                .filter(|ch| ch.is_ascii_hexdigit())
                .collect();
            let mut decoded = Vec::with_capacity(hex.len() / 2);
            let hex_bytes = hex.as_bytes();
            let mut k = 0;
            while k + 1 < hex_bytes.len() {
                if let Ok(value) = u8::from_str_radix(&hex[k..k + 2], 16) {
                    decoded.push(value);
                }
                k += 2;
            }
            let value = if decoded.len() >= 2 && decoded[0] == 0xFE && decoded[1] == 0xFF {
                let units: Vec<u16> = decoded[2..]
                    .chunks_exact(2)
                    .map(|chunk| u16::from_be_bytes([chunk[0], chunk[1]]))
                    .collect();
                String::from_utf16_lossy(&units)
            } else {
                String::from_utf8_lossy(&decoded).into_owned()
            };
            Some((value, end + 1, true))
        }
        _ => {
            let start = index;
            let mut end = start;
            while end < bytes.len() && !bytes[end].is_ascii_whitespace() && bytes[end] != b']' {
                end += 1;
            }
            Some((text[start..end].to_string(), end, true))
        }
    }
}

/// Import field values from FDF bytes into the document.
pub fn import_fdf(doc: &mut Document, fdf: &[u8]) -> PdfResult<usize> {
    let text = String::from_utf8_lossy(fdf);
    let fields = list_fields(doc)?;
    let field_types: HashMap<String, FormFieldType> = fields
        .iter()
        .map(|field| (field.name.clone(), field.field_type))
        .collect();

    let mut values: HashMap<String, FieldValue> = HashMap::new();
    let mut cursor = 0usize;
    while let Some(offset) = text[cursor..].find("/T") {
        let mut index = cursor + offset + 2;
        let Some((name, next, _)) = read_pdf_token(&text, index) else {
            break;
        };
        index = next;
        // Find the following /V token.
        let Some(v_offset) = text[index..].find("/V") else {
            break;
        };
        let v_start = index + v_offset + 2;
        let Some((value_token, after, is_string)) = read_pdf_token(&text, v_start) else {
            break;
        };
        let field_type = field_types
            .get(&name)
            .copied()
            .unwrap_or(FormFieldType::Text);
        let value = match field_type {
            FormFieldType::Checkbox => FieldValue::Checked(
                !value_token.eq_ignore_ascii_case("Off")
                    && !value_token.eq_ignore_ascii_case("/Off")
                    && value_token != "false",
            ),
            FormFieldType::Radio | FormFieldType::Choice | FormFieldType::ListBox => {
                let cleaned = value_token.trim_start_matches('/').to_string();
                FieldValue::Selected(cleaned)
            }
            _ => FieldValue::Text(if is_string { value_token } else { value_token.trim_start_matches('/').to_string() }),
        };
        values.insert(name, value);
        cursor = after;
    }
    fill_form(doc, &values)
}

/// Import field values from XFDF XML into the document.
pub fn import_xfdf(doc: &mut Document, xml: &str) -> PdfResult<usize> {
    let fields = list_fields(doc)?;
    let field_types: HashMap<String, FormFieldType> = fields
        .iter()
        .map(|field| (field.name.clone(), field.field_type))
        .collect();

    let mut values: HashMap<String, FieldValue> = HashMap::new();
    let mut rest = xml;
    while let Some(start) = rest.find("<field ") {
        let after_tag = &rest[start..];
        let Some(tag_end) = after_tag.find('>') else {
            break;
        };
        let tag = &after_tag[..tag_end];
        let name = tag
            .split("name=")
            .nth(1)
            .and_then(|part| part.trim().strip_prefix('"'))
            .and_then(|part| part.split('"').next())
            .map(xml_unescape);
        let body_and_rest = &after_tag[tag_end + 1..];
        let (body, next_rest) = match body_and_rest.find("</field>") {
            Some(end) => (&body_and_rest[..end], &body_and_rest[end + 8..]),
            None => (body_and_rest, ""),
        };
        if let Some(name) = name {
            let value = extract_xml_value(body).map(|value| xml_unescape(value.trim()));
            if let Some(value_text) = value {
                let field_type = field_types
                    .get(&name)
                    .copied()
                    .unwrap_or(FormFieldType::Text);
                let field_value = match field_type {
                    FormFieldType::Checkbox => FieldValue::Checked(is_checked_text(&value_text)),
                    FormFieldType::Radio | FormFieldType::Choice | FormFieldType::ListBox => {
                        FieldValue::Selected(value_text)
                    }
                    _ => FieldValue::Text(value_text),
                };
                values.insert(name, field_value);
            }
        }
        rest = next_rest;
    }
    fill_form(doc, &values)
}

fn extract_xml_value(body: &str) -> Option<&str> {
    let start = body.find("<value>")? + "<value>".len();
    let end = body[start..].find("</value>")? + start;
    Some(&body[start..end])
}
