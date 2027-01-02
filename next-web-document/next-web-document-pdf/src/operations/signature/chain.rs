//! X.509 certificate chain validation, CRL and OCSP checking (pure Rust).

use chrono::{TimeZone, Utc};
use x509_parser::prelude::*;

use super::types::{CertificateInfo, RevocationStatus};
use super::{asn1, hash::DigestAlgorithm, keys, oids};

pub(crate) fn format_timestamp(seconds: i64) -> String {
    Utc.timestamp_opt(seconds, 0)
        .single()
        .map(|time| time.format("%Y-%m-%dT%H:%M:%SZ").to_string())
        .unwrap_or_else(|| seconds.to_string())
}

pub(crate) fn certificate_info(der: &[u8]) -> Option<CertificateInfo> {
    let (_, cert) = parse_x509_certificate(der).ok()?;
    let is_ca = cert
        .basic_constraints()
        .ok()
        .flatten()
        .map(|extension| extension.value.ca)
        .unwrap_or(false);
    let subject = cert.tbs_certificate.subject.to_string();
    let issuer = cert.tbs_certificate.issuer.to_string();
    let self_signed = cert.tbs_certificate.subject.as_raw() == cert.tbs_certificate.issuer.as_raw()
        && cert.verify_signature(None).is_ok();
    Some(CertificateInfo {
        subject,
        issuer,
        serial: cert.tbs_certificate.raw_serial_as_string(),
        not_before: format_timestamp(cert.validity().not_before.timestamp()),
        not_after: format_timestamp(cert.validity().not_after.timestamp()),
        is_ca,
        self_signed,
        sha256: hex::encode(DigestAlgorithm::Sha256.hash(der)),
    })
}

pub(crate) struct ChainVerification {
    pub chain: Vec<Vec<u8>>,
    pub summaries: Vec<CertificateInfo>,
    /// `Some(true)` anchored in `trusted_certs`; `Some(false)` not anchored;
    /// `None` when no trust anchors were supplied.
    pub trusted: Option<bool>,
    pub error: Option<String>,
}

pub(crate) fn verify_chain(
    signer_cert: &[u8],
    extra_certs: &[Vec<u8>],
    trusted_certs: &[Vec<u8>],
    check_time: i64,
) -> ChainVerification {
    let mut result = ChainVerification {
        chain: vec![signer_cert.to_vec()],
        summaries: Vec::new(),
        trusted: None,
        error: None,
    };

    let mut pool: Vec<Vec<u8>> = Vec::new();
    for cert in extra_certs.iter().chain(trusted_certs.iter()) {
        if !pool.iter().any(|existing| existing == cert) {
            pool.push(cert.clone());
        }
    }

    let mut current = signer_cert.to_vec();
    let mut used_indices: Vec<usize> = Vec::new();
    let mut anchored = trusted_certs.iter().any(|anchor| anchor == &current);
    let mut depth = 0usize;
    while !anchored && depth < 10 {
        depth += 1;
        let Ok((_, cert)) = parse_x509_certificate(&current) else {
            result.error = Some("cannot parse certificate in chain".to_string());
            break;
        };
        let check_time = check_time;
        if check_time < cert.validity().not_before.timestamp()
            || check_time > cert.validity().not_after.timestamp()
        {
            result.error = Some(format!(
                "certificate `{}` is not valid at the verification time",
                cert.tbs_certificate.subject
            ));
        }
        if cert.tbs_certificate.subject.as_raw() == cert.tbs_certificate.issuer.as_raw() {
            // Self-signed root: stop here.
            break;
        }
        let mut found_issuer: Option<(usize, Vec<u8>)> = None;
        for (index, candidate) in pool.iter().enumerate() {
            if used_indices.contains(&index) {
                continue;
            }
            let Ok((_, issuer_cert)) = parse_x509_certificate(candidate) else {
                continue;
            };
            if issuer_cert.tbs_certificate.subject.as_raw()
                != cert.tbs_certificate.issuer.as_raw()
            {
                continue;
            }
            if cert.verify_signature(Some(issuer_cert.public_key())).is_ok() {
                let is_ca = issuer_cert
                    .basic_constraints()
                    .ok()
                    .flatten()
                    .map(|extension| extension.value.ca)
                    .unwrap_or(false);
                if !is_ca {
                    result.error = Some(format!(
                        "issuer `{}` is not a CA certificate",
                        issuer_cert.tbs_certificate.subject
                    ));
                }
                found_issuer = Some((index, candidate.clone()));
                break;
            }
        }
        let Some((index, issuer_der)) = found_issuer else {
            if result.error.is_none() {
                result.error = Some(format!(
                    "issuer certificate for `{}` was not found",
                    cert.tbs_certificate.issuer
                ));
            }
            break;
        };
        used_indices.push(index);
        result.chain.push(issuer_der.clone());
        current = issuer_der;
        if trusted_certs.iter().any(|anchor| anchor == &current) {
            anchored = true;
            break;
        }
    }

    for der in &result.chain {
        if let Some(info) = certificate_info(der) {
            result.summaries.push(info);
        }
    }
    if !trusted_certs.is_empty() {
        result.trusted = Some(anchored);
        if !anchored && result.error.is_none() {
            result.error = Some("certificate chain is not anchored in a trusted CA".to_string());
        }
    }
    result
}

