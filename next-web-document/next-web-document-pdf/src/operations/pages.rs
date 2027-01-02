//! Page box management, page order, overlays/N-up and true content redaction.

use std::collections::{HashMap, HashSet};

use lopdf::content::{Content, Operation};
use lopdf::{Dictionary, Document, Object, ObjectId, Stream, dictionary};

use crate::{
    PdfResult,
    core::{
        content::{append_operations, register_resource, unique_resource_name},
        page::{
            MediaBox, page_content_bytes, page_dict, page_media_box, page_resources,
            set_page_resources,
        },
    },
    error::pdf_error::PdfError,
};

/// Rectangle in PDF user space: origin is the bottom-left corner, units are points.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PdfRect {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

impl PdfRect {
    pub fn new(x: f32, y: f32, width: f32, height: f32) -> Self {
        Self {
            x,
            y,
            width,
            height,
        }
    }

    fn from_pdf_bounds(llx: f32, lly: f32, urx: f32, ury: f32) -> Self {
        Self {
            x: llx,
            y: lly,
            width: (urx - llx).abs(),
            height: (ury - lly).abs(),
        }
    }

    fn to_pdf_array(&self) -> [f32; 4] {
        [
            self.x,
            self.y,
            self.x + self.width,
            self.y + self.height,
        ]
    }

    fn intersects(&self, other: &PdfRect) -> bool {
        let self_x2 = self.x + self.width;
        let self_y2 = self.y + self.height;
        let other_x2 = other.x + other.width;
        let other_y2 = other.y + other.height;
        self.x < other_x2 && self_x2 > other.x && self.y < other_y2 && self_y2 > other.y
    }
}

/// Standard page boundary boxes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PageBoxKind {
    Media,
    Crop,
    Bleed,
    Trim,
    Art,
}

impl PageBoxKind {
    fn key(self) -> &'static [u8] {
        match self {
            Self::Media => b"MediaBox",
            Self::Crop => b"CropBox",
            Self::Bleed => b"BleedBox",
            Self::Trim => b"TrimBox",
            Self::Art => b"ArtBox",
        }
    }
}

fn page_id_for(doc: &Document, page_number: u32) -> PdfResult<ObjectId> {
    doc.get_pages()
        .get(&page_number)
        .copied()
        .ok_or(PdfError::InvalidPageNumber(page_number))
}

fn array_to_rect(object: &Object) -> Option<PdfRect> {
    let array = object.as_array().ok()?;
    if array.len() < 4 {
        return None;
    }
    let value = |index: usize| -> f32 {
        match &array[index] {
            Object::Integer(v) => *v as f32,
            Object::Real(v) => *v,
            _ => 0.0,
        }
    };
    Some(PdfRect::from_pdf_bounds(value(0), value(1), value(2), value(3)))
}

/// Read a page box. Crop/Bleed/Trim/Art fall back to MediaBox when absent (PDF spec behavior).
pub fn page_box(doc: &Document, page_number: u32, kind: PageBoxKind) -> PdfResult<PdfRect> {
    let page_id = page_id_for(doc, page_number)?;
    let page = page_dict(doc, page_id)?;
    if let Some(object) = crate::core::page::resolve_inherited(doc, page, kind.key())? {
        if let Some(rect) = array_to_rect(&object) {
            return Ok(rect);
        }
    }
    if kind == PageBoxKind::Media {
        let media = page_media_box(doc, page_id)?;
        return Ok(PdfRect::new(0.0, 0.0, media.width as f32, media.height as f32));
    }
    page_box(doc, page_number, PageBoxKind::Media)
}

/// Set a page box (`MediaBox`, `CropBox`, `BleedBox`, `TrimBox` or `ArtBox`).
pub fn set_page_box(
    doc: &mut Document,
    page_number: u32,
    kind: PageBoxKind,
    rect: PdfRect,
) -> PdfResult<()> {
    let page_id = page_id_for(doc, page_number)?;
    let bounds = rect.to_pdf_array();
    let page = crate::core::page::page_dict_mut(doc, page_id)?;
    page.set(
        kind.key().to_vec(),
        Object::Array(bounds.iter().map(|v| Object::Real(*v)).collect()),
    );
    Ok(())
}

