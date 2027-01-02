//! Minimal DER encoder/decoder used by CMS, PKCS#12, PKCS#8 and OCSP.
//!
//! Only the subset needed by the signature subsystem is implemented. It keeps
//! the dependency footprint small and gives us exact control over the DER bytes
//! that are signed (which is essential for CMS `signedAttrs`).

use crate::{PdfResult, error::pdf_error::PdfError};

pub(crate) fn error(message: impl Into<String>) -> PdfError {
    PdfError::SignatureError(message.into())
}

pub(crate) fn der_err<T>(message: impl Into<String>) -> PdfResult<T> {
    Err(error(message))
}

// ---------------------------------------------------------------------------
// Encoding
// ---------------------------------------------------------------------------

/// Encode a tag-length-value triple.
pub(crate) fn tlv(tag: u8, content: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(content.len() + 6);
    out.push(tag);
    encode_length(content.len(), &mut out);
    out.extend_from_slice(content);
    out
}

fn encode_length(length: usize, out: &mut Vec<u8>) {
    if length < 0x80 {
        out.push(length as u8);
        return;
    }
    let mut bytes = Vec::new();
    let mut value = length;
    while value > 0 {
        bytes.push((value & 0xFF) as u8);
        value >>= 8;
    }
    bytes.reverse();
    out.push(0x80 | bytes.len() as u8);
    out.extend_from_slice(&bytes);
}

pub(crate) fn sequence(parts: &[Vec<u8>]) -> Vec<u8> {
    let mut content = Vec::new();
    for part in parts {
        content.extend_from_slice(part);
    }
    tlv(0x30, &content)
}

pub(crate) fn set(parts: &[Vec<u8>]) -> Vec<u8> {
    let mut sorted: Vec<&Vec<u8>> = parts.iter().collect();
    sorted.sort();
    let mut content = Vec::new();
    for part in sorted {
        content.extend_from_slice(part);
    }
    tlv(0x31, &content)
}

pub(crate) fn set_unsorted(parts: &[Vec<u8>]) -> Vec<u8> {
    let mut content = Vec::new();
    for part in parts {
        content.extend_from_slice(part);
    }
    tlv(0x31, &content)
}

pub(crate) fn explicit(tag_number: u8, inner: &[u8]) -> Vec<u8> {
    tlv(0xA0 | tag_number, inner)
}

/// `[n] IMPLICIT` constructed context-specific tag (used for set-like fields
/// such as `signedAttrs`, `certificates` and `unsignedAttrs`).
pub(crate) fn implicit_context(tag_number: u8, content: &[u8]) -> Vec<u8> {
    tlv(0xA0 | tag_number, content)
}

pub(crate) fn integer_u64(value: u64) -> Vec<u8> {
    let bytes = value.to_be_bytes();
    let start = bytes.iter().position(|byte| *byte != 0).unwrap_or(7);
    let mut content = bytes[start..].to_vec();
    if content[0] & 0x80 != 0 {
        content.insert(0, 0);
    }
    tlv(0x02, &content)
}

/// Encode a positive integer from big-endian magnitude bytes.
pub(crate) fn integer_positive(magnitude: &[u8]) -> Vec<u8> {
    let start = magnitude
        .iter()
        .position(|byte| *byte != 0)
        .unwrap_or(magnitude.len().saturating_sub(1));
    let mut content = magnitude[start..].to_vec();
    if content.is_empty() {
        content.push(0);
    }
    if content[0] & 0x80 != 0 {
        content.insert(0, 0);
    }
    tlv(0x02, &content)
}

pub(crate) fn octet_string(bytes: &[u8]) -> Vec<u8> {
    tlv(0x04, bytes)
}

pub(crate) fn null() -> Vec<u8> {
    tlv(0x05, &[])
}

pub(crate) fn boolean(value: bool) -> Vec<u8> {
    tlv(0x01, &[if value { 0xFF } else { 0x00 }])
}

/// Encode an OID from its DER content bytes (the bytes after the tag/length).
pub(crate) fn oid(content: &[u8]) -> Vec<u8> {
    tlv(0x06, content)
}

pub(crate) fn utc_time(time: chrono::DateTime<chrono::Utc>) -> Vec<u8> {
    let text = time.format("%y%m%d%H%M%SZ").to_string();
    tlv(0x17, text.as_bytes())
}

