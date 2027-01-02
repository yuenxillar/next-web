//! Pure Rust PKCS#12 (`.p12`/`.pfx`) parsing.
//!
//! Supports the modern PBES2 profile produced by OpenSSL 3 / Java keytool
//! (AES-128/192/256-CBC with PBKDF2, HMAC-SHA1/256/384/512 MAC verification).
//! Legacy 3DES/RC2 PBES1 files return a clear error.

use super::{asn1, hash, oids};
use crate::{PdfResult, error::pdf_error::PdfError};

#[derive(Debug, Clone, Default)]
pub(crate) struct Pkcs12Bundle {
    /// X.509 certificates (DER) in encounter order.
    pub certs: Vec<Vec<u8>>,
    /// Unencrypted PKCS#8 `PrivateKeyInfo` DER.
    pub private_key: Option<Vec<u8>>,
}

pub(crate) fn parse_pkcs12(data: &[u8], password: &str) -> PdfResult<Pkcs12Bundle> {
    let top = parse_single(data)?;
    let top_items = top.as_sequence()?;
    let auth_safe_info = top_items
        .get(1)
        .ok_or_else(|| PdfError::SignatureError("PKCS#12: missing authSafe".to_string()))?;
    let auth_safe_bytes = parse_auth_safe_data(auth_safe_info)?;

    // Verify the MAC when present (catches wrong passwords early).
    if let Some(mac_data) = top_items.get(2) {
        verify_mac(mac_data, &auth_safe_bytes, password)?;
    }

    let authenticated_safe = parse_single(&auth_safe_bytes)?;
    let content_infos = authenticated_safe.as_sequence()?;

    let mut bundle = Pkcs12Bundle::default();
    for info in &content_infos {
        let items = info.as_sequence()?;
        let oid = items
            .first()
            .and_then(|tlv| tlv.as_oid())
            .ok_or_else(|| PdfError::SignatureError("PKCS#12: ContentInfo missing OID".to_string()))?;
        let content = items
            .get(1)
            .ok_or_else(|| PdfError::SignatureError("PKCS#12: ContentInfo missing content".to_string()))?;
        if content.tag != 0xA0 {
            return Err(PdfError::SignatureError(
                "PKCS#12: unexpected ContentInfo wrapper".to_string(),
            ));
        }
        let inner = parse_single(content.content)?;
        if oid == oids::OID_DATA {
            if inner.tag != 0x04 {
                return Err(PdfError::SignatureError(
                    "PKCS#12: data ContentInfo is not an OCTET STRING".to_string(),
                ));
            }
            let safe_contents = parse_single(inner.content)?;
            parse_safe_contents(&safe_contents, password, &mut bundle)?;
        } else if oid == oids::OID_ENCRYPTED_DATA {
            let encrypted = inner.as_sequence()?;
            let eci = encrypted
                .get(1)
                .ok_or_else(|| PdfError::SignatureError("PKCS#12: missing EncryptedContentInfo".to_string()))?
                .as_sequence()?;
            let algorithm = eci
                .get(1)
                .ok_or_else(|| PdfError::SignatureError("PKCS#12: missing encryption algorithm".to_string()))?;
            let ciphertext = eci
                .iter()
                .skip(2)
                .find(|tlv| tlv.tag == 0x80 || tlv.tag == 0xA0)
                .map(|tlv| tlv.content)
                .ok_or_else(|| PdfError::SignatureError("PKCS#12: missing encrypted content".to_string()))?;
            let plaintext = hash::pbes2_decrypt(algorithm, ciphertext, password)?;
            let safe_contents = parse_single(&plaintext)?;
            parse_safe_contents(&safe_contents, password, &mut bundle)?;
        }
    }
    Ok(bundle)
}

fn parse_single(data: &[u8]) -> PdfResult<asn1::Tlv<'_>> {
    let (tlv, rest) = asn1::parse_one(data)?;
    if !rest.is_empty() {
        return Err(PdfError::SignatureError(
            "PKCS#12: trailing data after DER element".to_string(),
        ));
    }
    Ok(tlv)
}

/// Parse the authSafe `data` ContentInfo and return the OCTET STRING bytes
/// (DER of `AuthenticatedSafe`).
fn parse_auth_safe_data(info: &asn1::Tlv<'_>) -> PdfResult<Vec<u8>> {
    let items = info.as_sequence()?;
    let oid = items
        .first()
        .and_then(|tlv| tlv.as_oid())
        .ok_or_else(|| PdfError::SignatureError("PKCS#12: authSafe missing OID".to_string()))?;
    if oid != oids::OID_DATA {
        return Err(PdfError::SignatureError(
            "PKCS#12: authSafe is not a data ContentInfo".to_string(),
        ));
    }
    let wrapper = items
        .get(1)
        .ok_or_else(|| PdfError::SignatureError("PKCS#12: authSafe missing content".to_string()))?;
    if wrapper.tag != 0xA0 {
        return Err(PdfError::SignatureError(
            "PKCS#12: authSafe content wrapper invalid".to_string(),
        ));
    }
    let octets = parse_single(wrapper.content)?;
    if octets.tag != 0x04 {
        return Err(PdfError::SignatureError(
            "PKCS#12: authSafe content is not an OCTET STRING".to_string(),
        ));
    }
    Ok(octets.content.to_vec())
}

