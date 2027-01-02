//! Credential loading (PEM / PKCS#12), pure-Rust signing and verification.

use std::path::Path;

use base64::Engine;
use rsa::BigUint;
use rsa::pkcs1v15::Pkcs1v15Sign;
use rsa::{RsaPrivateKey, RsaPublicKey};
use sha1::Sha1;
use sha2::{Sha256, Sha384, Sha512};
use x509_parser::prelude::*;
use x509_parser::public_key::PublicKey;

use super::hash::DigestAlgorithm;
use super::{asn1, oids, pkcs12};
use crate::operations::signature::SignatureCredential;
use crate::{PdfResult, error::pdf_error::PdfError};

/// A loaded private key ready for CMS signing.
#[derive(Clone)]
pub(crate) enum PrivateKey {
    Rsa(RsaPrivateKey),
    EcdsaP256(p256::ecdsa::SigningKey),
}

impl std::fmt::Debug for PrivateKey {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Rsa(_) => formatter.write_str("PrivateKey::Rsa"),
            Self::EcdsaP256(_) => formatter.write_str("PrivateKey::EcdsaP256"),
        }
    }
}

impl PrivateKey {
    /// Signature algorithm OID for CMS `signatureAlgorithm`.
    pub fn signature_algorithm_oid(&self, digest: DigestAlgorithm) -> &'static [u8] {
        match self {
            Self::Rsa(_) => oids::OID_RSA_ENCRYPTION,
            Self::EcdsaP256(_) => match digest {
                DigestAlgorithm::Sha384 => oids::OID_ECDSA_WITH_SHA384,
                _ => oids::OID_ECDSA_WITH_SHA256,
            },
        }
    }

    /// Sign an already-computed digest.
    pub fn sign_digest(&self, digest_algorithm: DigestAlgorithm, digest: &[u8]) -> PdfResult<Vec<u8>> {
        match self {
            Self::Rsa(key) => {
                let scheme = match digest_algorithm {
                    DigestAlgorithm::Sha1 => Pkcs1v15Sign::new::<Sha1>(),
                    DigestAlgorithm::Sha256 => Pkcs1v15Sign::new::<Sha256>(),
                    DigestAlgorithm::Sha384 => Pkcs1v15Sign::new::<Sha384>(),
                    DigestAlgorithm::Sha512 => Pkcs1v15Sign::new::<Sha512>(),
                };
                key.sign(scheme, digest)
                    .map_err(|error| PdfError::SignatureError(format!("RSA signing failed: {error}")))
            }
            Self::EcdsaP256(key) => {
                use p256::ecdsa::signature::hazmat::PrehashSigner;
                let signature: p256::ecdsa::Signature = key
                    .sign_prehash(digest)
                    .map_err(|error| PdfError::SignatureError(format!("ECDSA signing failed: {error}")))?;
                let raw = signature.to_bytes();
                let (r, s) = raw.split_at(raw.len() / 2);
                Ok(asn1::sequence(&[
                    asn1::integer_positive(r),
                    asn1::integer_positive(s),
                ]))
            }
        }
    }
}

/// A credential with its certificate chain (signer certificate first).
#[derive(Debug, Clone)]
pub(crate) struct LoadedCredential {
    pub certs: Vec<Vec<u8>>,
    pub key: PrivateKey,
}

impl LoadedCredential {
    pub fn signer_cert(&self) -> &[u8] {
        &self.certs[0]
    }

    pub fn chain(&self) -> &[Vec<u8>] {
        &self.certs
    }
}

pub(crate) fn load_credential(credential: &SignatureCredential) -> PdfResult<LoadedCredential> {
    match credential {
        SignatureCredential::Pem {
            cert_path,
            key_path,
            key_password,
        } => load_pem_credential(cert_path, key_path, key_password.as_deref()),
        SignatureCredential::Pkcs12 { path, password } => load_pkcs12_credential(path, password),
    }
}

fn load_pem_credential(
    cert_path: &Path,
    key_path: &Path,
    key_password: Option<&str>,
) -> PdfResult<LoadedCredential> {
    let cert_data = std::fs::read(cert_path)?;
    let mut certs = parse_certificates(&cert_data)?;
    if certs.is_empty() {
        return Err(PdfError::SignatureError(format!(
            "no certificates found in {}",
            cert_path.display()
        )));
    }
    let key_data = std::fs::read(key_path)?;
    let key = parse_private_key_pem(&key_data, key_password)?;
    certs = order_chain_with_signer(certs, &key);
    Ok(LoadedCredential { certs, key })
}

