//! CMS (PKCS#7) `SignedData` construction and verification, plus RFC 3161
//! timestamp request/response handling. Pure Rust.

use chrono::{DateTime, Utc};
use x509_parser::prelude::*;

use super::hash::DigestAlgorithm;
use super::keys::{LoadedCredential, PrivateKey};
use super::{asn1, oids};
use crate::{PdfResult, error::pdf_error::PdfError};

fn digest_algorithm_identifier(digest: DigestAlgorithm) -> Vec<u8> {
    asn1::algorithm_identifier(digest.oid_content(), Some(asn1::null()))
}

fn signature_algorithm_identifier(key: &PrivateKey, digest: DigestAlgorithm) -> Vec<u8> {
    let parameters = match key {
        PrivateKey::Rsa(_) => Some(asn1::null()),
        PrivateKey::EcdsaP256(_) => None,
    };
    asn1::algorithm_identifier(key.signature_algorithm_oid(digest), parameters)
}

fn attribute(oid_content: &[u8], values: Vec<Vec<u8>>) -> Vec<u8> {
    asn1::sequence(&[asn1::oid(oid_content), asn1::set(&values)])
}

/// A signed CMS structure whose signature is already computed; `finish` wraps
/// it with an optional RFC 3161 timestamp token in the unsigned attributes.
pub(crate) struct CmsBuilder {
    digest_algorithm: DigestAlgorithm,
    signature: Vec<u8>,
    signature_algorithm_identifier: Vec<u8>,
    issuer_der: Vec<u8>,
    serial: Vec<u8>,
    signed_attrs_implicit: Vec<u8>,
    certificates: Vec<Vec<u8>>,
}

impl CmsBuilder {
    pub fn new(
        payload: &[u8],
        credential: &LoadedCredential,
        pades: bool,
        signing_time: DateTime<Utc>,
        digest_algorithm: DigestAlgorithm,
    ) -> PdfResult<Self> {
        let signer_cert_der = credential.signer_cert().to_vec();
        let (_, signer_cert) = parse_x509_certificate(&signer_cert_der)
            .map_err(|error| PdfError::SignatureError(format!("invalid signer certificate: {error}")))?;
        let issuer_der = signer_cert.tbs_certificate.issuer.as_raw().to_vec();
        let serial = asn1::integer_positive(asn1::integer_magnitude(
            signer_cert.tbs_certificate.raw_serial(),
        ));

        let payload_digest = digest_algorithm.hash(payload);
        let mut attributes = vec![
            attribute(oids::OID_CONTENT_TYPE, vec![asn1::oid(oids::OID_DATA)]),
            attribute(
                oids::OID_SIGNING_TIME,
                vec![asn1::utc_time(signing_time)],
            ),
            attribute(
                oids::OID_MESSAGE_DIGEST,
                vec![asn1::octet_string(&payload_digest)],
            ),
        ];
        if pades {
            let cert_hash = DigestAlgorithm::Sha256.hash(&signer_cert_der);
            let ess_cert_id = asn1::sequence(&[asn1::octet_string(&cert_hash)]);
            let certs = asn1::sequence(&[ess_cert_id]);
            let signing_certificate_v2 = asn1::sequence(&[certs]);
            attributes.push(attribute(
                oids::OID_SIGNING_CERTIFICATE_V2,
                vec![signing_certificate_v2],
            ));
        }

        let signed_attrs_set = asn1::set(&attributes);
        let (signed_attrs_tlv, _) = asn1::parse_one(&signed_attrs_set)?;
        let signed_attrs_implicit = asn1::implicit_context(0, signed_attrs_tlv.content);

        let signed_attrs_digest = digest_algorithm.hash(&signed_attrs_set);
        let signature = credential
            .key
            .sign_digest(digest_algorithm, &signed_attrs_digest)?;
        let signature_algorithm_identifier =
            signature_algorithm_identifier(&credential.key, digest_algorithm);

        Ok(Self {
            digest_algorithm,
            signature,
            signature_algorithm_identifier,
            issuer_der,
            serial,
            signed_attrs_implicit,
            certificates: credential.chain().to_vec(),
        })
    }

