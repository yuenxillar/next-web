//! Hash/HMAC/PBKDF2/AES-CBC helpers used by CMS, PKCS#12 and PBES2.

use aes::cipher::{BlockDecrypt, KeyInit};
use aes::{Aes128, Aes192, Aes256};
use hmac::{Hmac, Mac};
use sha1::Sha1;
use sha2::{Digest, Sha256, Sha384, Sha512};

use super::{asn1, oids};
use crate::{PdfResult, error::pdf_error::PdfError};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DigestAlgorithm {
    Sha1,
    Sha256,
    Sha384,
    Sha512,
}

impl DigestAlgorithm {
    pub fn oid_content(self) -> &'static [u8] {
        match self {
            Self::Sha1 => oids::OID_SHA1,
            Self::Sha256 => oids::OID_SHA256,
            Self::Sha384 => oids::OID_SHA384,
            Self::Sha512 => oids::OID_SHA512,
        }
    }

    pub fn from_oid(content: &[u8]) -> Option<Self> {
        if content == oids::OID_SHA1 {
            Some(Self::Sha1)
        } else if content == oids::OID_SHA256 {
            Some(Self::Sha256)
        } else if content == oids::OID_SHA384 {
            Some(Self::Sha384)
        } else if content == oids::OID_SHA512 {
            Some(Self::Sha512)
        } else {
            None
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Sha1 => "SHA-1",
            Self::Sha256 => "SHA-256",
            Self::Sha384 => "SHA-384",
            Self::Sha512 => "SHA-512",
        }
    }

    pub fn digest_size(self) -> usize {
        match self {
            Self::Sha1 => 20,
            Self::Sha256 => 32,
            Self::Sha384 => 48,
            Self::Sha512 => 64,
        }
    }

    fn block_size(self) -> usize {
        match self {
            Self::Sha1 | Self::Sha256 => 64,
            Self::Sha384 | Self::Sha512 => 128,
        }
    }

    pub fn hash(self, data: &[u8]) -> Vec<u8> {
        match self {
            Self::Sha1 => Sha1::digest(data).to_vec(),
            Self::Sha256 => Sha256::digest(data).to_vec(),
            Self::Sha384 => Sha384::digest(data).to_vec(),
            Self::Sha512 => Sha512::digest(data).to_vec(),
        }
    }

    pub fn hmac(self, key: &[u8], data: &[u8]) -> Vec<u8> {
        match self {
            Self::Sha1 => {
                let mut mac = <Hmac<Sha1> as Mac>::new_from_slice(key).expect("HMAC key");
                mac.update(data);
                mac.finalize().into_bytes().to_vec()
            }
            Self::Sha256 => {
                let mut mac = <Hmac<Sha256> as Mac>::new_from_slice(key).expect("HMAC key");
                mac.update(data);
                mac.finalize().into_bytes().to_vec()
            }
            Self::Sha384 => {
                let mut mac = <Hmac<Sha384> as Mac>::new_from_slice(key).expect("HMAC key");
                mac.update(data);
                mac.finalize().into_bytes().to_vec()
            }
            Self::Sha512 => {
                let mut mac = <Hmac<Sha512> as Mac>::new_from_slice(key).expect("HMAC key");
                mac.update(data);
                mac.finalize().into_bytes().to_vec()
            }
        }
    }

    pub fn from_hmac_oid(content: &[u8]) -> Option<Self> {
        if content == oids::OID_HMAC_SHA1 {
            Some(Self::Sha1)
        } else if content == oids::OID_HMAC_SHA256 {
            Some(Self::Sha256)
        } else if content == oids::OID_HMAC_SHA384 {
            Some(Self::Sha384)
        } else if content == oids::OID_HMAC_SHA512 {
            Some(Self::Sha512)
        } else {
            None
        }
    }
}

/// PBKDF2-HMAC (RFC 8018) with an arbitrary PRF digest.
pub(crate) fn pbkdf2(
    prf: DigestAlgorithm,
    password: &[u8],
    salt: &[u8],
    iterations: u32,
    key_len: usize,
) -> Vec<u8> {
    let mut output = Vec::with_capacity(key_len);
    let mut block_index: u32 = 1;
    while output.len() < key_len {
        let mut block_input = Vec::with_capacity(salt.len() + 4);
        block_input.extend_from_slice(salt);
        block_input.extend_from_slice(&block_index.to_be_bytes());
        let mut u = prf.hmac(password, &block_input);
        let mut t = u.clone();
        for _ in 1..iterations.max(1) {
            u = prf.hmac(password, &u);
            for (slot, byte) in t.iter_mut().zip(u.iter()) {
                *slot ^= *byte;
            }
        }
        output.extend_from_slice(&t);
        block_index += 1;
    }
    output.truncate(key_len);
    output
}