fn load_pkcs12_credential(path: &Path, password: &str) -> PdfResult<LoadedCredential> {
    let data = std::fs::read(path)?;
    let bundle = pkcs12::parse_pkcs12(&data, password)?;
    let key_der = bundle.private_key.ok_or_else(|| {
        PdfError::SignatureError("PKCS#12 file does not contain a private key".to_string())
    })?;
    let key = parse_pkcs8_private_key(&key_der)?;
    if bundle.certs.is_empty() {
        return Err(PdfError::SignatureError(
            "PKCS#12 file does not contain any certificates".to_string(),
        ));
    }
    let certs = order_chain_with_signer(bundle.certs, &key);
    Ok(LoadedCredential { certs, key })
}

/// Extract all `CERTIFICATE` PEM blocks (or raw DER when no PEM armor is found).
pub(crate) fn parse_certificates(data: &[u8]) -> PdfResult<Vec<Vec<u8>>> {
    let blocks = parse_pem_blocks(data)?;
    let certs: Vec<Vec<u8>> = blocks
        .into_iter()
        .filter(|(label, _)| label == "CERTIFICATE" || label == "X509 CERTIFICATE")
        .map(|(_, der)| der)
        .collect();
    if certs.is_empty() && data.first() == Some(&0x30) {
        return Ok(vec![data.to_vec()]);
    }
    Ok(certs)
}

/// Parse PEM armor into `(label, DER bytes)` pairs.
pub(crate) fn parse_pem_blocks(data: &[u8]) -> PdfResult<Vec<(String, Vec<u8>)>> {
    let text = String::from_utf8_lossy(data);
    let mut blocks = Vec::new();
    let mut current_label: Option<String> = None;
    let mut current_body = String::new();
    for line in text.lines() {
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix("-----BEGIN ") {
            if let Some(label) = rest.strip_suffix("-----") {
                current_label = Some(label.trim().to_string());
                current_body.clear();
            }
            continue;
        }
        if let Some(rest) = trimmed.strip_prefix("-----END ") {
            if let (Some(label), Some(_)) = (current_label.take(), rest.strip_suffix("-----")) {
                let cleaned: String = current_body
                    .chars()
                    .filter(|ch| !ch.is_whitespace())
                    .collect();
                let der = base64::engine::general_purpose::STANDARD
                    .decode(cleaned.as_bytes())
                    .map_err(|error| {
                        PdfError::SignatureError(format!("invalid PEM base64 in {label}: {error}"))
                    })?;
                blocks.push((label.trim().to_string(), der));
            }
            current_body.clear();
            continue;
        }
        if current_label.is_some() {
            current_body.push_str(trimmed);
        }
    }
    Ok(blocks)
}

fn parse_private_key_pem(data: &[u8], password: Option<&str>) -> PdfResult<PrivateKey> {
    let blocks = parse_pem_blocks(data)?;
    for (label, der) in &blocks {
        match label.as_str() {
            "PRIVATE KEY" => return parse_pkcs8_private_key(der),
            "ENCRYPTED PRIVATE KEY" => {
                let password = password.unwrap_or("");
                return parse_encrypted_pkcs8(der, password);
            }
            "RSA PRIVATE KEY" => return parse_rsa_private_der(der),
            "EC PRIVATE KEY" => return parse_ec_private_der(der),
            _ => {}
        }
    }
    // Raw DER fallback.
    if data.first() == Some(&0x30) {
        return parse_pkcs8_private_key(data)
            .or_else(|_| parse_rsa_private_der(data))
            .or_else(|_| parse_ec_private_der(data));
    }
    Err(PdfError::SignatureError(
        "no supported private key found (expected PKCS#8, PKCS#1 or SEC1 PEM)".to_string(),
    ))
}

fn parse_encrypted_pkcs8(der: &[u8], password: &str) -> PdfResult<PrivateKey> {
    let (tlv, _) = asn1::parse_one(der)?;
    let fields = tlv.as_sequence()?;
    let algorithm = fields
        .first()
        .ok_or_else(|| PdfError::SignatureError("encrypted PKCS#8 missing algorithm".to_string()))?;
    let ciphertext = fields
        .get(1)
        .map(|item| item.content)
        .ok_or_else(|| PdfError::SignatureError("encrypted PKCS#8 missing data".to_string()))?;
    let plaintext = super::hash::pbes2_decrypt(algorithm, ciphertext, password)?;
    parse_pkcs8_private_key(&plaintext)
}

