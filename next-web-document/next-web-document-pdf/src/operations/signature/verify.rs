//! Digital signature inspection and verification (CMS/PKCS#7 detached,
//! PAdES baseline, RFC 3161 document timestamps) — pure Rust.

use chrono::{NaiveDateTime, TimeZone, Utc};
use lopdf::{Dictionary, Document, Object};

use super::chain;
use super::cms::{self, VerifiedCms};
use super::dss::{self, DssMaterials};
use super::hash::DigestAlgorithm;
use super::oids;
use super::types::{RevocationStatus, SignatureInfo, SignatureVerifyOptions, TimestampInfo};
use crate::{PdfResult, error::pdf_error::PdfError};

/// Verify every signature dictionary found in `pdf_bytes`.
pub fn verify_signatures(pdf_bytes: &[u8]) -> PdfResult<Vec<SignatureInfo>> {
    verify_signatures_with_options(pdf_bytes, &SignatureVerifyOptions::default())
}

/// Verify signatures with trust anchors and revocation material.
pub fn verify_signatures_with_options(
    pdf_bytes: &[u8],
    options: &SignatureVerifyOptions,
) -> PdfResult<Vec<SignatureInfo>> {
    let doc = Document::load_from(pdf_bytes)?;
    let field_names = collect_signature_field_names(&doc);
    let dss = dss::collect_dss_materials(&doc);
    let has_doc_timestamp = doc.objects.values().any(|object| {
        object
            .as_dict()
            .ok()
            .and_then(|dict| dict.get(b"SubFilter").ok())
            .and_then(name_string)
            .is_some_and(|sub_filter| sub_filter == "ETSI.RFC3161")
    });

    let mut results = Vec::new();
    for (object_id, object) in &doc.objects {
        let Ok(dict) = object.as_dict() else {
            continue;
        };
        let is_sig = dict
            .get(b"Type")
            .ok()
            .and_then(name_string)
            .is_some_and(|kind| kind == "Sig" || kind == "DocTimeStamp")
            || dict
                .get(b"SubFilter")
                .ok()
                .and_then(name_string)
                .is_some()
                && dict.get(b"ByteRange").is_ok()
                && dict.get(b"Contents").is_ok();
        if !is_sig {
            continue;
        }
        results.push(verify_one(
            dict,
            *object_id,
            pdf_bytes,
            &field_names,
            &dss,
            has_doc_timestamp,
            options,
        ));
    }
    Ok(results)
}