/// Check revocation against supplied CRLs. Returns `None` when no usable CRL
/// covers the certificate.
pub(crate) fn check_crl_status(
    cert_der: &[u8],
    issuer_der: &[u8],
    crls: &[Vec<u8>],
    check_time: i64,
) -> Option<RevocationStatus> {
    let (_, cert) = parse_x509_certificate(cert_der).ok()?;
    let (_, issuer) = parse_x509_certificate(issuer_der).ok()?;
    let serial = asn1::integer_magnitude(cert.tbs_certificate.raw_serial()).to_vec();

    for crl_der in crls {
        let Ok((_, crl)) = parse_x509_crl(crl_der) else {
            continue;
        };
        if crl.issuer().as_raw() != issuer.tbs_certificate.subject.as_raw() {
            continue;
        }
        if crl.verify_signature(issuer.public_key()).is_err() {
            continue;
        }
        let this_update = crl.tbs_cert_list.this_update.timestamp();
        if check_time < this_update {
            continue;
        }
        if let Some(next_update) = &crl.tbs_cert_list.next_update {
            if check_time > next_update.timestamp() + 300 {
                continue;
            }
        }
        for revoked in crl.iter_revoked_certificates() {
            if asn1::integer_magnitude(revoked.raw_serial()) == serial.as_slice() {
                let reason = revoked
                    .reason_code()
                    .map(|(_, code)| format!("{code:?}"));
                return Some(RevocationStatus::Revoked {
                    date: Some(format_timestamp(revoked.revocation_date.timestamp())),
                    reason,
                });
            }
        }
        return Some(RevocationStatus::Good);
    }
    None
}

/// Check revocation against supplied DER OCSP responses.
pub(crate) fn check_ocsp_status(
    cert_der: &[u8],
    issuer_der: &[u8],
    responses: &[Vec<u8>],
    check_time: i64,
) -> Option<RevocationStatus> {
    for response in responses {
        if let Some(status) = verify_ocsp_response(response, cert_der, issuer_der, check_time) {
            return Some(status);
        }
    }
    None
}