/// Parse an unencrypted PKCS#8 `PrivateKeyInfo`.
pub(crate) fn parse_pkcs8_private_key(der: &[u8]) -> PdfResult<PrivateKey> {
    let (tlv, _) = asn1::parse_one(der)?;
    let fields = tlv.as_sequence()?;
    let algorithm = fields
        .get(1)
        .ok_or_else(|| PdfError::SignatureError("PKCS#8 missing algorithm".to_string()))?
        .as_sequence()?;
    let key_oid = algorithm
        .first()
        .and_then(|item| item.as_oid())
        .ok_or_else(|| PdfError::SignatureError("PKCS#8 missing key algorithm OID".to_string()))?;
    let private_key = fields
        .get(2)
        .map(|item| item.content)
        .ok_or_else(|| PdfError::SignatureError("PKCS#8 missing private key bytes".to_string()))?;
    if key_oid == oids::OID_RSA_ENCRYPTION {
        parse_rsa_private_der(private_key)
    } else if key_oid == oids::OID_EC_PUBLIC_KEY {
        // Only P-256 is supported; params carry the named curve.
        let curve = algorithm
            .get(1)
            .and_then(|item| item.as_oid())
            .unwrap_or_default();
        if !curve.is_empty() && curve != oids::OID_PRIME256V1 {
            return Err(PdfError::SignatureError(
                "unsupported EC curve (only P-256 is supported for signing)".to_string(),
            ));
        }
        parse_ec_private_der(private_key)
    } else {
        Err(PdfError::SignatureError(format!(
            "unsupported private key algorithm OID {}",
            asn1::oid_to_string(&key_oid)
        )))
    }
}

/// Parse a PKCS#1 `RSAPrivateKey`.
pub(crate) fn parse_rsa_private_der(der: &[u8]) -> PdfResult<PrivateKey> {
    let (tlv, _) = asn1::parse_one(der)?;
    let fields = tlv.as_sequence()?;
    if fields.len() < 9 {
        return Err(PdfError::SignatureError(
            "invalid RSA private key structure".to_string(),
        ));
    }
    let big = |index: usize| -> BigUint {
        BigUint::from_bytes_be(asn1::integer_magnitude(fields[index].content))
    };
    let n = big(1);
    let e = big(2);
    let d = big(3);
    let p = big(4);
    let q = big(5);
    let key = RsaPrivateKey::from_components(n, e, d, vec![p, q])
        .map_err(|error| PdfError::SignatureError(format!("invalid RSA key: {error}")))?;
    Ok(PrivateKey::Rsa(key))
}

/// Parse a SEC1 `ECPrivateKey` (P-256 only).
pub(crate) fn parse_ec_private_der(der: &[u8]) -> PdfResult<PrivateKey> {
    let (tlv, _) = asn1::parse_one(der)?;
    let fields = tlv.as_sequence()?;
    let scalar = fields
        .iter()
        .find(|item| item.tag == 0x04)
        .map(|item| item.content)
        .ok_or_else(|| PdfError::SignatureError("EC private key missing scalar".to_string()))?;
    if scalar.len() > 32 {
        return Err(PdfError::SignatureError(
            "unsupported EC private key size (only P-256 is supported)".to_string(),
        ));
    }
    let mut padded = [0u8; 32];
    padded[32 - scalar.len()..].copy_from_slice(scalar);
    let field_bytes = p256::FieldBytes::from(padded);
    let key = p256::ecdsa::SigningKey::from_bytes(&field_bytes)
        .map_err(|error| PdfError::SignatureError(format!("invalid P-256 private key: {error}")))?;
    Ok(PrivateKey::EcdsaP256(key))
}

/// Put the certificate matching `key` first (fall back to input order).
fn order_chain_with_signer(mut certs: Vec<Vec<u8>>, key: &PrivateKey) -> Vec<Vec<u8>> {
    if let Some(index) = certs.iter().position(|cert| cert_matches_key(cert, key)) {
        let signer = certs.remove(index);
        certs.insert(0, signer);
    }
    certs
}

