//! PAdES-LTA document timestamps (`/Type /DocTimeStamp`,
//! `/SubFilter /ETSI.RFC3161`) appended as incremental updates.

use lopdf::{Dictionary, Document, Object};

use super::digital::{
    SignedPdf, BYTE_RANGE_PLACEHOLDER, find_marker_range, overwrite_marker,
};
use super::{cms, hash::DigestAlgorithm, net};
use crate::{PdfResult, error::pdf_error::PdfError};

const TIMESTAMP_RESERVE_BYTES: usize = 16_384;

/// Append an RFC 3161 document timestamp to `base_pdf` as an incremental
/// update. Existing bytes (and signatures) are preserved.
pub(crate) fn add_document_timestamp(
    base_pdf: &[u8],
    tsa_url: &str,
    timeout_secs: u64,
) -> PdfResult<SignedPdf> {
    let mut doc = Document::load_from(base_pdf)?;
    add_timestamp_object(&mut doc)?;
    let mut bytes = crate::operations::incremental::incremental_bytes(base_pdf, &doc)?;

    let contents_marker = format!("<{}>", "00".repeat(TIMESTAMP_RESERVE_BYTES));
    let contents_range = find_marker_range(&bytes, &contents_marker)
        .ok_or_else(|| PdfError::SignatureError("timestamp placeholder not found".to_string()))?;
    let byte_range_pos = find_marker_range(&bytes, BYTE_RANGE_PLACEHOLDER)
        .ok_or_else(|| PdfError::SignatureError("byte range placeholder not found".to_string()))?;

    let byte_range = [
        0usize,
        contents_range.start,
        contents_range.end,
        bytes.len().saturating_sub(contents_range.end),
    ];
    let byte_range_string = format!(
        "[{:010} {:010} {:010} {:010}]",
        byte_range[0], byte_range[1], byte_range[2], byte_range[3]
    );
    overwrite_marker(
        &mut bytes,
        byte_range_pos.start,
        BYTE_RANGE_PLACEHOLDER.len(),
        &byte_range_string,
    );

    let payload = [&bytes[..contents_range.start], &bytes[contents_range.end..]].concat();
    let digest = DigestAlgorithm::Sha256.hash(&payload);
    let request = cms::build_timestamp_request(DigestAlgorithm::Sha256, &digest);
    let response = net::http_post(tsa_url, "application/timestamp-query", &request, timeout_secs)?;
    let token = cms::parse_timestamp_response(&response)?;
    let verification = cms::verify_timestamp_token(&token, &payload);
    if !verification.valid {
        return Err(PdfError::SignatureError(format!(
            "TSA returned an invalid document timestamp: {}",
            verification.error.unwrap_or_else(|| "unknown error".to_string())
        )));
    }

    let token_hex = hex::encode(&token);
    let max_hex_len = TIMESTAMP_RESERVE_BYTES * 2;
    if token_hex.len() > max_hex_len {
        return Err(PdfError::SignatureError(format!(
            "timestamp token exceeds reserved size: {} > {}",
            token_hex.len(),
            max_hex_len
        )));
    }
    let padded_hex = format!("{token_hex:0<max_hex_len$}");
    overwrite_marker(
        &mut bytes,
        contents_range.start + 1,
        max_hex_len,
        &padded_hex,
    );
    Ok(SignedPdf::new(bytes))
}

fn add_timestamp_object(doc: &mut Document) -> PdfResult<()> {
    let byte_range_placeholder = BYTE_RANGE_PLACEHOLDER.as_bytes().to_vec();
    let contents = vec![0u8; TIMESTAMP_RESERVE_BYTES];
    let stamp_id = doc.new_object_id();
    let stamp = Dictionary::from_iter(vec![
        ("Type", "DocTimeStamp".into()),
        ("Filter", "Adobe.PPKLite".into()),
        ("SubFilter", "ETSI.RFC3161".into()),
        (
            "ByteRange",
            Object::String(byte_range_placeholder, lopdf::StringFormat::Literal),
        ),
        (
            "Contents",
            Object::String(contents, lopdf::StringFormat::Hexadecimal),
        ),
    ]);
    doc.objects.insert(stamp_id, Object::Dictionary(stamp));

    let root_id = doc
        .trailer
        .get(b"Root")
        .and_then(|object| object.as_reference())
        .map_err(|error| PdfError::SignatureError(format!("missing catalog root: {error}")))?;
    let existing = doc
        .get_object(root_id)
        .ok()
        .and_then(|object| object.as_dict().ok())
        .and_then(|catalog| catalog.get(b"AcroForm").ok())
        .and_then(|object| object.as_reference().ok());
    let acro_form_id = if let Some(id) = existing {
        id
    } else {
        let id = doc.add_object(Dictionary::from_iter(vec![
            ("SigFlags", 3.into()),
            ("Fields", Object::Array(Vec::new())),
        ]));
        doc.get_object_mut(root_id)
            .and_then(|object| object.as_dict_mut())
            .map_err(|error| PdfError::SignatureError(format!("invalid catalog: {error}")))?
            .set("AcroForm", Object::Reference(id));
        id
    };
    let acro_form = doc
        .get_object_mut(acro_form_id)
        .and_then(|object| object.as_dict_mut())
        .map_err(|error| PdfError::SignatureError(format!("invalid AcroForm: {error}")))?;
    acro_form.set("SigFlags", 3);
    match acro_form.get_mut(b"Fields") {
        Ok(Object::Array(fields)) => fields.push(Object::Reference(stamp_id)),
        _ => acro_form.set("Fields", Object::Array(vec![Object::Reference(stamp_id)])),
    }
    Ok(())
}