/// PKCS#12 key derivation (RFC 7292 Appendix B).
///
/// `id` is 1 for encryption keys, 2 for IVs and 3 for MAC keys.
pub(crate) fn pkcs12_kdf(
    hash: DigestAlgorithm,
    id: u8,
    password: &str,
    salt: &[u8],
    iterations: u32,
    key_len: usize,
) -> Vec<u8> {
    let v = hash.block_size();
    let u = hash.digest_size();
    let password_bytes = pkcs12_password_bytes(password);
    let d = vec![id; v];
    let s = repeat_to_multiple(salt, v);
    let p = repeat_to_multiple(&password_bytes, v);
    let mut i_block = Vec::with_capacity(s.len() + p.len());
    i_block.extend_from_slice(&s);
    i_block.extend_from_slice(&p);

    let mut output = Vec::with_capacity(key_len + u);
    while output.len() < key_len {
        // A = H^iterations(D || I) using the plain hash (not HMAC).
        let mut input = Vec::with_capacity(d.len() + i_block.len());
        input.extend_from_slice(&d);
        input.extend_from_slice(&i_block);
        let mut a = hash.hash(&input);
        for _ in 1..iterations.max(1) {
            a = hash.hash(&a);
        }
        output.extend_from_slice(&a);
        let needed = key_len + (v - 1);
        if output.len() >= needed {
            break;
        }
        // B = A repeated to fill one v-byte block.
        let mut b_block = Vec::with_capacity(v);
        while b_block.len() < v {
            let take = (v - b_block.len()).min(a.len());
            b_block.extend_from_slice(&a[..take]);
        }
        // I_j = (I_j + B + 1) mod 2^(8v)
        let mut next = Vec::with_capacity(i_block.len());
        for chunk in i_block.chunks(v) {
            let mut block = vec![0u8; v];
            let mut carry: u16 = 1;
            for index in (0..v).rev() {
                let a = *chunk.get(index).unwrap_or(&0) as u16;
                let b = *b_block.get(index).unwrap_or(&0) as u16;
                let value = a + b + carry;
                block[index] = (value & 0xFF) as u8;
                carry = value >> 8;
            }
            next.extend_from_slice(&block);
        }
        i_block = next;
    }
    output.truncate(key_len);
    output
}

fn pkcs12_password_bytes(password: &str) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(password.len() * 2 + 2);
    for unit in password.encode_utf16() {
        bytes.extend_from_slice(&unit.to_be_bytes());
    }
    bytes.extend_from_slice(&[0, 0]);
    bytes
}

fn repeat_to_multiple(data: &[u8], multiple: usize) -> Vec<u8> {
    if data.is_empty() {
        return Vec::new();
    }
    let target = ((data.len() + multiple - 1) / multiple) * multiple;
    let mut out = Vec::with_capacity(target);
    while out.len() < target {
        let take = (target - out.len()).min(data.len());
        out.extend_from_slice(&data[..take]);
    }
    out
}

/// Decrypt AES-CBC with PKCS#7 padding.
pub(crate) fn aes_cbc_decrypt(key: &[u8], iv: &[u8], data: &[u8]) -> PdfResult<Vec<u8>> {
    if data.is_empty() || data.len() % 16 != 0 || iv.len() != 16 {
        return Err(PdfError::SignatureError(
            "invalid AES-CBC ciphertext or IV length".to_string(),
        ));
    }
    let mut previous = [0u8; 16];
    previous.copy_from_slice(iv);
    let mut output = Vec::with_capacity(data.len());
    match key.len() {
        16 => decrypt_blocks::<Aes128>(key, &mut previous, data, &mut output),
        24 => decrypt_blocks::<Aes192>(key, &mut previous, data, &mut output),
        32 => decrypt_blocks::<Aes256>(key, &mut previous, data, &mut output),
        _ => {
            return Err(PdfError::SignatureError(format!(
                "unsupported AES key length {}",
                key.len()
            )));
        }
    }
    let pad = *output
        .last()
        .ok_or_else(|| PdfError::SignatureError("empty AES plaintext".to_string()))? as usize;
    if pad == 0 || pad > 16 || pad > output.len() {
        return Err(PdfError::SignatureError(
            "invalid PKCS#7 padding while decrypting".to_string(),
        ));
    }
    for byte in &output[output.len() - pad..] {
        if *byte as usize != pad {
            return Err(PdfError::SignatureError(
                "invalid PKCS#7 padding while decrypting".to_string(),
            ));
        }
    }
    output.truncate(output.len() - pad);
    Ok(output)
}

fn decrypt_blocks<C: BlockDecrypt + KeyInit>(
    key: &[u8],
    previous: &mut [u8; 16],
    data: &[u8],
    output: &mut Vec<u8>,
) {
    let cipher = C::new_from_slice(key).expect("AES key length checked");
    let mut block = aes::cipher::generic_array::GenericArray::default();
    for chunk in data.chunks_exact(16) {
        block.copy_from_slice(chunk);
        cipher.decrypt_block(&mut block);
        for index in 0..16 {
            output.push(block[index] ^ previous[index]);
            previous[index] = chunk[index];
        }
    }
}

