//! Incremental updates: append a new revision to the original PDF bytes while
//! keeping every previous byte intact (so existing signatures stay valid).

use lopdf::{Document, IncrementalDocument, ObjectId};

use crate::PdfResult;

/// Build a PDF consisting of the original bytes plus an appended incremental
/// update containing every object that differs from `edited`'s base revision.
pub fn incremental_bytes(original: &[u8], edited: &Document) -> PdfResult<Vec<u8>> {
    let previous = Document::load_from(original)?;
    let mut incremental = IncrementalDocument::create_from(original.to_vec(), previous);

    let changed_ids: Vec<ObjectId> = edited
        .objects
        .iter()
        .filter_map(|(id, object)| {
            let changed = match incremental.get_prev_documents().get_object(*id) {
                Ok(previous_object) => previous_object != object,
                Err(_) => true,
            };
            changed.then_some(*id)
        })
        .collect();
    for id in changed_ids {
        if let Some(object) = edited.objects.get(&id) {
            incremental.new_document.objects.insert(id, object.clone());
        }
    }

    for key in [b"Root".as_slice(), b"Info".as_slice(), b"ID".as_slice()] {
        if let Ok(value) = edited.trailer.get(key) {
            incremental.new_document.trailer.set(key.to_vec(), value.clone());
        }
    }
    incremental.new_document.version = edited.version.clone();
    incremental.new_document.max_id = incremental.new_document.max_id.max(edited.max_id);

    let mut output = Vec::new();
    incremental.save_to(&mut output)?;
    Ok(output)
}