fn verify_ocsp_response(
    response_der: &[u8],
    cert_der: &[u8],
    issuer_der: &[u8],
    check_time: i64,
) -> Option<RevocationStatus> {
    let (_, cert) = parse_x509_certificate(cert_der).ok()?;
    let (_, issuer) = parse_x509_certificate(issuer_der).ok()?;
    let cert = &cert;
    let issuer = &issuer;
    let outer = asn1::parse_all(response_der).ok()?;
    let top = outer.first()?;
    let fields = top.as_sequence().ok()?;
    let status = fields.first()?;
    if status.tag != 0x0A {
        return None;
    }
    let response_status = asn1::integer_magnitude(status.content)
        .iter()
        .fold(0u64, |acc, byte| (acc << 8) | u64::from(*byte));
    if response_status != 0 {
        return None;
    }
    let response_bytes_wrapper = fields.get(1)?;
    if response_bytes_wrapper.tag != 0xA0 {
        return None;
    }
    let response_bytes = asn1::parse_all(response_bytes_wrapper.content).ok()?;
    let rb = response_bytes.first()?.as_sequence().ok()?;
    let response_type = rb.first()?.as_oid()?;
    if response_type != oids::OID_OCSP_BASIC_RESPONSE {
        return None;
    }
    let basic_octets = rb.get(1)?;
    if basic_octets.tag != 0x04 {
        return None;
    }
    let basic = asn1::parse_all(basic_octets.content).ok()?;
    let basic = basic.first()?.as_sequence().ok()?;
    let tbs = basic.first()?;
    if tbs.tag != 0x30 {
        return None;
    }
    let signature_alg = basic
        .get(1)
        .and_then(|item| item.as_sequence().ok())
        .and_then(|parts| parts.first().and_then(|item| item.as_oid()))?;
    let signature_bitstring = basic.get(2)?;
    if signature_bitstring.tag != 0x03 || signature_bitstring.content.is_empty() {
        return None;
    }
    let signature = &signature_bitstring.content[1..];
    let mut responder_certs: Vec<Vec<u8>> = Vec::new();
    if let Some(certs_field) = basic.get(3) {
        if certs_field.tag == 0xA0 {
            if let Ok((inner, _)) = asn1::parse_one(certs_field.content) {
                if inner.tag == 0x30 {
                    if let Ok(items) = asn1::parse_all(inner.content) {
                        for item in items {
                            if item.tag == 0x30 {
                                responder_certs.push(item.raw.to_vec());
                            }
                        }
                    }
                }
            }
        }
    }

    // Parse tbsResponseData: optional version, responderID, producedAt, responses.
    let tbs_fields = tbs.as_sequence().ok()?;
    let mut tbs_index = 0usize;
    if tbs_fields.get(tbs_index).is_some_and(|item| item.tag == 0xA0) {
        tbs_index += 1;
    }
    let responder_id = tbs_fields.get(tbs_index)?;
    tbs_index += 1;
    // producedAt
    tbs_index += 1;
    let responses = tbs_fields.get(tbs_index)?.as_sequence().ok()?;

    // Select responder certificate: matching responderID, otherwise issuer.
    let signer_cert_der: Vec<u8> =
        find_responder_cert(responder_id, &responder_certs).unwrap_or_else(|| issuer_der.to_vec());

    let digest_alg = keys::digest_from_signature_algorithm(&signature_alg).or(Some(DigestAlgorithm::Sha256));
    let digest_alg = digest_alg?;
    // Verify signature over tbsResponseData raw DER.
    if keys::verify_signature_with_cert(
        &signer_cert_der,
        &signature_alg,
        digest_alg,
        tbs.raw,
        signature,
    )
    .is_err()
    {
        // If the responder cert was a delegated one, also try the issuer cert.
        if signer_cert_der != issuer_der
            && keys::verify_signature_with_cert(
                issuer_der,
                &signature_alg,
                digest_alg,
                tbs.raw,
                signature,
            )
            .is_err()
        {
            return None;
        }
    }

    let target_serial = asn1::integer_magnitude(cert.tbs_certificate.raw_serial());
    for single in responses {
        let Ok(single_fields) = single.as_sequence() else {
            continue;
        };
        let Some(cert_id) = single_fields.first() else {
            continue;
        };
        let Ok(cert_id_fields) = cert_id.as_sequence() else {
            continue;
        };
        if cert_id_fields.len() < 4 {
            continue;
        }
        let hash_alg = cert_id_fields
            .first()
            .and_then(|item| item.as_sequence().ok())
            .and_then(|parts| parts.first().and_then(|item| item.as_oid()))
            .and_then(|oid| DigestAlgorithm::from_oid(&oid))?;
        let issuer_name_hash = cert_id_fields[1].content;
        let issuer_key_hash = cert_id_fields[2].content;
        if hash_alg.hash(issuer.tbs_certificate.subject.as_raw()) != issuer_name_hash {
            continue;
        }
        if hash_alg.hash(issuer.public_key().subject_public_key.data.as_ref()) != issuer_key_hash {
            continue;
        }
        if asn1::integer_magnitude(cert_id_fields[3].content) != target_serial {
            continue;
        }
        let this_update = single_fields
            .get(2)
            .and_then(|item| item.as_string())
            .and_then(|text| parse_asn1_time(&text))
            .unwrap_or(check_time);
        if check_time + 300 < this_update {
            continue;
        }
        let status = single_fields.get(1)?;
        return if status.tag == 0x80 {
            Some(RevocationStatus::Good)
        } else if status.tag == 0xA1 {
            let revoked_fields = asn1::parse_all(status.content).ok();
            let date = revoked_fields
                .as_ref()
                .and_then(|items| items.first())
                .and_then(|item| item.as_string())
                .and_then(|text| parse_asn1_time(&text))
                .map(format_timestamp);
            Some(RevocationStatus::Revoked {
                date,
                reason: None,
            })
        } else {
            Some(RevocationStatus::Unknown)
        };
    }
    None
}