    pub fn signature(&self) -> &[u8] {
        &self.signature
    }

    pub fn finish(&self, timestamp_token: Option<&[u8]>) -> Vec<u8> {
        let issuer_and_serial = asn1::sequence(&[self.issuer_der.clone(), self.serial.clone()]);
        let mut signer_info_parts = vec![
            asn1::integer_u64(1),
            issuer_and_serial,
            digest_algorithm_identifier(self.digest_algorithm),
            self.signed_attrs_implicit.clone(),
            self.signature_algorithm_identifier.clone(),
            asn1::octet_string(&self.signature),
        ];
        if let Some(token) = timestamp_token {
            let attr = asn1::sequence(&[
                asn1::oid(oids::OID_SIGNATURE_TIMESTAMP_TOKEN),
                asn1::set_unsorted(&[token.to_vec()]),
            ]);
            let unsigned_set = asn1::set_unsorted(&[attr]);
            if let Ok((unsigned_tlv, _)) = asn1::parse_one(&unsigned_set) {
                signer_info_parts.push(asn1::implicit_context(1, unsigned_tlv.content));
            }
        }
        let signer_info = asn1::sequence(&signer_info_parts);

        let mut certs_content = Vec::new();
        for cert in &self.certificates {
            certs_content.extend_from_slice(cert);
        }
        let certificates_field = asn1::implicit_context(0, &certs_content);

        let encap_content_info = asn1::sequence(&[asn1::oid(oids::OID_DATA)]);
        let signed_data = asn1::sequence(&[
            asn1::integer_u64(1),
            asn1::set_unsorted(&[digest_algorithm_identifier(self.digest_algorithm)]),
            encap_content_info,
            certificates_field,
            asn1::set_unsorted(&[signer_info]),
        ]);
        asn1::sequence(&[
            asn1::oid(oids::OID_SIGNED_DATA),
            asn1::explicit(0, &signed_data),
        ])
    }
}

// ---------------------------------------------------------------------------
// Verification
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
pub(crate) struct VerifiedCms {
    pub valid: bool,
    pub error: Option<String>,
    pub signer_cert: Option<Vec<u8>>,
    pub certificates: Vec<Vec<u8>>,
    pub digest_algorithm: Option<DigestAlgorithm>,
    pub signature_algorithm_oid: Vec<u8>,
    pub signature_value: Vec<u8>,
    pub signing_time: Option<String>,
    pub message_digest: Option<Vec<u8>>,
    pub message_digest_matches: Option<bool>,
    pub embedded_content: Option<Vec<u8>>,
    pub content_type: Option<String>,
    pub timestamp_token: Option<Vec<u8>>,
    pub digest_matches_content: Option<bool>,
}