/// Parse a PBES2 `AlgorithmIdentifier` and decrypt `ciphertext` with `password`.
pub(crate) fn pbes2_decrypt(algorithm: &asn1::Tlv<'_>, ciphertext: &[u8], password: &str) -> PdfResult<Vec<u8>> {
    let fields = algorithm.as_sequence()?;
    let oid = fields
        .first()
        .and_then(|tlv| tlv.as_oid())
        .ok_or_else(|| PdfError::SignatureError("missing PBES2 algorithm OID".to_string()))?;
    if oid != oids::OID_PBES2 {
        if oid == oids::OID_PBE_SHA1_3DES || oid == oids::OID_PBE_SHA1_RC2_40 {
            return Err(PdfError::SignatureError(
                "legacy PKCS#12 encryption (3DES/RC2) is not supported; re-export with AES-256-CBC"
                    .to_string(),
            ));
        }
        return Err(PdfError::SignatureError(
            "unsupported password-based encryption algorithm".to_string(),
        ));
    }
    let params = fields
        .get(1)
        .ok_or_else(|| PdfError::SignatureError("missing PBES2 parameters".to_string()))?;
    let params_items = params.as_sequence()?;
    let kdf = params_items
        .first()
        .ok_or_else(|| PdfError::SignatureError("missing PBKDF2 algorithm".to_string()))?;
    let scheme = params_items
        .get(1)
        .ok_or_else(|| PdfError::SignatureError("missing encryption scheme".to_string()))?;

    let kdf_fields = kdf.as_sequence()?;
    let kdf_oid = kdf_fields
        .first()
        .and_then(|tlv| tlv.as_oid())
        .ok_or_else(|| PdfError::SignatureError("missing KDF OID".to_string()))?;
    if kdf_oid != oids::OID_PBKDF2 {
        return Err(PdfError::SignatureError(
            "unsupported PBES2 key derivation function (only PBKDF2 is supported)".to_string(),
        ));
    }
    let kdf_params = kdf_fields
        .get(1)
        .ok_or_else(|| PdfError::SignatureError("missing PBKDF2 parameters".to_string()))?
        .as_sequence()?;
    let salt = kdf_params
        .first()
        .map(|tlv| tlv.content)
        .ok_or_else(|| PdfError::SignatureError("missing PBKDF2 salt".to_string()))?;
    let iterations = kdf_params
        .get(1)
        .and_then(|tlv| (tlv.tag == 0x02).then(|| asn1::integer_magnitude(tlv.content)))
        .map(bytes_to_u32)
        .ok_or_else(|| PdfError::SignatureError("missing PBKDF2 iterations".to_string()))?;
    let mut prf = DigestAlgorithm::Sha1;
    let mut explicit_key_len: Option<usize> = None;
    for item in kdf_params.iter().skip(2) {
        if item.tag == 0x02 {
            explicit_key_len = Some(asn1::integer_magnitude(item.content).iter().fold(0usize, |acc, b| (acc << 8) | *b as usize));
        } else if item.tag == 0x30 {
            if let Some(prf_oid) = item
                .as_sequence()?
                .first()
                .and_then(|tlv| tlv.as_oid())
            {
                prf = DigestAlgorithm::from_hmac_oid(&prf_oid).ok_or_else(|| {
                    PdfError::SignatureError("unsupported PBKDF2 PRF".to_string())
                })?;
            }
        }
    }

    let scheme_fields = scheme.as_sequence()?;
    let scheme_oid = scheme_fields
        .first()
        .and_then(|tlv| tlv.as_oid())
        .ok_or_else(|| PdfError::SignatureError("missing cipher OID".to_string()))?;
    let key_len = if scheme_oid == oids::OID_AES128_CBC {
        16
    } else if scheme_oid == oids::OID_AES192_CBC {
        24
    } else if scheme_oid == oids::OID_AES256_CBC {
        32
    } else {
        return Err(PdfError::SignatureError(
            "unsupported PBES2 cipher (only AES-CBC is supported)".to_string(),
        ));
    };
    let key_len = explicit_key_len.map(|len| len.min(key_len)).unwrap_or(key_len);
    let iv = scheme_fields
        .get(1)
        .map(|tlv| tlv.content)
        .ok_or_else(|| PdfError::SignatureError("missing AES IV".to_string()))?;
    let key = pbkdf2(prf, password.as_bytes(), salt, iterations, key_len);
    aes_cbc_decrypt(&key, iv, ciphertext)
}

pub(crate) fn bytes_to_u32(bytes: &[u8]) -> u32 {
    let mut value = 0u32;
    for byte in bytes {
        value = value.wrapping_shl(8) | u32::from(*byte);
    }
    value
}