/// Reorder the pages of the document. `order` contains 1-based page numbers and must
/// be a permutation of all existing pages.
pub fn reorder_pages(doc: &mut Document, order: &[u32]) -> PdfResult<()> {
    let pages = doc.get_pages();
    if order.len() != pages.len() {
        return Err(PdfError::InvalidArgument(format!(
            "order contains {} pages but document has {}",
            order.len(),
            pages.len()
        )));
    }
    let mut seen = HashSet::new();
    let mut new_kids = Vec::with_capacity(order.len());
    for &number in order {
        if !seen.insert(number) {
            return Err(PdfError::InvalidArgument(format!(
                "duplicate page number in order: {number}"
            )));
        }
        let page_id = pages
            .get(&number)
            .copied()
            .ok_or(PdfError::InvalidPageNumber(number))?;
        new_kids.push(Object::Reference(page_id));
    }

    // Locate the root Pages node from the catalog.
    let catalog = doc
        .catalog()
        .map_err(|error| PdfError::AnalysisError(format!("missing catalog: {error}")))?
        .clone();
    let pages_id = catalog
        .get(b"Pages")
        .and_then(|object| object.as_reference())
        .map_err(|error| PdfError::AnalysisError(format!("catalog has no Pages: {error}")))?;
    let count = new_kids.len() as i64;
    let pages_dict = doc
        .get_object_mut(pages_id)
        .and_then(|object| object.as_dict_mut())
        .map_err(|error| PdfError::AnalysisError(format!("failed to access Pages: {error}")))?;
    pages_dict.set("Kids", Object::Array(new_kids));
    pages_dict.set("Count", count);
    Ok(())
}

// ---------------------------------------------------------------------------
// Object graph copying / form XObjects
// ---------------------------------------------------------------------------

fn copy_dict(
    source: &Document,
    dict: &Dictionary,
    target: &mut Document,
    map: &mut HashMap<ObjectId, ObjectId>,
) -> Dictionary {
    let mut copied = Dictionary::new();
    for (key, value) in dict.iter() {
        copied.set(key.clone(), copy_object(source, value, target, map));
    }
    copied
}

fn copy_object(
    source: &Document,
    object: &Object,
    target: &mut Document,
    map: &mut HashMap<ObjectId, ObjectId>,
) -> Object {
    match object {
        Object::Reference(id) => {
            if let Some(new_id) = map.get(id) {
                return Object::Reference(*new_id);
            }
            let new_id = target.new_object_id();
            map.insert(*id, new_id);
            let copied = match source.get_object(*id) {
                Ok(inner) => copy_object(source, inner, target, map),
                Err(_) => Object::Null,
            };
            target.objects.insert(new_id, copied);
            Object::Reference(new_id)
        }
        Object::Array(items) => Object::Array(
            items
                .iter()
                .map(|item| copy_object(source, item, target, map))
                .collect(),
        ),
        Object::Dictionary(dict) => Object::Dictionary(copy_dict(source, dict, target, map)),
        Object::Stream(stream) => {
            let dict = copy_dict(source, &stream.dict, target, map);
            Object::Stream(Stream::new(dict, stream.content.clone()))
        }
        other => other.clone(),
    }
}

fn build_form_xobject(
    source: &Document,
    page_id: ObjectId,
    target: &mut Document,
    map: &mut HashMap<ObjectId, ObjectId>,
) -> PdfResult<(ObjectId, MediaBox)> {
    let media = page_media_box(source, page_id)?;
    let content = page_content_bytes(source, page_id)?;
    let resources = page_resources(source, page_id)?;
    let copied_resources =
        copy_object(source, &Object::Dictionary(resources), target, map);
    let mut dict = Dictionary::new();
    dict.set("Type", Object::Name(b"XObject".to_vec()));
    dict.set("Subtype", Object::Name(b"Form".to_vec()));
    dict.set("FormType", 1);
    dict.set(
        "BBox",
        Object::Array(vec![
            0.into(),
            0.into(),
            Object::Real(media.width as f32),
            Object::Real(media.height as f32),
        ]),
    );
    dict.set("Resources", copied_resources);
    let form_id = target.add_object(Stream::new(dict, content));
    Ok((form_id, media))
}