/// Verify a CMS `SignedData` signature against `payload` (detached) or the
/// embedded content (attached). Cryptographic verification only: chain trust is
/// checked separately.
pub(crate) fn verify_cms(payload: Option<&[u8]>, der: &[u8]) -> Result<VerifiedCms, String> {
    let mut result = VerifiedCms {
        valid: false,
        error: None,
        signer_cert: None,
        certificates: Vec::new(),
        digest_algorithm: None,
        signature_algorithm_oid: Vec::new(),
        signature_value: Vec::new(),
        signing_time: None,
        message_digest: None,
        message_digest_matches: None,
        embedded_content: None,
        content_type: None,
        timestamp_token: None,
        digest_matches_content: None,
    };

    let outer = asn1::parse_one(der)
        .map_err(|error| format!("invalid CMS DER: {}", pdf_message(&error)))?;
    let content_info = outer.0.as_sequence().map_err(|error| error.to_string())?;
    let content_oid = content_info
        .first()
        .and_then(|item| item.as_oid())
        .ok_or_else(|| "CMS ContentInfo missing OID".to_string())?;
    if content_oid != oids::OID_SIGNED_DATA {
        return Err("CMS ContentInfo is not SignedData".to_string());
    }
    let explicit = content_info
        .get(1)
        .ok_or_else(|| "CMS ContentInfo missing SignedData".to_string())?;
    let signed_data_tlv = asn1::parse_one(explicit.content)
        .map_err(|error| pdf_message(&error))?
        .0;
    let signed_data = signed_data_tlv
        .as_sequence()
        .map_err(|error| error.to_string())?;

    let mut index = 0usize;
    // version
    index += 1;
    // digestAlgorithms
    let _digest_algorithms = signed_data.get(index);
    index += 1;
    // encapContentInfo
    let encap = signed_data
        .get(index)
        .ok_or_else(|| "CMS SignedData missing encapContentInfo".to_string())?;
    let encap_fields = encap.as_sequence().map_err(|error| error.to_string())?;
    if let Some(type_oid) = encap_fields.first().and_then(|item| item.as_oid()) {
        result.content_type = Some(asn1::oid_to_string(&type_oid));
    }
    if let Some(econtent) = encap_fields.get(1) {
        if econtent.tag == 0xA0 {
            if let Ok((inner, _)) = asn1::parse_one(econtent.content) {
                if inner.tag == 0x04 {
                    result.embedded_content = Some(inner.content.to_vec());
                }
            }
        }
    }
    index += 1;

    let mut signer_infos: Option<asn1::Tlv<'_>> = None;
    while index < signed_data.len() {
        let item = signed_data[index];
        match item.tag {
            0xA0 => {
                // certificates [0] IMPLICIT SET OF Certificate
                if let Ok(certs) = asn1::parse_all(item.content) {
                    for cert in certs {
                        if cert.tag == 0x30 {
                            result.certificates.push(cert.raw.to_vec());
                        }
                    }
                }
            }
            0xA1 => {
                // crls
            }
            0x31 => {
                signer_infos = Some(item);
            }
            _ => {}
        }
        index += 1;
    }

    let signer_infos = signer_infos.ok_or_else(|| "CMS SignedData missing signerInfos".to_string())?;
    let signer_info = signer_infos
        .children()
        .map_err(|error| error.to_string())?
        .into_iter()
        .next()
        .ok_or_else(|| "CMS SignedData contains no SignerInfo".to_string())?;
    let signer_fields = signer_info.as_sequence().map_err(|error| error.to_string())?;

    let mut field_index = 0usize;
    // version
    field_index += 1;
    // sid
    let sid = signer_fields
        .get(field_index)
        .ok_or_else(|| "SignerInfo missing sid".to_string())?;
    field_index += 1;
    let (sid_issuer, sid_serial): (Option<Vec<u8>>, Option<Vec<u8>>) = if sid.tag == 0x30 {
        let parts = sid.as_sequence().map_err(|error| error.to_string())?;
        let issuer = parts.first().map(|item| item.raw.to_vec());
        let serial = parts
            .get(1)
            .map(|item| asn1::integer_magnitude(item.content).to_vec());
        (issuer, serial)
    } else {
        (None, None)
    };

    // digestAlgorithm
    let digest_alg_tlv = signer_fields
        .get(field_index)
        .ok_or_else(|| "SignerInfo missing digestAlgorithm".to_string())?;
    let digest_alg = digest_alg_tlv
        .as_sequence()
        .ok()
        .and_then(|parts| parts.first().and_then(|item| item.as_oid()))
        .and_then(|oid| DigestAlgorithm::from_oid(&oid));
    result.digest_algorithm = digest_alg;
    field_index += 1;
    let digest_alg = digest_alg.ok_or_else(|| "unsupported CMS digest algorithm".to_string())?;

    // optional signedAttrs [0]
    let signed_attrs = if signer_fields.get(field_index).is_some_and(|item| item.tag == 0xA0) {
        let attrs = signer_fields[field_index];
        field_index += 1;
        Some(attrs)
    } else {
        None
    };

    // signatureAlgorithm
    let signature_alg_tlv = signer_fields
        .get(field_index)
        .ok_or_else(|| "SignerInfo missing signatureAlgorithm".to_string())?;
    let signature_alg_oid = signature_alg_tlv
        .as_sequence()
        .ok()
        .and_then(|parts| parts.first().and_then(|item| item.as_oid()))
        .ok_or_else(|| "SignerInfo signatureAlgorithm invalid".to_string())?;
    result.signature_algorithm_oid = signature_alg_oid.clone();
    field_index += 1;
    // signature
    let signature = signer_fields
        .get(field_index)
        .filter(|item| item.tag == 0x04)
        .map(|item| item.content.to_vec())
        .ok_or_else(|| "SignerInfo missing signature value".to_string())?;
    result.signature_value = signature.clone();
    field_index += 1;
    // optional unsignedAttrs [1]
    if let Some(unsigned) = signer_fields.get(field_index).filter(|item| item.tag == 0xA1) {
        if let Ok(attrs) = unsigned.children() {
            for attr in attrs {
                if let Ok(parts) = attr.as_sequence() {
                    let oid = parts.first().and_then(|item| item.as_oid());
                    if oid.as_deref() == Some(oids::OID_SIGNATURE_TIMESTAMP_TOKEN) {
                        if let Some(values) = parts.get(1).and_then(|item| item.children().ok()) {
                            if let Some(token) = values.first() {
                                result.timestamp_token = Some(token.raw.to_vec());
                            }
                        }
                    }
                }
            }
        }
    }

    // Locate the signer certificate by issuer + serial (or the only cert).
    let signer_cert = find_signer_cert(&result.certificates, sid_issuer.as_deref(), sid_serial.as_deref())
        .or_else(|| result.certificates.first().cloned())
        .ok_or_else(|| "CMS does not contain a signer certificate".to_string())?;
    result.signer_cert = Some(signer_cert.clone());

    let effective_digest_algorithm = digest_alg;
    let signed_data_bytes: Vec<u8> = if let Some(attrs) = signed_attrs {
        // SignedAttrs are signed with the universal SET OF tag (0x31).
        let canonical = asn1::tlv(0x31, attrs.content);
        parse_signed_attributes(&attrs, &mut result);
        if let Some(message_digest) = result.message_digest.clone() {
            let content = result
                .embedded_content
                .as_deref()
                .or(payload)
                .ok_or_else(|| "detached CMS requires detached content".to_string())?;
            let actual = effective_digest_algorithm.hash(content);
            result.message_digest_matches = Some(actual == message_digest);
        }
        canonical
    } else {
        let content = result
            .embedded_content
            .as_deref()
            .or(payload)
            .ok_or_else(|| "detached CMS requires detached content".to_string())?;
        content.to_vec()
    };

    let digest = effective_digest_algorithm.hash(&signed_data_bytes);
    let _ = digest;
    result.digest_matches_content = if let Some(embedded) = result.embedded_content.as_deref() {
        payload.map(|payload| embedded == payload)
    } else {
        None
    };

    let verification = super::keys::verify_signature_with_cert(
        &signer_cert,
        &signature_alg_oid,
        effective_digest_algorithm,
        &signed_data_bytes,
        &signature,
    );
    match verification {
        Ok(()) => {
            if result.message_digest_matches == Some(false) {
                result.error = Some("CMS messageDigest attribute does not match content".to_string());
            } else {
                result.valid = true;
            }
        }
        Err(error) => {
            result.error = Some(error);
        }
    }
    Ok(result)
}