fn verify_one(
    dict: &Dictionary,
    object_id: lopdf::ObjectId,
    pdf_bytes: &[u8],
    field_names: &std::collections::HashMap<lopdf::ObjectId, String>,
    dss: &DssMaterials,
    has_doc_timestamp: bool,
    options: &SignatureVerifyOptions,
) -> SignatureInfo {
    let sub_filter = dict
        .get(b"SubFilter")
        .ok()
        .and_then(name_string)
        .unwrap_or_default();
    let type_name = dict.get(b"Type").ok().and_then(name_string).unwrap_or_default();
    let signer_name = dict.get(b"Name").ok().and_then(pdf_text);
    let reason = dict.get(b"Reason").ok().and_then(pdf_text);
    let location = dict.get(b"Location").ok().and_then(pdf_text);
    let signing_time = dict.get(b"M").ok().and_then(pdf_text);

    let mut info = SignatureInfo {
        field_name: field_names.get(&object_id).cloned(),
        signer_name,
        reason,
        location,
        signing_time,
        sub_filter: sub_filter.clone(),
        byte_range: None,
        valid: false,
        covers_whole_document: false,
        error: None,
        signer_subject: None,
        signer_issuer: None,
        signer_serial: None,
        digest_algorithm: None,
        signature_algorithm: None,
        certificate_chain: Vec::new(),
        chain_trusted: None,
        chain_error: None,
        revocation: RevocationStatus::NotChecked,
        timestamp: None,
        pades_level: "none".to_string(),
        has_dss: dss.has_dss,
    };

    let Some(range) = dict.get(b"ByteRange").ok().and_then(parse_byte_range) else {
        info.error = Some("missing or invalid ByteRange".to_string());
        return info;
    };
    info.byte_range = Some(range);

    let Some(contents_bytes) = dict.get(b"Contents").ok().and_then(object_string) else {
        info.error = Some("missing Contents".to_string());
        return info;
    };
    let der = dss::trim_der_padding(contents_bytes);
    if der.is_empty() {
        info.error = Some("empty signature contents".to_string());
        return info;
    }
    let der = der.to_vec();

    let [start1, len1, start2, len2] = range;
    let end1 = start1 + len1;
    let end2 = start2 + len2;
    if end1 > pdf_bytes.len() || end2 > pdf_bytes.len() || start1 > end1 || start2 > end2 {
        info.error = Some("ByteRange exceeds document length".to_string());
        return info;
    }
    info.covers_whole_document = start1 == 0 && end2 == pdf_bytes.len() && len1 > 0;

    let mut payload = Vec::with_capacity(len1 + len2);
    payload.extend_from_slice(&pdf_bytes[start1..end1]);
    payload.extend_from_slice(&pdf_bytes[start2..end2]);

    let is_doc_timestamp = sub_filter == "ETSI.RFC3161" || type_name == "DocTimeStamp";
    if is_doc_timestamp {
        let timestamp = cms::verify_timestamp_token(&der, &payload);
        info.valid = timestamp.valid;
        info.error = timestamp.error.clone();
        if let Ok(cms) = cms::verify_cms(None, &der) {
            populate_from_cms(&mut info, &cms, dss, options, true);
        }
        info.timestamp = Some(TimestampInfo {
            time: timestamp.time,
            signer_subject: timestamp.signer_subject,
            valid: timestamp.valid,
            imprint_matches: timestamp.imprint_matches,
            error: timestamp.error,
        });
        info.pades_level = if has_doc_timestamp {
            "DocTimeStamp/LTA".to_string()
        } else {
            "DocTimeStamp".to_string()
        };
        return info;
    }

    match cms::verify_cms(Some(&payload), &der) {
        Ok(cms) => {
            info.valid = cms.valid;
            info.error = cms.error.clone();
            populate_from_cms(&mut info, &cms, dss, options, false);
            let is_pades = sub_filter == "ETSI.CAdES.detached";
            let mut level = if is_pades { "B-B" } else { "none" }.to_string();
            if let Some(token) = cms.timestamp_token.as_deref() {
                let timestamp = cms::verify_timestamp_token(token, &cms.signature_value);
                let valid = timestamp.valid;
                info.timestamp = Some(TimestampInfo {
                    time: timestamp.time,
                    signer_subject: timestamp.signer_subject,
                    valid,
                    imprint_matches: timestamp.imprint_matches,
                    error: timestamp.error,
                });
                if valid && is_pades {
                    level = "B-T".to_string();
                }
            }
            if is_pades && dss.has_dss {
                let vri_hash = dss::signature_vri_hash(&der);
                let has_material = dss.contains_vri(&vri_hash)
                    || !dss.certs.is_empty()
                    || !dss.crls.is_empty()
                    || !dss.ocsp_responses.is_empty();
                if has_material {
                    level = "B-LT".to_string();
                    if has_doc_timestamp {
                        level = "B-LTA".to_string();
                    }
                }
            }
            info.pades_level = level;
            if let Some(timestamp) = &info.timestamp {
                if timestamp.valid && (info.signing_time.is_none() || info.signing_time.as_deref() == Some("")) {
                    info.signing_time = timestamp.time.clone();
                }
            }
        }
        Err(error) => {
            info.error = Some(error);
        }
    }
    info
}

fn populate_from_cms(
    info: &mut SignatureInfo,
    cms: &VerifiedCms,
    dss: &DssMaterials,
    options: &SignatureVerifyOptions,
    is_doc_timestamp: bool,
) {
    info.digest_algorithm = cms.digest_algorithm.map(|alg| alg.name().to_string());
    info.signature_algorithm = Some(describe_signature_algorithm(
        &cms.signature_algorithm_oid,
        cms.digest_algorithm,
    ));
    if info.signing_time.is_none() {
        info.signing_time = cms.signing_time.clone();
    }

    let Some(signer_cert) = cms.signer_cert.as_deref() else {
        return;
    };
    if let Some(cert_info) = chain::certificate_info(signer_cert) {
        info.signer_subject = Some(cert_info.subject.clone());
        info.signer_issuer = Some(cert_info.issuer.clone());
        info.signer_serial = Some(cert_info.serial.clone());
    }

    let check_time = verification_time(info, cms);
    let mut extra_certs = cms.certificates.clone();
    for cert in &dss.certs {
        if !extra_certs.iter().any(|existing| existing == cert) {
            extra_certs.push(cert.clone());
        }
    }
    let chain_result = chain::verify_chain(
        signer_cert,
        &extra_certs,
        &options.trusted_certs,
        check_time,
    );
    info.certificate_chain = chain_result.summaries;
    info.chain_trusted = chain_result.trusted;
    info.chain_error = chain_result.error;

    if options.check_revocation {
        let issuer_der = chain_result.chain.get(1).cloned();
        if let Some(issuer_der) = issuer_der {
            let mut crls = dss.crls.clone();
            crls.extend(options.crls.iter().cloned());
            let mut ocsp = dss.ocsp_responses.clone();
            ocsp.extend(options.ocsp_responses.iter().cloned());

            if options.online {
                fetch_revocation_online(signer_cert, &issuer_der, &mut crls, &mut ocsp, options);
            }

            let mut status = chain::check_ocsp_status(signer_cert, &issuer_der, &ocsp, check_time)
                .or_else(|| chain::check_crl_status(signer_cert, &issuer_der, &crls, check_time));
            if status.is_none() {
                status = Some(RevocationStatus::Unknown);
            }
            info.revocation = status.unwrap_or(RevocationStatus::NotChecked);
        } else {
            info.revocation = RevocationStatus::Unknown;
        }
    }

    if is_doc_timestamp {
        info.valid = cms.valid && cms.message_digest_matches.unwrap_or(true);
    }
}

