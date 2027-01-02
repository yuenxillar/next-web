use lopdf::content::{Content, Operation};
use lopdf::{Dictionary, Document, Object, ObjectId, Stream};

use crate::{PdfResult, error::pdf_error::PdfError};

/// Register a resource under `kind` (for example `Font`, `XObject`, `ExtGState`).
pub fn register_resource(resources: &mut Dictionary, kind: &str, name: &str, value: Object) {
    if let Ok(sub_dict) = resources
        .get_mut(kind.as_bytes())
        .and_then(|obj| obj.as_dict_mut())
    {
        sub_dict.set(name, value);
    } else {
        let mut sub_dict = Dictionary::new();
        sub_dict.set(name, value);
        resources.set(kind, sub_dict);
    }
}

/// Generate a resource name that does not collide with existing entries of `kind`.
///
/// The returned name starts with `prefix`; when `prefix` is already taken, a numeric
/// suffix is appended until an unused name is found. This keeps repeated operations
/// (multiple watermarks, signatures, ...) from overwriting each other's resources.
pub fn unique_resource_name(resources: &Dictionary, kind: &str, prefix: &str) -> String {
    let existing = resources
        .get(kind.as_bytes())
        .ok()
        .and_then(|obj| obj.as_dict().ok());

    let is_taken = |candidate: &str| {
        existing
            .map(|dict| dict.has(candidate.as_bytes()))
            .unwrap_or(false)
    };

    if !is_taken(prefix) {
        return prefix.to_string();
    }

    let mut index = 1usize;
    loop {
        let candidate = format!("{prefix}{index}");
        if !is_taken(&candidate) {
            return candidate;
        }
        index += 1;
    }
}

/// Add an `ExtGState` object applying `alpha` to both fill and stroke.
pub fn add_extgstate_opacity(doc: &mut Document, alpha: f32) -> ObjectId {
    let mut dict = Dictionary::new();
    dict.set("Type", Object::Name(b"ExtGState".to_vec()));
    dict.set("ca", Object::Real(alpha));
    dict.set("CA", Object::Real(alpha));
    doc.add_object(Object::Dictionary(dict))
}

/// Append a standalone content stream with `operations` to the `Contents` of `page_id`.
pub fn append_operations(
    doc: &mut Document,
    page_id: ObjectId,
    operations: Vec<Operation>,
) -> PdfResult<()> {
    let stream_id = doc.add_object(Stream::new(
        Dictionary::new(),
        Content { operations }.encode()?,
    ));

    append_stream_reference(doc, page_id, stream_id)
}

/// Append an existing stream object to the `Contents` array of `page_id`.
pub fn append_stream_reference(
    doc: &mut Document,
    page_id: ObjectId,
    stream_id: ObjectId,
) -> PdfResult<()> {
    let page = doc
        .get_object_mut(page_id)
        .and_then(|obj| obj.as_dict_mut())
        .map_err(|error| {
            PdfError::AnalysisError(format!("failed to access page {page_id:?}: {error}"))
        })?;

    match page.get_mut(b"Contents") {
        Ok(Object::Reference(existing)) => {
            let existing = *existing;
            page.set(
                "Contents",
                Object::Array(vec![
                    Object::Reference(existing),
                    Object::Reference(stream_id),
                ]),
            );
        }
        Ok(Object::Array(items)) => items.push(Object::Reference(stream_id)),
        _ => page.set("Contents", Object::Reference(stream_id)),
    }

    Ok(())
}