/// Extract the certificates embedded in a CMS SignedData structure.
pub(crate) fn extract_certificates(der: &[u8]) -> Vec<Vec<u8>> {
    let mut certificates = Vec::new();
    let Ok((outer, _)) = asn1::parse_one(der) else {
        return certificates;
    };
    let Ok(content_info) = outer.as_sequence() else {
        return certificates;
    };
    let Some(explicit) = content_info.get(1) else {
        return certificates;
    };
    let Ok((signed_data_tlv, _)) = asn1::parse_one(explicit.content) else {
        return certificates;
    };
    let Ok(signed_data) = signed_data_tlv.as_sequence() else {
        return certificates;
    };
    for item in signed_data {
        if item.tag == 0xA0 {
            if let Ok(certs) = asn1::parse_all(item.content) {
                for cert in certs {
                    if cert.tag == 0x30 {
                        certificates.push(cert.raw.to_vec());
                    }
                }
            }
        }
    }
    certificates
}

fn parse_signed_attributes(attrs: &asn1::Tlv<'_>, result: &mut VerifiedCms) {
    let Ok(items) = attrs.children() else {
        return;
    };
    for attr in items {
        let Ok(parts) = attr.as_sequence() else {
            continue;
        };
        let oid = parts.first().and_then(|item| item.as_oid());
        let Some(oid) = oid else { continue };
        let Some(values) = parts.get(1).and_then(|item| item.children().ok()) else {
            continue;
        };
        if oid == oids::OID_MESSAGE_DIGEST {
            if let Some(value) = values.first() {
                result.message_digest = Some(value.content.to_vec());
            }
        } else if oid == oids::OID_SIGNING_TIME {
            if let Some(value) = values.first() {
                if let Some(text) = value.as_string() {
                    result.signing_time = Some(format_asn1_time(&text));
                }
            }
        }
    }
}