fn verification_time(info: &SignatureInfo, cms: &VerifiedCms) -> i64 {
    if let Some(timestamp) = cms
        .timestamp_token
        .as_deref()
        .and_then(|token| cms::verify_timestamp_token(token, &cms.signature_value).time)
    {
        if let Some(seconds) = parse_iso_time(&timestamp) {
            return seconds;
        }
    }
    if let Some(time) = cms.signing_time.as_deref().and_then(parse_iso_time) {
        return time;
    }
    if let Some(time) = info.signing_time.as_deref().and_then(parse_pdf_date) {
        return time;
    }
    Utc::now().timestamp()
}

fn fetch_revocation_online(
    cert_der: &[u8],
    issuer_der: &[u8],
    crls: &mut Vec<Vec<u8>>,
    ocsp: &mut Vec<Vec<u8>>,
    options: &SignatureVerifyOptions,
) {
    if chain::check_ocsp_status(cert_der, issuer_der, ocsp, Utc::now().timestamp()).is_some()
        || chain::check_crl_status(cert_der, issuer_der, crls, Utc::now().timestamp()).is_some()
    {
        return;
    }
    for url in chain::crl_urls(cert_der) {
        if let Ok(bytes) = super::net::http_get(&url, options.timeout_secs) {
            let der = if bytes.starts_with(&[0x30]) {
                bytes
            } else {
                // PEM armored CRL
                super::keys::parse_pem_blocks(&bytes)
                    .ok()
                    .and_then(|blocks| {
                        blocks
                            .into_iter()
                            .find(|(label, _)| label.contains("CRL"))
                            .map(|(_, der)| der)
                    })
                    .unwrap_or_default()
            };
            if !der.is_empty() {
                crls.push(der);
                break;
            }
        }
    }
    for url in chain::ocsp_urls(cert_der) {
        if let Some(request) = build_ocsp_request(cert_der, issuer_der) {
            if let Ok(response) = super::net::http_post(
                &url,
                "application/ocsp-request",
                &request,
                options.timeout_secs,
            ) {
                ocsp.push(response);
                break;
            }
        }
    }
}

fn build_ocsp_request(cert_der: &[u8], issuer_der: &[u8]) -> Option<Vec<u8>> {
    use x509_parser::prelude::*;
    let (_, cert) = parse_x509_certificate(cert_der).ok()?;
    let (_, issuer) = parse_x509_certificate(issuer_der).ok()?;
    let hash = DigestAlgorithm::Sha1;
    let cert_id = super::asn1::sequence(&[
        super::asn1::sequence(&[
            super::asn1::oid(hash.oid_content()),
            super::asn1::null(),
        ]),
        super::asn1::octet_string(&hash.hash(issuer.tbs_certificate.subject.as_raw())),
        super::asn1::octet_string(&hash.hash(
            issuer.public_key().subject_public_key.data.as_ref(),
        )),
        super::asn1::integer_positive(super::asn1::integer_magnitude(
            cert.tbs_certificate.raw_serial(),
        )),
    ]);
    let request = super::asn1::sequence(&[cert_id]);
    let tbs_request = super::asn1::sequence(&[super::asn1::integer_u64(0), request]);
    let ocsp_request = super::asn1::sequence(&[
        super::asn1::oid(oids::OID_OCSP_REQUEST),
        super::asn1::explicit(0, &tbs_request),
    ]);
    Some(ocsp_request)
}

fn describe_signature_algorithm(oid: &[u8], digest: Option<DigestAlgorithm>) -> String {
    let digest_name = digest.map(|alg| alg.name()).unwrap_or("unknown digest");
    if oid == oids::OID_RSA_ENCRYPTION
        || oid == oids::OID_SHA1_WITH_RSA
        || oid == oids::OID_SHA256_WITH_RSA
        || oid == oids::OID_SHA384_WITH_RSA
        || oid == oids::OID_SHA512_WITH_RSA
    {
        format!("RSA PKCS#1 v1.5 ({digest_name})")
    } else if oid == oids::OID_ECDSA_WITH_SHA256 || oid == oids::OID_ECDSA_WITH_SHA384 {
        format!("ECDSA ({digest_name})")
    } else {
        super::asn1::oid_to_string(oid)
    }
}