fn verify_mac(mac_data: &asn1::Tlv<'_>, auth_safe: &[u8], password: &str) -> PdfResult<()> {
    let items = mac_data.as_sequence()?;
    let digest_info = items
        .first()
        .ok_or_else(|| PdfError::SignatureError("PKCS#12: missing MAC DigestInfo".to_string()))?
        .as_sequence()?;
    let algorithm = digest_info
        .first()
        .ok_or_else(|| PdfError::SignatureError("PKCS#12: missing MAC algorithm".to_string()))?
        .as_sequence()?;
    let hash_alg = algorithm
        .first()
        .and_then(|tlv| tlv.as_oid())
        .and_then(|oid| hash::DigestAlgorithm::from_oid(&oid))
        .ok_or_else(|| {
            PdfError::SignatureError("PKCS#12: unsupported MAC digest algorithm".to_string())
        })?;
    let expected = digest_info
        .get(1)
        .map(|tlv| tlv.content)
        .ok_or_else(|| PdfError::SignatureError("PKCS#12: missing MAC digest".to_string()))?;
    let salt = items
        .get(1)
        .map(|tlv| tlv.content)
        .ok_or_else(|| PdfError::SignatureError("PKCS#12: missing MAC salt".to_string()))?;
    let iterations = items
        .get(2)
        .filter(|tlv| tlv.tag == 0x02)
        .map(|tlv| {
            asn1::integer_magnitude(tlv.content)
                .iter()
                .fold(0u32, |acc, byte| (acc << 8) | u32::from(*byte))
        })
        .unwrap_or(1);
    let key = hash::pkcs12_kdf(
        hash_alg,
        3,
        password,
        salt,
        iterations.max(1),
        hash_alg.digest_size(),
    );
    let actual = hash_alg.hmac(&key, auth_safe);
    if actual.as_slice() != expected {
        return Err(PdfError::SignatureError(
            "PKCS#12 MAC verification failed (wrong password or corrupted file)".to_string(),
        ));
    }
    Ok(())
}

fn parse_safe_contents(
    safe_contents: &asn1::Tlv<'_>,
    password: &str,
    bundle: &mut Pkcs12Bundle,
) -> PdfResult<()> {
    let bags = safe_contents.as_sequence()?;
    for bag in bags {
        let items = bag.as_sequence()?;
        let bag_id = items
            .first()
            .and_then(|tlv| tlv.as_oid())
            .ok_or_else(|| PdfError::SignatureError("PKCS#12: SafeBag missing type".to_string()))?;
        let value_wrapper = items
            .get(1)
            .ok_or_else(|| PdfError::SignatureError("PKCS#12: SafeBag missing value".to_string()))?;
        if value_wrapper.tag != 0xA0 {
            return Err(PdfError::SignatureError(
                "PKCS#12: SafeBag value wrapper invalid".to_string(),
            ));
        }
        if bag_id == oids::OID_CERT_BAG {
            let cert_bag = parse_single(value_wrapper.content)?.as_sequence()?;
            let cert_type = cert_bag
                .first()
                .and_then(|tlv| tlv.as_oid())
                .unwrap_or_default();
            if cert_type != oids::OID_X509_CERTIFICATE {
                continue;
            }
            let value = cert_bag
                .get(1)
                .ok_or_else(|| PdfError::SignatureError("PKCS#12: CertBag missing value".to_string()))?;
            if value.tag != 0xA0 {
                continue;
            }
            let octets = parse_single(value.content)?;
            if octets.tag == 0x04 {
                bundle.certs.push(octets.content.to_vec());
            }
        } else if bag_id == oids::OID_KEY_BAG {
            let key_info = parse_single(value_wrapper.content)?;
            if key_info.tag == 0x30 {
                bundle.private_key = Some(key_info.raw.to_vec());
            }
        } else if bag_id == oids::OID_PKCS8_SHROUDED_KEY_BAG {
            let info = parse_single(value_wrapper.content)?.as_sequence()?;
            let algorithm = info
                .first()
                .ok_or_else(|| PdfError::SignatureError("PKCS#12: missing key encryption algorithm".to_string()))?;
            let ciphertext = info
                .get(1)
                .map(|tlv| tlv.content)
                .ok_or_else(|| PdfError::SignatureError("PKCS#12: missing encrypted key".to_string()))?;
            let plaintext = hash::pbes2_decrypt(algorithm, ciphertext, password)?;
            let key_info = parse_single(&plaintext)?;
            bundle.private_key = Some(key_info.raw.to_vec());
        }
    }
    Ok(())
}