/// Overlay one page of `overlay` onto a page of `target` at the same coordinates
/// (origin bottom-left). The overlay is embedded as a Form XObject.
pub fn overlay_page(
    target: &mut Document,
    overlay: &Document,
    target_page: u32,
    overlay_page: u32,
) -> PdfResult<()> {
    let target_page_id = page_id_for(target, target_page)?;
    let overlay_page_id = page_id_for(overlay, overlay_page)?;

    let mut map = HashMap::new();
    let (form_id, _) = build_form_xobject(overlay, overlay_page_id, target, &mut map)?;

    let mut resources = page_resources(target, target_page_id)?;
    let name = unique_resource_name(&resources, "XObject", "Overlay");
    register_resource(
        &mut resources,
        "XObject",
        &name,
        Object::Reference(form_id),
    );
    set_page_resources(target, target_page_id, resources)?;

    let operations = vec![
        Operation::new("q", vec![]),
        Operation::new("Do", vec![Object::Name(name.into_bytes())]),
        Operation::new("Q", vec![]),
    ];
    append_operations(target, target_page_id, operations)
}

/// Overlay every target page with the corresponding overlay page (cycled if the
/// overlay document has fewer pages).
pub fn overlay_pages(target: &mut Document, overlay: &Document) -> PdfResult<()> {
    let target_pages: Vec<u32> = target.get_pages().keys().copied().collect();
    let overlay_pages: Vec<u32> = overlay.get_pages().keys().copied().collect();
    if overlay_pages.is_empty() {
        return Err(PdfError::InvalidArgument(
            "overlay document has no pages".to_string(),
        ));
    }
    for (index, target_page_number) in target_pages.into_iter().enumerate() {
        let source_page_number = overlay_pages[index % overlay_pages.len()];
        overlay_page(target, overlay, target_page_number, source_page_number)?;
    }
    Ok(())
}

