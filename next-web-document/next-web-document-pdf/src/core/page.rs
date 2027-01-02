use lopdf::content::Operation;
use lopdf::{Dictionary, Document, Object, ObjectId};

use crate::{
    PdfResult,
    core::content::append_operations,
    error::pdf_error::PdfError,
};

/// Page box dimensions extracted from the inherited `/MediaBox` entry.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MediaBox {
    pub width: f64,
    pub height: f64,
}

impl MediaBox {
    pub fn new(width: f64, height: f64) -> Self {
        Self { width, height }
    }
}

/// Ordered list of `(page number, object id)` pairs.
pub fn page_ids(doc: &Document) -> Vec<(u32, ObjectId)> {
    doc.get_pages().into_iter().collect()
}

/// Borrow a page dictionary.
pub fn page_dict(doc: &Document, page_id: ObjectId) -> PdfResult<&Dictionary> {
    doc.get_object(page_id)
        .and_then(|obj| obj.as_dict())
        .map_err(|error| {
            PdfError::AnalysisError(format!(
                "failed to get page dictionary {page_id:?}: {error}"
            ))
        })
}

/// Borrow a page dictionary mutably.
pub fn page_dict_mut(doc: &mut Document, page_id: ObjectId) -> PdfResult<&mut Dictionary> {
    doc.get_object_mut(page_id)
        .and_then(|obj| obj.as_dict_mut())
        .map_err(|error| {
            PdfError::AnalysisError(format!(
                "failed to get page dictionary {page_id:?}: {error}"
            ))
        })
}

/// Resolve `key` on `page` following the `Parent` chain, dereferencing references.
///
/// The lookup order is: the page dictionary itself, then each ancestor in turn.
/// The returned object is always owned and fully dereferenced one level (which is
/// what PDF page attributes such as `/Resources` or `/MediaBox` require).
pub fn resolve_inherited(doc: &Document, page: &Dictionary, key: &[u8]) -> PdfResult<Option<Object>> {
    let mut current = page.clone();

    for _ in 0..64 {
        if let Ok(object) = current.get(key) {
            return dereference(doc, object).map(Some);
        }

        let parent_id = match current.get(b"Parent") {
            Ok(Object::Reference(id)) => *id,
            Ok(other) => match other.as_reference() {
                Ok(id) => id,
                Err(_) => break,
            },
            Err(_) => break,
        };

        let parent = doc
            .get_object(parent_id)
            .and_then(|obj| obj.as_dict())
            .map_err(|error| {
                PdfError::AnalysisError(format!(
                    "failed to read page parent node {parent_id:?}: {error}"
                ))
            })?;
        current = parent.clone();
    }

    Ok(None)
}

fn dereference(doc: &Document, object: &Object) -> PdfResult<Object> {
    match object {
        Object::Reference(id) => doc
            .get_object(*id)
            .map(|obj| obj.clone())
            .map_err(Into::into),
        other => Ok(other.clone()),
    }
}

/// Decode and concatenate all content streams of a page.
pub fn page_content_bytes(doc: &Document, page_id: ObjectId) -> PdfResult<Vec<u8>> {
    let page = page_dict(doc, page_id)?;
    let contents = match page.get(b"Contents") {
        Ok(object) => object,
        Err(_) => return Ok(Vec::new()),
    };
    let mut output = Vec::new();

    let append_stream = |object: &Object, output: &mut Vec<u8>| -> PdfResult<()> {
        let stream_obj = match object {
            Object::Reference(id) => doc.get_object(*id)?,
            other => other,
        };
        let stream = stream_obj.as_stream().map_err(|error| {
            PdfError::AnalysisError(format!("page content is not a stream: {error}"))
        })?;
        let bytes = stream.decompressed_content().or_else(|_| {
            // If decompression fails (e.g. unsupported filter), fall back to raw bytes.
            Ok::<Vec<u8>, lopdf::Error>(stream.content.clone())
        })?;
        output.extend_from_slice(&bytes);
        output.push(b'\n');
        Ok(())
    };

    match contents {
        Object::Array(items) => {
            for item in items {
                append_stream(item, &mut output)?;
            }
        }
        other => append_stream(other, &mut output)?,
    }
    Ok(output)
}

/// Read numeric value of a PDF object (`Integer` or `Real`).
pub fn object_to_f64(object: &Object) -> Option<f64> {
    match object {
        Object::Integer(value) => Some(*value as f64),
        Object::Real(value) => Some(f64::from(*value)),
        _ => None,
    }
}

/// Resolve and return the inherited `/MediaBox` of a page.
pub fn page_media_box(doc: &Document, page_id: ObjectId) -> PdfResult<MediaBox> {
    let page = page_dict(doc, page_id)?;
    let media_box = resolve_inherited(doc, page, b"MediaBox")?
        .ok_or_else(|| PdfError::AnalysisError("missing MediaBox".to_string()))?;
    let media_box = match media_box {
        Object::Reference(id) => doc.get_object(id)?.clone(),
        other => other,
    };
    let array = media_box.as_array().map_err(|error| {
        PdfError::AnalysisError(format!("MediaBox is not an array: {error}"))
    })?;

    if array.len() < 4 {
        return Err(PdfError::AnalysisError(
            "MediaBox must contain four entries".to_string(),
        ));
    }

    let width = object_to_f64(&array[2]).unwrap_or(595.0)
        - object_to_f64(&array[0]).unwrap_or(0.0);
    let height = object_to_f64(&array[3]).unwrap_or(842.0)
        - object_to_f64(&array[1]).unwrap_or(0.0);
    Ok(MediaBox::new(width.max(1.0), height.max(1.0)))
}

/// Read the page `/Resources` dictionary, resolving inheritance.
pub fn page_resources(doc: &Document, page_id: ObjectId) -> PdfResult<Dictionary> {
    let page = page_dict(doc, page_id)?;
    match resolve_inherited(doc, page, b"Resources")? {
        Some(Object::Dictionary(dict)) => Ok(dict),
        Some(other) => other
            .as_dict()
            .cloned()
            .map_err(|error| {
                PdfError::AnalysisError(format!("Resources is not a dictionary: {error}"))
            }),
        None => Ok(Dictionary::new()),
    }
}

/// Replace the page `/Resources` dictionary with an owned copy.
pub fn set_page_resources(
    doc: &mut Document,
    page_id: ObjectId,
    resources: Dictionary,
) -> PdfResult<()> {
    let page = page_dict_mut(doc, page_id)?;
    page.set("Resources", Object::Dictionary(resources));
    Ok(())
}

/// Read, mutate and store back the page `/Resources` dictionary.
///
/// This resolves inherited resources and writes an owned copy back onto the page,
/// so callers can freely register new entries without affecting other pages.
pub fn update_page_resources<R>(
    doc: &mut Document,
    page_id: ObjectId,
    update: impl FnOnce(&mut Dictionary) -> R,
) -> PdfResult<R> {
    let mut resources = page_resources(doc, page_id)?;
    let output = update(&mut resources);
    set_page_resources(doc, page_id, resources)?;
    Ok(output)
}

/// Append operations to a page's content stream.
pub fn append_content_stream(
    doc: &mut Document,
    page_id: ObjectId,
    operations: Vec<Operation>,
) -> PdfResult<()> {
    append_operations(doc, page_id, operations)
}
