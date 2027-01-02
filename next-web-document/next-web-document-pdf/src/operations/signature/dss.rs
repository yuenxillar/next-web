//! PAdES Document Security Store (`/DSS`): embed certificates, CRLs and OCSP
//! responses (PAdES-B-LT/LTA validation data).
//!
//! DSS entries are added as an incremental update after signing so existing
//! signatures remain valid.

use lopdf::{Dictionary, Document, Object, Stream};

use super::hash::DigestAlgorithm;
use crate::{PdfResult, error::pdf_error::PdfError};

use super::types::DssData;

/// Remove trailing zero padding (and BER indefinite zeros) from a signature
/// `/Contents` string and return the DER bytes.
pub(crate) fn trim_der_padding(bytes: &[u8]) -> &[u8] {
    if bytes.len() > 4 && bytes[0] == 0x30 {
        let length_byte = bytes[1];
        let (header_len, content_len) = if length_byte & 0x80 == 0 {
            (2usize, length_byte as usize)
        } else {
            let count = (length_byte & 0x7F) as usize;
            if count > 0 && count <= 4 && bytes.len() >= 2 + count {
                let mut value = 0usize;
                for byte in &bytes[2..2 + count] {
                    value = (value << 8) | usize::from(*byte);
                }
                (2 + count, value)
            } else {
                (0, 0)
            }
        };
        if header_len > 0 && header_len + content_len <= bytes.len() {
            return &bytes[..header_len + content_len];
        }
    }
    let mut end = bytes.len();
    while end > 0 && bytes[end - 1] == 0 {
        end -= 1;
    }
    &bytes[..end]
}

/// SHA-1 hash of the DER signature value (the VRI key per ETSI EN 319 142).
pub(crate) fn signature_vri_hash(der: &[u8]) -> Vec<u8> {
    DigestAlgorithm::Sha1.hash(der)
}

fn object_string(object: &Object) -> Option<&[u8]> {
    match object {
        Object::String(bytes, _) => Some(bytes.as_slice()),
        _ => None,
    }
}

/// Collect VRI hashes of every signature dictionary in `doc`.
pub(crate) fn collect_signature_hashes(doc: &Document) -> Vec<Vec<u8>> {
    let mut hashes = Vec::new();
    for object in doc.objects.values() {
        let Ok(dict) = object.as_dict() else {
            continue;
        };
        let contents = dict.get(b"Contents").ok().and_then(object_string);
        let Some(contents) = contents else {
            continue;
        };
        let der = trim_der_padding(contents);
        if der.is_empty() {
            continue;
        }
        let hash = signature_vri_hash(der);
        if !hashes.iter().any(|existing| existing == &hash) {
            hashes.push(hash);
        }
    }
    hashes
}

/// Extract certificates from all CMS signatures in `doc`.
fn collect_cms_certificates(doc: &Document) -> Vec<Vec<u8>> {
    let mut certs = Vec::new();
    for object in doc.objects.values() {
        let Ok(dict) = object.as_dict() else {
            continue;
        };
        let Some(contents) = dict.get(b"Contents").ok().and_then(object_string) else {
            continue;
        };
        let der = trim_der_padding(contents);
        for cert in super::cms::extract_certificates(der) {
            if !certs.iter().any(|existing| existing == &cert) {
                certs.push(cert);
            }
        }
    }
    certs
}

fn add_stream(doc: &mut Document, bytes: &[u8]) -> lopdf::ObjectId {
    doc.add_object(Stream::new(Dictionary::new(), bytes.to_vec()))
}

/// Add a `/DSS` dictionary to `doc`'s catalog.
pub(crate) fn add_dss_to_document(
    doc: &mut Document,
    data: &DssData,
    extra_signature_hashes: &[Vec<u8>],
) -> PdfResult<()> {
    let mut certs: Vec<Vec<u8>> = data.certs.clone();
    if data.include_signature_certs {
        for cert in collect_cms_certificates(doc) {
            if !certs.iter().any(|existing| existing == &cert) {
                certs.push(cert);
            }
        }
    }
    let dedup = |list: &Vec<Vec<u8>>| -> Vec<Vec<u8>> {
        let mut out: Vec<Vec<u8>> = Vec::new();
        for item in list {
            if !out.iter().any(|existing| existing == item) {
                out.push(item.clone());
            }
        }
        out
    };
    let certs = dedup(&certs);
    let crls = dedup(&data.crls);
    let ocsps = dedup(&data.ocsp_responses);

    let cert_ids: Vec<lopdf::ObjectId> = certs.iter().map(|bytes| add_stream(doc, bytes)).collect();
    let crl_ids: Vec<lopdf::ObjectId> = crls.iter().map(|bytes| add_stream(doc, bytes)).collect();
    let ocsp_ids: Vec<lopdf::ObjectId> = ocsps.iter().map(|bytes| add_stream(doc, bytes)).collect();

    let mut dss = Dictionary::new();
    if !cert_ids.is_empty() {
        dss.set(
            "Certs",
            Object::Array(cert_ids.iter().copied().map(Object::Reference).collect()),
        );
    }
    if !crl_ids.is_empty() {
        dss.set(
            "CRLs",
            Object::Array(crl_ids.iter().copied().map(Object::Reference).collect()),
        );
    }
    if !ocsp_ids.is_empty() {
        dss.set(
            "OCSPs",
            Object::Array(ocsp_ids.iter().copied().map(Object::Reference).collect()),
        );
    }

    if data.vri {
        let mut hashes = collect_signature_hashes(doc);
        for hash in extra_signature_hashes {
            if !hashes.iter().any(|existing| existing == hash) {
                hashes.push(hash.clone());
            }
        }
        let mut vri = Dictionary::new();
        for hash in &hashes {
            let key = hex::encode_upper(hash);
            let mut entry = Dictionary::new();
            if !cert_ids.is_empty() {
                entry.set(
                    "Cert",
                    Object::Array(cert_ids.iter().copied().map(Object::Reference).collect()),
                );
            }
            if !crl_ids.is_empty() {
                entry.set(
                    "CRL",
                    Object::Array(crl_ids.iter().copied().map(Object::Reference).collect()),
                );
            }
            if !ocsp_ids.is_empty() {
                entry.set(
                    "OCSP",
                    Object::Array(ocsp_ids.iter().copied().map(Object::Reference).collect()),
                );
            }
            vri.set(key.into_bytes(), Object::Dictionary(entry));
        }
        if !vri.is_empty() {
            dss.set("VRI", Object::Dictionary(vri));
        }
    }

    let dss_id = doc.add_object(dss);
    let root_id = doc
        .trailer
        .get(b"Root")
        .and_then(|object| object.as_reference())
        .map_err(|error| PdfError::SignatureError(format!("missing catalog root: {error}")))?;
    doc.get_object_mut(root_id)
        .and_then(|object| object.as_dict_mut())
        .map_err(|error| PdfError::SignatureError(format!("invalid catalog: {error}")))?
        .set("DSS", Object::Reference(dss_id));
    Ok(())
}