/// Arrange all pages of `source` into an N-up grid on sheets of the same size
/// as the first source page. Each sheet contains `rows * cols` source pages.
pub fn n_up(source: &Document, rows: usize, cols: usize) -> PdfResult<Document> {
    if rows == 0 || cols == 0 {
        return Err(PdfError::InvalidArgument(
            "n_up rows and cols must be greater than zero".to_string(),
        ));
    }
    let source_pages: Vec<ObjectId> = source.get_pages().values().copied().collect();
    if source_pages.is_empty() {
        return Err(PdfError::InvalidArgument(
            "source document has no pages".to_string(),
        ));
    }
    let sheet_media = page_media_box(source, source_pages[0])?;
    let sheet_w = sheet_media.width as f32;
    let sheet_h = sheet_media.height as f32;

    let mut target = Document::with_version("1.5");
    let pages_id = target.new_object_id();

    // Embed each source page once as a Form XObject.
    let mut forms: Vec<(String, ObjectId, MediaBox)> = Vec::with_capacity(source_pages.len());
    {
        let mut map = HashMap::new();
        for (index, page_id) in source_pages.iter().enumerate() {
            let (form_id, media) = build_form_xobject(source, *page_id, &mut target, &mut map)?;
            forms.push((format!("P{}", index + 1), form_id, media));
        }
    }

    let per_sheet = rows * cols;
    let cell_w = sheet_w / cols as f32;
    let cell_h = sheet_h / rows as f32;
    let mut page_ids: Vec<ObjectId> = Vec::new();

    for chunk in forms.chunks(per_sheet) {
        let mut operations: Vec<Operation> = Vec::new();
        let mut xobjects = Dictionary::new();
        for (index, (name, form_id, media)) in chunk.iter().enumerate() {
            let row = index / cols;
            let col = index % cols;
            let media_w = media.width as f32;
            let media_h = media.height as f32;
            let scale = (cell_w / media_w).min(cell_h / media_h);
            let draw_w = media_w * scale;
            let draw_h = media_h * scale;
            let cell_x = col as f32 * cell_w;
            let cell_y = sheet_h - (row + 1) as f32 * cell_h;
            let tx = cell_x + (cell_w - draw_w) / 2.0;
            let ty = cell_y + (cell_h - draw_h) / 2.0;

            operations.push(Operation::new("q", vec![]));
            operations.push(Operation::new(
                "cm",
                vec![
                    draw_w.into(),
                    0.into(),
                    0.into(),
                    draw_h.into(),
                    tx.into(),
                    ty.into(),
                ],
            ));
            operations.push(Operation::new(
                "Do",
                vec![Object::Name(name.as_bytes().to_vec())],
            ));
            operations.push(Operation::new("Q", vec![]));
            xobjects.set(name.clone(), Object::Reference(*form_id));
        }

        let content = Content { operations }.encode()?;
        let content_id = target.add_object(Stream::new(Dictionary::new(), content));
        let mut resources = Dictionary::new();
        resources.set("XObject", xobjects);
        let page_dict = dictionary! {
            "Type" => "Page",
            "Parent" => pages_id,
            "MediaBox" => vec![0.into(), 0.into(), Object::Real(sheet_w), Object::Real(sheet_h)],
            "Contents" => content_id,
            "Resources" => resources,
        };
        page_ids.push(target.add_object(page_dict));
    }

    let count = page_ids.len() as i64;
    let pages_dict = dictionary! {
        "Type" => "Pages",
        "Kids" => page_ids.into_iter().map(Object::Reference).collect::<Vec<_>>(),
        "Count" => count,
    };
    target.objects.insert(pages_id, Object::Dictionary(pages_dict));
    let catalog_id = target.add_object(dictionary! {
        "Type" => "Catalog",
        "Pages" => pages_id,
    });
    target.trailer.set("Root", catalog_id);
    target.compress();
    Ok(target)
}

// ---------------------------------------------------------------------------
// True redaction
// ---------------------------------------------------------------------------

fn num(object: &Object) -> f32 {
    match object {
        Object::Integer(value) => *value as f32,
        Object::Real(value) => *value,
        _ => 0.0,
    }
}

fn object_bytes(object: &Object) -> Vec<u8> {
    match object {
        Object::String(bytes, _) => bytes.clone(),
        _ => Vec::new(),
    }
}

fn matrix_multiply(m1: [f32; 6], m2: [f32; 6]) -> [f32; 6] {
    // Row-vector convention: [x y 1] * M, with M = [a b c d e f].
    [
        m1[0] * m2[0] + m1[1] * m2[2],
        m1[0] * m2[1] + m1[1] * m2[3],
        m1[2] * m2[0] + m1[3] * m2[2],
        m1[2] * m2[1] + m1[3] * m2[3],
        m1[4] * m2[0] + m1[5] * m2[2] + m2[4],
        m1[4] * m2[1] + m1[5] * m2[3] + m2[5],
    ]
}

fn transform_point(m: [f32; 6], x: f32, y: f32) -> (f32, f32) {
    (
        m[0] * x + m[2] * y + m[4],
        m[1] * x + m[3] * y + m[5],
    )
}

fn transformed_bbox(m: [f32; 6], x: f32, y: f32, w: f32, h: f32) -> PdfRect {
    let corners = [
        transform_point(m, x, y),
        transform_point(m, x + w, y),
        transform_point(m, x, y + h),
        transform_point(m, x + w, y + h),
    ];
    let (min_x, max_x) = corners.iter().fold((f32::MAX, f32::MIN), |(min, max), (px, _)| {
        (min.min(*px), max.max(*px))
    });
    let (min_y, max_y) = corners.iter().fold((f32::MAX, f32::MIN), |(min, max), (_, py)| {
        (min.min(*py), max.max(*py))
    });
    PdfRect::new(min_x, min_y, (max_x - min_x).max(0.0), (max_y - min_y).max(0.0))
}