/// AlgorithmIdentifier with optional parameters (already-encoded DER).
pub(crate) fn algorithm_identifier(oid_content: &[u8], parameters: Option<Vec<u8>>) -> Vec<u8> {
    let mut parts = vec![oid(oid_content)];
    if let Some(parameters) = parameters {
        parts.push(parameters);
    }
    sequence(&parts)
}

// ---------------------------------------------------------------------------
// Decoding
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy)]
pub(crate) struct Tlv<'a> {
    pub tag: u8,
    /// Raw complete TLV bytes (header + content).
    pub raw: &'a [u8],
    /// Value bytes only.
    pub content: &'a [u8],
}

impl<'a> Tlv<'a> {
    pub fn children(&self) -> PdfResult<Vec<Tlv<'a>>> {
        parse_all(self.content)
    }

    pub fn as_sequence(&self) -> PdfResult<Vec<Tlv<'a>>> {
        if self.tag != 0x30 {
            return der_err(format!("expected SEQUENCE (0x30), got 0x{:02X}", self.tag));
        }
        self.children()
    }

    pub fn as_string(&self) -> Option<String> {
        match self.tag {
            0x0C | 0x13 | 0x14 | 0x16 | 0x17 | 0x18 | 0x1A => {
                Some(String::from_utf8_lossy(self.content).into_owned())
            }
            _ => None,
        }
    }

    pub fn as_oid(&self) -> Option<Vec<u8>> {
        if self.tag == 0x06 {
            Some(self.content.to_vec())
        } else {
            None
        }
    }
}

/// Parse every TLV in a concatenated DER buffer.
pub(crate) fn parse_all(mut input: &[u8]) -> PdfResult<Vec<Tlv<'_>>> {
    let mut result = Vec::new();
    while !input.is_empty() {
        if input.len() < 2 {
            return der_err("truncated DER element");
        }
        let tag = input[0];
        let length_byte = input[1];
        let (header_len, content_len) = if length_byte & 0x80 == 0 {
            (2usize, length_byte as usize)
        } else {
            let count = (length_byte & 0x7F) as usize;
            if count == 0 || count > 4 || input.len() < 2 + count {
                return der_err("invalid DER length");
            }
            let mut value = 0usize;
            for byte in &input[2..2 + count] {
                value = (value << 8) | usize::from(*byte);
            }
            (2 + count, value)
        };
        let total = header_len
            .checked_add(content_len)
            .ok_or_else(|| error("DER length overflow"))?;
        if input.len() < total {
            return der_err("truncated DER content");
        }
        result.push(Tlv {
            tag,
            raw: &input[..total],
            content: &input[header_len..total],
        });
        input = &input[total..];
    }
    Ok(result)
}

/// Parse exactly one TLV and return it together with the remaining input.
pub(crate) fn parse_one(input: &[u8]) -> PdfResult<(Tlv<'_>, &[u8])> {
    if input.len() < 2 {
        return der_err("truncated DER element");
    }
    let length_byte = input[1];
    let (header_len, content_len) = if length_byte & 0x80 == 0 {
        (2usize, length_byte as usize)
    } else {
        let count = (length_byte & 0x7F) as usize;
        if count == 0 || count > 4 || input.len() < 2 + count {
            return der_err("invalid DER length");
        }
        let mut value = 0usize;
        for byte in &input[2..2 + count] {
            value = (value << 8) | usize::from(*byte);
        }
        (2 + count, value)
    };
    let total = header_len
        .checked_add(content_len)
        .ok_or_else(|| error("DER length overflow"))?;
    if input.len() < total {
        return der_err("truncated DER content");
    }
    Ok((
        Tlv {
            tag: input[0],
            raw: &input[..total],
            content: &input[header_len..total],
        },
        &input[total..],
    ))
}

/// Decode a DER OID value into dotted notation.
pub(crate) fn oid_to_string(content: &[u8]) -> String {
    if content.is_empty() {
        return String::new();
    }
    let first = content[0];
    let mut parts = vec![(first / 40).to_string(), (first % 40).to_string()];
    let mut value: u64 = 0;
    for byte in &content[1..] {
        value = (value << 7) | u64::from(byte & 0x7F);
        if byte & 0x80 == 0 {
            parts.push(value.to_string());
            value = 0;
        }
    }
    parts.join(".")
}

/// Unsigned big-endian value of an INTEGER content slice.
pub(crate) fn integer_magnitude(content: &[u8]) -> &[u8] {
    let start = content.iter().position(|byte| *byte != 0).unwrap_or(content.len());
    &content[start..]
}