fn collect_signature_field_names(doc: &Document) -> std::collections::HashMap<lopdf::ObjectId, String> {
    let mut names = std::collections::HashMap::new();
    for (_, page_id) in doc.get_pages() {
        let Ok(page) = doc.get_object(page_id).and_then(|object| object.as_dict()) else {
            continue;
        };
        let Some(annots) = page
            .get(b"Annots")
            .ok()
            .and_then(|object| resolve(doc, object))
            .and_then(|object| object.as_array().ok())
        else {
            continue;
        };
        for annot in annots {
            let Some(annot_obj) = resolve(doc, annot) else {
                continue;
            };
            let Ok(annot_dict) = annot_obj.as_dict() else {
                continue;
            };
            let value_id = annot_dict
                .get(b"V")
                .ok()
                .and_then(|object| object.as_reference().ok());
            if let Some(value_id) = value_id {
                if let Some(name) = annot_dict.get(b"T").ok().and_then(pdf_text) {
                    names.insert(value_id, name);
                }
            }
        }
    }
    names
}

fn resolve<'a>(doc: &'a Document, object: &'a Object) -> Option<&'a Object> {
    match object {
        Object::Reference(id) => doc.get_object(*id).ok(),
        other => Some(other),
    }
}

fn name_string(object: &Object) -> Option<String> {
    match object {
        Object::Name(bytes) => Some(String::from_utf8_lossy(bytes).into_owned()),
        _ => None,
    }
}

fn object_string(object: &Object) -> Option<&[u8]> {
    match object {
        Object::String(bytes, _) => Some(bytes.as_slice()),
        _ => None,
    }
}

fn parse_byte_range(object: &Object) -> Option<[usize; 4]> {
    match object {
        Object::String(bytes, _) => {
            let text = String::from_utf8_lossy(bytes);
            let numbers: Vec<usize> = text
                .split(|ch: char| !ch.is_ascii_digit())
                .filter(|part| !part.is_empty())
                .filter_map(|part| part.parse::<usize>().ok())
                .collect();
            if numbers.len() >= 4 {
                Some([numbers[0], numbers[1], numbers[2], numbers[3]])
            } else {
                None
            }
        }
        Object::Array(items) => {
            let numbers: Vec<usize> = items
                .iter()
                .filter_map(|item| match item {
                    Object::Integer(value) => Some(*value as usize),
                    Object::Real(value) => Some(*value as usize),
                    _ => None,
                })
                .collect();
            if numbers.len() >= 4 {
                Some([numbers[0], numbers[1], numbers[2], numbers[3]])
            } else {
                None
            }
        }
        _ => None,
    }
}

fn parse_iso_time(text: &str) -> Option<i64> {
    let text = text.trim().trim_end_matches('Z');
    NaiveDateTime::parse_from_str(text, "%Y-%m-%dT%H:%M:%S")
        .ok()
        .map(|naive| Utc.from_utc_datetime(&naive).timestamp())
}

fn parse_pdf_date(text: &str) -> Option<i64> {
    let text = text.trim();
    let digits: String = text
        .trim_start_matches("D:")
        .chars()
        .take_while(|ch| ch.is_ascii_digit())
        .collect();
    if digits.len() < 14 {
        return None;
    }
    let year = digits[0..4].parse::<i32>().ok()?;
    let month = digits[4..6].parse::<u32>().ok()?;
    let day = digits[6..8].parse::<u32>().ok()?;
    let hour = digits[8..10].parse::<u32>().ok()?;
    let minute = digits[10..12].parse::<u32>().ok()?;
    let second = digits[12..14].parse::<u32>().ok()?;
    Utc.with_ymd_and_hms(year, month, day, hour, minute, second)
        .single()
        .map(|time| time.timestamp())
}

fn pdf_text(object: &Object) -> Option<String> {
    match object {
        Object::String(bytes, _) => {
            if bytes.len() >= 2 && bytes.len() % 2 == 0 && bytes[0] == 0xFE && bytes[1] == 0xFF {
                let units: Vec<u16> = bytes[2..]
                    .chunks_exact(2)
                    .map(|chunk| u16::from_be_bytes([chunk[0], chunk[1]]))
                    .collect();
                return Some(String::from_utf16_lossy(&units));
            }
            Some(String::from_utf8_lossy(bytes).into_owned())
        }
        _ => None,
    }
}

#[allow(dead_code)]
fn ensure_error(error: lopdf::Error) -> PdfError {
    PdfError::from(error)
}