#[derive(Clone)]
struct GraphicsState {
    ctm: [f32; 6],
    font_name: Option<String>,
    font_size: f32,
    leading: f32,
}

/// Remove content intersecting `regions` from a page content stream and paint an
/// opaque mask over the redacted areas. Text runs, images and vector paths that
/// intersect any region are physically dropped from the stream (not merely covered).
pub fn redact_regions(
    doc: &mut Document,
    page_number: u32,
    regions: &[PdfRect],
    mask_color: Option<(f32, f32, f32)>,
) -> PdfResult<()> {
    if regions.is_empty() {
        return Ok(());
    }
    let page_id = page_id_for(doc, page_number)?;
    let content_bytes = page_content_bytes(doc, page_id)?;
    if content_bytes.is_empty() {
        return Ok(());
    }
    let content = Content::decode(&content_bytes).map_err(|error| {
        PdfError::AnalysisError(format!("failed to parse page content stream: {error}"))
    })?;
    let resources = page_resources(doc, page_id)?;

    let mut state = GraphicsState {
        ctm: [1.0, 0.0, 0.0, 1.0, 0.0, 0.0],
        font_name: None,
        font_size: 12.0,
        leading: 0.0,
    };
    let mut stack: Vec<GraphicsState> = Vec::new();
    let mut tm = [1.0f32, 0.0, 0.0, 1.0, 0.0, 0.0];
    let mut tlm = tm;
    let mut kept: Vec<Operation> = Vec::with_capacity(content.operations.len());
    let mut path_ops: Vec<Operation> = Vec::new();
    let mut path_bbox: Option<PdfRect> = None;

    let merge_bbox = |current: &mut Option<PdfRect>, next: PdfRect| {
        *current = Some(match current {
            Some(existing) => {
                let min_x = existing.x.min(next.x);
                let min_y = existing.y.min(next.y);
                let max_x = (existing.x + existing.width).max(next.x + next.width);
                let max_y = (existing.y + existing.height).max(next.y + next.height);
                PdfRect::new(min_x, min_y, max_x - min_x, max_y - min_y)
            }
            None => next,
        });
    };

    let path_points = |operator: &str, operands: &[Object], ctm: [f32; 6]| -> Vec<(f32, f32)> {
        let point = |args: &[Object], index: usize| -> (f32, f32) {
            (
                args.get(index).map(num).unwrap_or(0.0),
                args.get(index + 1).map(num).unwrap_or(0.0),
            )
        };
        let mut points = Vec::new();
        match operator {
            "m" | "l" => {
                let (x, y) = point(operands, 0);
                points.push(transform_point(ctm, x, y));
            }
            "c" => {
                for index in [0usize, 2, 4] {
                    let (x, y) = point(operands, index);
                    points.push(transform_point(ctm, x, y));
                }
            }
            "v" | "y" => {
                for index in [0usize, 2] {
                    let (x, y) = point(operands, index);
                    points.push(transform_point(ctm, x, y));
                }
            }
            "re" => {
                let x = operands.first().map(num).unwrap_or(0.0);
                let y = operands.get(1).map(num).unwrap_or(0.0);
                let w = operands.get(2).map(num).unwrap_or(0.0);
                let h = operands.get(3).map(num).unwrap_or(0.0);
                for (px, py) in [(x, y), (x + w, y), (x, y + h), (x + w, y + h)] {
                    points.push(transform_point(ctm, px, py));
                }
            }
            _ => {}
        }
        points
    };

    for operation in content.operations {
        let operator = operation.operator.as_str();
        match operator {
            "q" => {
                stack.push(state.clone());
                kept.push(operation);
            }
            "Q" => {
                if let Some(previous) = stack.pop() {
                    state = previous;
                }
                kept.push(operation);
            }
            "cm" => {
                if operation.operands.len() >= 6 {
                    let m = [
                        num(&operation.operands[0]),
                        num(&operation.operands[1]),
                        num(&operation.operands[2]),
                        num(&operation.operands[3]),
                        num(&operation.operands[4]),
                        num(&operation.operands[5]),
                    ];
                    state.ctm = matrix_multiply(m, state.ctm);
                }
                kept.push(operation);
            }
            "Tf" => {
                state.font_name = operation.operands.first().and_then(|object| match object {
                    Object::Name(name) => Some(String::from_utf8_lossy(name).into_owned()),
                    _ => None,
                });
                state.font_size = operation.operands.get(1).map(num).unwrap_or(state.font_size);
                kept.push(operation);
            }
            "TL" => {
                state.leading = operation.operands.first().map(num).unwrap_or(0.0);
                kept.push(operation);
            }
            "BT" => {
                tm = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];
                tlm = tm;
                kept.push(operation);
            }
            "ET" => {
                kept.push(operation);
            }
            "Tm" => {
                if operation.operands.len() >= 6 {
                    tm = [
                        num(&operation.operands[0]),
                        num(&operation.operands[1]),
                        num(&operation.operands[2]),
                        num(&operation.operands[3]),
                        num(&operation.operands[4]),
                        num(&operation.operands[5]),
                    ];
                    tlm = tm;
                }
                kept.push(operation);
            }
            "Td" | "TD" => {
                let tx = operation.operands.first().map(num).unwrap_or(0.0);
                let ty = operation.operands.get(1).map(num).unwrap_or(0.0);
                if operator == "TD" {
                    state.leading = -ty;
                }
                tlm = matrix_multiply([1.0, 0.0, 0.0, 1.0, tx, ty], tlm);
                tm = tlm;
                kept.push(operation);
            }
            "T*" => {
                tlm = matrix_multiply([1.0, 0.0, 0.0, 1.0, 0.0, -state.leading], tlm);
                tm = tlm;
                kept.push(operation);
            }
            "Tj" | "TJ" | "'" | "\"" => {
                if operator == "'" || operator == "\"" {
                    tlm = matrix_multiply([1.0, 0.0, 0.0, 1.0, 0.0, -state.leading], tlm);
                    tm = tlm;
                }
                let mut text_bytes = Vec::new();
                match operator {
                    "TJ" => {
                        if let Some(Object::Array(items)) = operation.operands.first() {
                            for item in items {
                                text_bytes.extend_from_slice(&object_bytes(item));
                            }
                        }
                    }
                    "'" | "\"" => {
                        if let Some(last) = operation.operands.last() {
                            text_bytes.extend_from_slice(&object_bytes(last));
                        }
                    }
                    _ => {
                        if let Some(first) = operation.operands.first() {
                            text_bytes.extend_from_slice(&object_bytes(first));
                        }
                    }
                }
                if text_bytes_intersects(
                    &text_bytes,
                    state.font_size,
                    tm,
                    state.ctm,
                    regions,
                ) {
                    // Drop the text-showing operator entirely: the glyphs no longer exist
                    // in the output content stream.
                    if operator == "'" || operator == "\"" {
                        kept.push(Operation::new("T*", vec![]));
                    }
                    continue;
                }
                kept.push(operation);
            }
            "m" | "l" | "c" | "v" | "y" | "re" | "h" => {
                let points = path_points(operator, &operation.operands, state.ctm);
                if !points.is_empty() {
                    let (min_x, max_x) = points.iter().fold((f32::MAX, f32::MIN), |(min, max), (x, _)| {
                        (min.min(*x), max.max(*x))
                    });
                    let (min_y, max_y) = points.iter().fold((f32::MAX, f32::MIN), |(min, max), (_, y)| {
                        (min.min(*y), max.max(*y))
                    });
                    merge_bbox(
                        &mut path_bbox,
                        PdfRect::new(min_x, min_y, max_x - min_x, max_y - min_y),
                    );
                }
                path_ops.push(operation);
            }
            "S" | "s" | "f" | "F" | "f*" | "B" | "B*" | "b" | "b*" | "n" => {
                let intersects = path_bbox
                    .map(|bbox| regions.iter().any(|region| bbox.intersects(region)))
                    .unwrap_or(false);
                if !intersects {
                    kept.append(&mut path_ops);
                    kept.push(operation);
                } else {
                    path_ops.clear();
                }
                path_bbox = None;
            }
            "Do" => {
                let name = operation.operands.first().and_then(|object| match object {
                    Object::Name(name) => Some(String::from_utf8_lossy(name).into_owned()),
                    _ => None,
                });
                let drop = if let Some(name) = name {
                    xobject_intersects(doc, &resources, &name, state.ctm, regions)
                } else {
                    false
                };
                if !drop {
                    kept.push(operation);
                }
            }
            _ => {
                if !path_ops.is_empty() {
                    kept.append(&mut path_ops);
                    path_bbox = None;
                }
                kept.push(operation);
            }
        }
    }
    if !path_ops.is_empty() {
        kept.append(&mut path_ops);
    }

    // Paint opaque masks over the redacted regions.
    let (r, g, b) = mask_color.unwrap_or((1.0, 1.0, 1.0));
    for region in regions {
        kept.push(Operation::new(
            "rg",
            vec![r.into(), g.into(), b.into()],
        ));
        kept.push(Operation::new(
            "re",
            vec![
                region.x.into(),
                region.y.into(),
                region.width.into(),
                region.height.into(),
            ],
        ));
        kept.push(Operation::new("f", vec![]));
    }

    let encoded = Content { operations: kept }.encode()?;
    let stream_id = doc.add_object(Stream::new(Dictionary::new(), encoded));
    let page = crate::core::page::page_dict_mut(doc, page_id)?;
    page.set("Contents", Object::Reference(stream_id));
    Ok(())
}