fn find_responder_cert(responder_id: &asn1::Tlv<'_>, certs: &[Vec<u8>]) -> Option<Vec<u8>> {
    if responder_id.tag != 0xA1 && responder_id.tag != 0xA2 {
        return None;
    }
    let inner = asn1::parse_one(responder_id.content).ok()?.0;
    for cert_der in certs {
        let Ok((_, cert)) = parse_x509_certificate(cert_der) else {
            continue;
        };
        if responder_id.tag == 0xA1 && inner.tag == 0x30 {
            if cert.tbs_certificate.subject.as_raw() == inner.raw {
                return Some(cert_der.clone());
            }
        } else if responder_id.tag == 0xA2 && inner.tag == 0x04 {
            let key_hash = DigestAlgorithm::Sha1.hash(cert.public_key().subject_public_key.data.as_ref());
            if key_hash == inner.content {
                return Some(cert_der.clone());
            }
        }
    }
    None
}

fn parse_asn1_time(text: &str) -> Option<i64> {
    let text = text.trim();
    let (year, rest) = if text.len() == 13 && text.ends_with('Z') {
        let year = text[0..2].parse::<i32>().ok()?;
        let year = if year >= 50 { 1900 + year } else { 2000 + year };
        (year, &text[2..])
    } else if text.len() == 15 && text.ends_with('Z') {
        (text[0..4].parse::<i32>().ok()?, &text[4..])
    } else {
        return None;
    };
    // rest = MMDDHHMMSSZ
    if rest.len() < 11 {
        return None;
    }
    let month = rest[0..2].parse::<u32>().ok()?;
    let day = rest[2..4].parse::<u32>().ok()?;
    let hour = rest[4..6].parse::<u32>().ok()?;
    let minute = rest[6..8].parse::<u32>().ok()?;
    let second = rest[8..10].parse::<u32>().ok()?;
    Utc.with_ymd_and_hms(year, month, day, hour, minute, second)
        .single()
        .map(|time| time.timestamp())
}

/// Collection of CRL distribution point URLs from a certificate.
pub(crate) fn crl_urls(cert_der: &[u8]) -> Vec<String> {
    let mut urls = Vec::new();
    let Ok((_, cert)) = parse_x509_certificate(cert_der) else {
        return urls;
    };
    for extension in cert.extensions() {
        if let ParsedExtension::CRLDistributionPoints(points) = extension.parsed_extension() {
            for point in points.iter() {
                if let Some(DistributionPointName::FullName(names)) = &point.distribution_point {
                    for name in names {
                        if let GeneralName::URI(uri) = name {
                            let uri = uri.trim();
                            if !uri.is_empty() && !urls.iter().any(|existing| existing == uri) {
                                urls.push(uri.to_string());
                            }
                        }
                    }
                }
            }
        }
    }
    urls
}

/// OCSP responder URLs from a certificate's Authority Information Access.
pub(crate) fn ocsp_urls(cert_der: &[u8]) -> Vec<String> {
    let mut urls = Vec::new();
    let Ok((_, cert)) = parse_x509_certificate(cert_der) else {
        return urls;
    };
    let ocsp_oid = x509_parser::oid_registry::OID_PKIX_ACCESS_DESCRIPTOR_OCSP;
    for extension in cert.extensions() {
        if let ParsedExtension::AuthorityInfoAccess(aia) = extension.parsed_extension() {
            for desc in aia.iter() {
                if desc.access_method == ocsp_oid {
                    if let GeneralName::URI(uri) = desc.access_location {
                        let uri = uri.trim();
                        if !uri.is_empty() && !urls.iter().any(|existing| existing == uri) {
                            urls.push(uri.to_string());
                        }
                    }
                }
            }
        }
    }
    urls
}