fn format_asn1_time(raw: &str) -> String {
    // UTCTime `YYMMDDHHMMSSZ` / GeneralizedTime `YYYYMMDDHHMMSSZ` -> readable UTC.
    if raw.len() == 13 && raw.ends_with('Z') {
        let year = raw[0..2].parse::<u32>().unwrap_or(0);
        let year = if year >= 50 { 1900 + year } else { 2000 + year };
        format!(
            "{year:04}-{}-{}T{}:{}:{}Z",
            &raw[2..4],
            &raw[4..6],
            &raw[6..8],
            &raw[8..10],
            &raw[10..12]
        )
    } else if raw.len() == 15 && raw.ends_with('Z') {
        format!(
            "{}-{}-{}T{}:{}:{}Z",
            &raw[0..4],
            &raw[4..6],
            &raw[6..8],
            &raw[8..10],
            &raw[10..12],
            &raw[12..14]
        )
    } else {
        raw.to_string()
    }
}

fn find_signer_cert(
    certs: &[Vec<u8>],
    issuer_der: Option<&[u8]>,
    serial: Option<&[u8]>,
) -> Option<Vec<u8>> {
    for cert_der in certs {
        let Ok((_, cert)) = parse_x509_certificate(cert_der) else {
            continue;
        };
        let issuer_match = issuer_der
            .map(|issuer| cert.tbs_certificate.issuer.as_raw() == issuer)
            .unwrap_or(false);
        let serial_match = serial
            .map(|serial| {
                asn1::integer_magnitude(cert.tbs_certificate.raw_serial()) == serial
            })
            .unwrap_or(false);
        if issuer_match && serial_match {
            return Some(cert_der.clone());
        }
    }
    None
}

fn pdf_message(error: &PdfError) -> String {
    error.to_string()
}

// ---------------------------------------------------------------------------
// RFC 3161 timestamps
// ---------------------------------------------------------------------------

/// Build a `TimeStampReq` for `digest` (DER).
pub(crate) fn build_timestamp_request(digest_algorithm: DigestAlgorithm, digest: &[u8]) -> Vec<u8> {
    let message_imprint = asn1::sequence(&[
        digest_algorithm_identifier(digest_algorithm),
        asn1::octet_string(digest),
    ]);
    asn1::sequence(&[
        asn1::integer_u64(1),
        message_imprint,
        asn1::boolean(true),
    ])
}