fn text_bytes_intersects(
    bytes: &[u8],
    font_size: f32,
    tm: [f32; 6],
    ctm: [f32; 6],
    regions: &[PdfRect],
) -> bool {
    if bytes.is_empty() {
        return false;
    }
    // Estimate the advance width conservatively (wide enough to catch all glyphs).
    let mut width = 0.0f32;
    let mut index = 0usize;
    while index < bytes.len() {
        let byte = bytes[index];
        if byte >= 0x80 {
            // Two-byte CID (Identity-H) or multi-byte text: assume full em width and
            // advance conservatively by consuming one extra byte for paired CIDs.
            width += font_size;
            if index + 1 < bytes.len() && bytes[index + 1] < 0x80 {
                index += 1;
            }
        } else {
            width += font_size * 0.62;
        }
        index += 1;
    }
    let combined = matrix_multiply(tm, ctm);
    // Glyph box in text space: from baseline slightly below to ascender above.
    let start = transform_point(combined, 0.0, -font_size * 0.25);
    let end = transform_point(combined, width.max(font_size * 0.6), font_size * 0.95);
    let bbox = PdfRect::new(
        start.0.min(end.0),
        start.1.min(end.1),
        (end.0 - start.0).abs(),
        (end.1 - start.1).abs(),
    );
    regions.iter().any(|region| bbox.intersects(region))
}

fn xobject_intersects(
    doc: &Document,
    resources: &Dictionary,
    name: &str,
    ctm: [f32; 6],
    regions: &[PdfRect],
) -> bool {
    let Ok(xobjects) = resources
        .get(b"XObject")
        .and_then(|object| object.as_dict())
    else {
        return false;
    };
    let Ok(entry) = xobjects.get(name.as_bytes()) else {
        return false;
    };
    let resolved = match entry {
        Object::Reference(id) => doc.get_object(*id).ok(),
        other => Some(other),
    };
    let Some(resolved) = resolved else {
        return false;
    };
    // Images occupy the unit square; Forms carry their own /BBox.
    let bbox = match resolved {
        Object::Stream(stream) => stream
            .dict
            .get(b"BBox")
            .ok()
            .and_then(|object| array_to_rect(object)),
        Object::Dictionary(dict) => dict
            .get(b"BBox")
            .ok()
            .and_then(|object| array_to_rect(object)),
        _ => None,
    }
    .unwrap_or_else(|| PdfRect::new(0.0, 0.0, 1.0, 1.0));
    let device = transformed_bbox(ctm, bbox.x, bbox.y, bbox.width, bbox.height);
    regions.iter().any(|region| device.intersects(region))
}