fn cert_matches_key(cert_der: &[u8], key: &PrivateKey) -> bool {
    let Ok((_, cert)) = parse_x509_certificate(cert_der) else {
        return false;
    };
    // A fixed digest is enough to pair public/private keys deterministically.
    let digest = DigestAlgorithm::Sha256.hash(b"next-web-pdf-key-match");
    let Ok(signature) = key.sign_digest(DigestAlgorithm::Sha256, &digest) else {
        return false;
    };
    let oid = key.signature_algorithm_oid(DigestAlgorithm::Sha256);
    verify_signature_with_spki(cert.public_key(), oid, DigestAlgorithm::Sha256, &digest, &signature)
        .is_ok()
}

// ---------------------------------------------------------------------------
// Verification
// ---------------------------------------------------------------------------

/// Verify a signature over `digest` using a certificate's public key.
pub(crate) fn verify_signature_with_spki(
    spki: &SubjectPublicKeyInfo<'_>,
    signature_algorithm_oid: &[u8],
    digest_algorithm: DigestAlgorithm,
    digest: &[u8],
    signature: &[u8],
) -> Result<(), String> {
    let parsed = spki
        .parsed()
        .map_err(|error| format!("cannot parse public key: {error}"))?;
    match parsed {
        PublicKey::RSA(rsa_key) => {
            let n = BigUint::from_bytes_be(rsa_key.modulus);
            let e = BigUint::from_bytes_be(rsa_key.exponent);
            let public = RsaPublicKey::new(n, e)
                .map_err(|error| format!("invalid RSA public key: {error}"))?;
            let scheme = match digest_algorithm {
                DigestAlgorithm::Sha1 => Pkcs1v15Sign::new::<Sha1>(),
                DigestAlgorithm::Sha256 => Pkcs1v15Sign::new::<Sha256>(),
                DigestAlgorithm::Sha384 => Pkcs1v15Sign::new::<Sha384>(),
                DigestAlgorithm::Sha512 => Pkcs1v15Sign::new::<Sha512>(),
            };
            public
                .verify(scheme, digest, signature)
                .map_err(|_| "RSA signature mismatch".to_string())
        }
        PublicKey::EC(point) => {
            let verifying_key = p256::ecdsa::VerifyingKey::from_sec1_bytes(point.data())
                .map_err(|_| "unsupported EC public key (only P-256 is supported)".to_string())?;
            use p256::ecdsa::signature::hazmat::PrehashVerifier;
            let signature = p256::ecdsa::Signature::from_der(signature)
                .map_err(|error| format!("invalid ECDSA signature encoding: {error}"))?;
            verifying_key
                .verify_prehash(digest, &signature)
                .map_err(|_| "ECDSA signature mismatch".to_string())
        }
        _ => Err(format!(
            "unsupported public key algorithm (signature OID {})",
            asn1::oid_to_string(signature_algorithm_oid)
        )),
    }
}

/// Verify `signature` over `data` using a certificate's public key.
pub(crate) fn verify_signature_with_cert(
    cert_der: &[u8],
    signature_algorithm_oid: &[u8],
    digest_algorithm: DigestAlgorithm,
    data: &[u8],
    signature: &[u8],
) -> Result<(), String> {
    let (_, cert) = parse_x509_certificate(cert_der)
        .map_err(|error| format!("cannot parse certificate: {error}"))?;
    let digest = digest_algorithm.hash(data);
    verify_signature_with_spki(
        cert.public_key(),
        signature_algorithm_oid,
        digest_algorithm,
        &digest,
        signature,
    )
}

/// Map CMS signature algorithm OIDs to the digest algorithm they imply.
pub(crate) fn digest_from_signature_algorithm(oid: &[u8]) -> Option<DigestAlgorithm> {
    if oid == oids::OID_SHA1_WITH_RSA || oid == oids::OID_SHA1 {
        Some(DigestAlgorithm::Sha1)
    } else if oid == oids::OID_SHA256_WITH_RSA || oid == oids::OID_ECDSA_WITH_SHA256 {
        Some(DigestAlgorithm::Sha256)
    } else if oid == oids::OID_SHA384_WITH_RSA || oid == oids::OID_ECDSA_WITH_SHA384 {
        Some(DigestAlgorithm::Sha384)
    } else if oid == oids::OID_SHA512_WITH_RSA {
        Some(DigestAlgorithm::Sha512)
    } else {
        None
    }
}