/// Extract the `TimeStampToken` (ContentInfo DER) from a `TimeStampResp`.
pub(crate) fn parse_timestamp_response(response: &[u8]) -> PdfResult<Vec<u8>> {
    let (outer, _) = asn1::parse_one(response)?;
    let fields = outer.as_sequence()?;
    let status_info = fields
        .first()
        .ok_or_else(|| PdfError::SignatureError("TSA response missing status".to_string()))?
        .as_sequence()?;
    let status = status_info
        .first()
        .filter(|item| item.tag == 0x02)
        .map(|item| asn1::integer_magnitude(item.content))
        .map(|bytes| bytes.iter().fold(0u64, |acc, byte| (acc << 8) | u64::from(*byte)))
        .unwrap_or(2);
    if status > 1 {
        let detail = status_info
            .get(1)
            .map(|item| item.content)
            .and_then(|content| asn1::parse_all(content).ok())
            .map(|items| {
                items
                    .iter()
                    .filter_map(|item| item.as_string())
                    .collect::<Vec<_>>()
                    .join("; ")
            })
            .unwrap_or_default();
        return Err(PdfError::SignatureError(format!(
            "TSA rejected timestamp request (status {status}): {detail}"
        )));
    }
    let token = fields
        .get(1)
        .ok_or_else(|| PdfError::SignatureError("TSA response missing timestamp token".to_string()))?;
    Ok(token.raw.to_vec())
}

#[derive(Debug, Clone, Default)]
pub(crate) struct TimestampVerification {
    pub valid: bool,
    pub time: Option<String>,
    pub signer_subject: Option<String>,
    pub imprint_matches: bool,
    pub error: Option<String>,
}

/// Verify an RFC 3161 timestamp token over `data` (for signature timestamps,
/// `data` is the raw CMS signature value).
pub(crate) fn verify_timestamp_token(token_der: &[u8], data: &[u8]) -> TimestampVerification {
    let mut verification = TimestampVerification::default();
    let cms = match verify_cms(None, token_der) {
        Ok(cms) => cms,
        Err(error) => {
            verification.error = Some(error);
            return verification;
        }
    };
    if !cms.valid {
        verification.error = cms.error.clone().or_else(|| Some("timestamp CMS signature invalid".to_string()));
        return verification;
    }
    verification.valid = cms.valid;
    if let Some(cert) = cms.signer_cert.as_deref() {
        if let Ok((_, parsed)) = parse_x509_certificate(cert) {
            verification.signer_subject = Some(parsed.tbs_certificate.subject.to_string());
        }
    }
    let Some(content) = cms.embedded_content.as_deref() else {
        verification.error = Some("timestamp token has no TSTInfo content".to_string());
        return verification;
    };
    let Ok((tst, _)) = asn1::parse_one(content) else {
        verification.error = Some("invalid TSTInfo DER".to_string());
        return verification;
    };
    let Ok(fields) = tst.as_sequence() else {
        verification.error = Some("invalid TSTInfo structure".to_string());
        return verification;
    };
    // version, policy, messageImprint, serialNumber, genTime
    let Some(imprint) = fields.get(2) else {
        verification.error = Some("TSTInfo missing messageImprint".to_string());
        return verification;
    };
    let Ok(imprint_fields) = imprint.as_sequence() else {
        verification.error = Some("TSTInfo messageImprint invalid".to_string());
        return verification;
    };
    let hash_alg = imprint_fields
        .first()
        .and_then(|item| item.as_sequence().ok())
        .and_then(|parts| parts.first().and_then(|item| item.as_oid()))
        .and_then(|oid| DigestAlgorithm::from_oid(&oid));
    let hashed_message = imprint_fields
        .get(1)
        .map(|item| item.content.to_vec())
        .unwrap_or_default();
    let Some(hash_alg) = hash_alg else {
        verification.error = Some("TSTInfo uses an unsupported hash algorithm".to_string());
        return verification;
    };
    verification.imprint_matches = hash_alg.hash(data) == hashed_message;
    if let Some(gen_time) = fields.get(4).and_then(|item| item.as_string()) {
        verification.time = Some(format_asn1_time(&gen_time));
    }
    if !verification.imprint_matches {
        verification.valid = false;
        verification.error = Some("TSTInfo messageImprint does not match signed data".to_string());
    }
    verification
}