/// Append a `/DSS` update incrementally on top of `signed_bytes`.
pub(crate) fn append_dss_incremental(
    signed_bytes: &[u8],
    data: &DssData,
    extra_signature_hashes: &[Vec<u8>],
) -> PdfResult<Vec<u8>> {
    let mut doc = Document::load_from(signed_bytes)?;
    add_dss_to_document(&mut doc, data, extra_signature_hashes)?;
    crate::operations::incremental::incremental_bytes(signed_bytes, &doc)
}

/// Append `/DSS` to `base` as an incremental update and return the new bytes.
pub(crate) fn append_dss_to_bytes(base: &[u8], data: &DssData) -> PdfResult<Vec<u8>> {
    append_dss_incremental(base, data, &[])
}

/// Materials found in an existing `/DSS` dictionary.
#[derive(Debug, Clone, Default)]
pub(crate) struct DssMaterials {
    pub has_dss: bool,
    pub certs: Vec<Vec<u8>>,
    pub crls: Vec<Vec<u8>>,
    pub ocsp_responses: Vec<Vec<u8>>,
    pub vri_hashes: Vec<Vec<u8>>,
}

impl DssMaterials {
    pub fn contains_vri(&self, hash: &[u8]) -> bool {
        self.vri_hashes.iter().any(|item| item == hash)
    }
}

pub(crate) fn collect_dss_materials(doc: &Document) -> DssMaterials {
    let mut materials = DssMaterials::default();
    let Some(root_id) = doc
        .trailer
        .get(b"Root")
        .ok()
        .and_then(|object| object.as_reference().ok())
    else {
        return materials;
    };
    let Ok(catalog) = doc.get_object(root_id).and_then(|object| object.as_dict()) else {
        return materials;
    };
    let Some(dss_object) = catalog.get(b"DSS").ok() else {
        return materials;
    };
    let dss_dict = match dss_object {
        Object::Reference(id) => doc
            .get_object(*id)
            .ok()
            .and_then(|object| object.as_dict().ok()),
        Object::Dictionary(dict) => Some(dict),
        _ => None,
    };
    let Some(dss) = dss_dict else {
        return materials;
    };
    materials.has_dss = true;
    let read_streams = |key: &[u8]| -> Vec<Vec<u8>> {
        let mut out = Vec::new();
        let Ok(array_object) = dss.get(key) else {
            return out;
        };
        let array = match array_object {
            Object::Array(items) => items.clone(),
            Object::Reference(id) => doc
                .get_object(*id)
                .ok()
                .and_then(|object| object.as_array().ok().cloned())
                .unwrap_or_default(),
            _ => Vec::new(),
        };
        for item in array {
            let stream = match &item {
                Object::Reference(id) => doc.get_object(*id).ok().and_then(|object| object.as_stream().ok()),
                Object::Stream(stream) => Some(stream),
                _ => None,
            };
            let Some(stream) = stream else {
                continue;
            };
            let bytes = stream
                .decompressed_content()
                .unwrap_or_else(|_| stream.content.clone());
            out.push(bytes);
        }
        out
    };
    materials.certs = read_streams(b"Certs");
    materials.crls = read_streams(b"CRLs");
    materials.ocsp_responses = read_streams(b"OCSPs");

    if let Ok(vri_object) = dss.get(b"VRI") {
        let vri = match vri_object {
            Object::Dictionary(dict) => Some(dict),
            Object::Reference(id) => doc
                .get_object(*id)
                .ok()
                .and_then(|object| object.as_dict().ok()),
            _ => None,
        };
        if let Some(vri) = vri {
            for (key, _) in vri.iter() {
                let text = String::from_utf8_lossy(key);
                if text.len() % 2 == 0 {
                    if let Ok(bytes) = hex::decode(text.as_bytes()) {
                        materials.vri_hashes.push(bytes);
                    }
                }
            }
        }
    }
    materials
}
