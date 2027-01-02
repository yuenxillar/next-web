use std::path::{Path, PathBuf};

use lopdf::Document;

#[cfg(feature = "digital-signature")]
use chrono::Utc;
#[cfg(feature = "digital-signature")]
use lopdf::{Dictionary, Object};

use crate::{PdfResult, error::pdf_error::PdfError, operation::PdfOperation};
use crate::operations::signature::types::DssData;

#[derive(Debug, Clone)]
pub enum SignatureCredential {
    /// PKCS#12 bundle (`.p12`/`.pfx`), decrypted with `password`.
    Pkcs12 { path: PathBuf, password: String },
    /// PEM certificate (chain) + private key (PKCS#8, PKCS#1, SEC1 or encrypted PKCS#8).
    Pem {
        cert_path: PathBuf,
        key_path: PathBuf,
        key_password: Option<String>,
    },
}

/// Signature profile (affects `/SubFilter` and PAdES attributes).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SignatureFormat {
    /// `adbe.pkcs7.detached` CMS detached signature.
    #[default]
    Pkcs7Detached,
    /// PAdES baseline B: `ETSI.CAdES.detached` with ESS `signingCertificateV2`.
    PadesBaselineB,
    /// PAdES baseline T: baseline B plus an RFC 3161 signature timestamp
    /// (`tsa_url` required).
    PadesBaselineT,
    /// PAdES baseline LT: PAdES with embedded `/DSS` validation data
    /// (and a signature timestamp when `tsa_url` is configured).
    PadesBaselineLT,
}

impl SignatureFormat {
    pub fn sub_filter(self) -> &'static str {
        match self {
            Self::Pkcs7Detached => "adbe.pkcs7.detached",
            Self::PadesBaselineB | Self::PadesBaselineT | Self::PadesBaselineLT => {
                "ETSI.CAdES.detached"
            }
        }
    }

    pub fn is_pades(self) -> bool {
        !matches!(self, Self::Pkcs7Detached)
    }

    #[allow(dead_code)]
    fn uses_timestamp(self) -> bool {
        matches!(self, Self::PadesBaselineT | Self::PadesBaselineLT)
    }

    #[allow(dead_code)]
    fn embeds_dss(self) -> bool {
        matches!(self, Self::PadesBaselineLT)
    }
}

#[derive(Debug, Clone)]
pub struct DigitalSignOptions {
    pub credential: SignatureCredential,
    pub page: Option<u32>,
    pub reason: Option<String>,
    pub location: Option<String>,
    pub signer_name: Option<String>,
    pub reserve_bytes: usize,
    /// Signature format / SubFilter.
    pub format: SignatureFormat,
    /// RFC 3161 TSA URL used for PAdES-B-T/LT signature timestamps.
    pub tsa_url: Option<String>,
    /// Network timeout (seconds) for TSA requests.
    pub tsa_timeout_secs: u64,
    /// PAdES-LT validation material embedded in `/DSS` (certs, CRLs, OCSP).
    pub dss: Option<DssData>,
}

impl Default for DigitalSignOptions {
    fn default() -> Self {
        Self {
            credential: SignatureCredential::Pkcs12 {
                path: PathBuf::new(),
                password: String::new(),
            },
            page: Some(1),
            reason: None,
            location: None,
            signer_name: None,
            reserve_bytes: 16_384,
            format: SignatureFormat::Pkcs7Detached,
            tsa_url: None,
            tsa_timeout_secs: 15,
            dss: None,
        }
    }
}

/// Result of a digital signature operation (the signed PDF bytes).
#[derive(Debug, Clone)]
pub struct SignedPdf {
    bytes: Vec<u8>,
}

impl SignedPdf {
    pub fn new(bytes: Vec<u8>) -> Self {
        Self { bytes }
    }

    pub fn save<P: AsRef<Path>>(&self, path: P) -> PdfResult<()> {
        crate::core::util::save_bytes(path, &self.bytes)
    }

    pub fn into_bytes(self) -> Vec<u8> {
        self.bytes
    }

    pub fn as_bytes(&self) -> &[u8] {
        &self.bytes
    }
}

pub struct PdfDigitalSignOperation {
    pub options: DigitalSignOptions,
}

impl PdfDigitalSignOperation {
    pub fn new(options: DigitalSignOptions) -> Self {
        Self { options }
    }
}

#[cfg(feature = "digital-signature")]
impl PdfOperation<SignedPdf> for PdfDigitalSignOperation {
    fn execute(self, doc: &mut Document) -> PdfResult<SignedPdf> {
        sign_document(doc, self.options)
    }
}

#[cfg(not(feature = "digital-signature"))]
impl PdfOperation<SignedPdf> for PdfDigitalSignOperation {
    fn execute(self, _doc: &mut Document) -> PdfResult<SignedPdf> {
        let _ = self.options;
        Err(PdfError::FeatureDisabled("digital-signature"))
    }
}

/// Add `/Sig` and widget annotation objects (with placeholder Contents/ByteRange)
/// to `working`.
#[cfg(feature = "digital-signature")]
fn add_signature_objects(
    working: &mut Document,
    options: &DigitalSignOptions,
) -> PdfResult<()> {
    use lopdf::Object::String as PdfString;
    use lopdf::StringFormat;

    let pages = working.get_pages();
    let page_id = options
        .page
        .and_then(|page| pages.get(&page).copied())
        .or_else(|| pages.values().next().copied())
        .ok_or_else(|| PdfError::SignatureError("document has no pages".to_string()))?;

    let placeholder_contents = vec![0u8; options.reserve_bytes];
    let byte_range_placeholder = BYTE_RANGE_PLACEHOLDER.as_bytes().to_vec();

    let signature_id = working.new_object_id();
    let widget_id = working.new_object_id();

    let signature_dict = Dictionary::from_iter(vec![
        ("Type", "Sig".into()),
        ("Filter", "Adobe.PPKLite".into()),
        ("SubFilter", options.format.sub_filter().into()),
        (
            "ByteRange",
            Object::String(byte_range_placeholder, StringFormat::Literal),
        ),
        (
            "Contents",
            PdfString(placeholder_contents, StringFormat::Hexadecimal),
        ),
    ]);

    working
        .objects
        .insert(signature_id, Object::Dictionary(signature_dict));

    let widget_rect = vec![0.into(), 0.into(), 0.into(), 0.into()];
    let widget = Dictionary::from_iter(vec![
        ("Type", "Annot".into()),
        ("Subtype", "Widget".into()),
        ("FT", "Sig".into()),
        ("Rect", Object::Array(widget_rect)),
        ("V", Object::Reference(signature_id)),
        ("T", Object::string_literal("Signature1")),
        ("F", 4.into()),
        ("P", Object::Reference(page_id)),
    ]);
    working
        .objects
        .insert(widget_id, Object::Dictionary(widget));

    {
        let page = working
            .get_object_mut(page_id)
            .and_then(|obj| obj.as_dict_mut())
            .map_err(|e| PdfError::SignatureError(format!("failed to get signature page: {e}")))?;

        match page.get_mut(b"Annots") {
            Ok(Object::Array(annots)) => annots.push(Object::Reference(widget_id)),
            _ => page.set("Annots", Object::Array(vec![Object::Reference(widget_id)])),
        }
    }

    let root_id = working
        .trailer
        .get(b"Root")
        .and_then(|obj| obj.as_reference())
        .map_err(|e| PdfError::SignatureError(format!("missing catalog root: {e}")))?;

    let existing_acro_form_id = working
        .get_object(root_id)
        .and_then(|obj| obj.as_dict())
        .and_then(|catalog| catalog.get(b"AcroForm"))
        .and_then(|obj| obj.as_reference())
        .ok();

    let acro_form_id = if let Some(id) = existing_acro_form_id {
        id
    } else {
        let created_id = working.add_object(Dictionary::from_iter(vec![
            ("SigFlags", 3.into()),
            ("Fields", Object::Array(Vec::new())),
        ]));
        working
            .get_object_mut(root_id)
            .and_then(|obj| obj.as_dict_mut())
            .map_err(|e| PdfError::SignatureError(format!("failed to get catalog: {e}")))?
            .set("AcroForm", Object::Reference(created_id));
        created_id
    };

    {
        let acro_form = working
            .get_object_mut(acro_form_id)
            .and_then(|obj| obj.as_dict_mut())
            .map_err(|e| PdfError::SignatureError(format!("failed to get AcroForm: {e}")))?;

        acro_form.set("SigFlags", 3);
        match acro_form.get_mut(b"Fields") {
            Ok(Object::Array(fields)) => fields.push(Object::Reference(widget_id)),
            _ => acro_form.set("Fields", Object::Array(vec![Object::Reference(widget_id)])),
        }
    }

    if let Some(reason) = options.reason.as_ref() {
        working
            .get_object_mut(signature_id)
            .and_then(|obj| obj.as_dict_mut())?
            .set("Reason", Object::string_literal(reason.clone()));
    }
    if let Some(location) = options.location.as_ref() {
        working
            .get_object_mut(signature_id)
            .and_then(|obj| obj.as_dict_mut())?
            .set("Location", Object::string_literal(location.clone()));
    }
    if let Some(name) = options.signer_name.as_ref() {
        working
            .get_object_mut(signature_id)
            .and_then(|obj| obj.as_dict_mut())?
            .set("Name", Object::string_literal(name.clone()));
    }

    let now = Utc::now();
    working
        .get_object_mut(signature_id)
        .and_then(|obj| obj.as_dict_mut())?
        .set(
            "M",
            Object::string_literal(format!("D:{}", now.format("%Y%m%d%H%M%SZ"))),
        );
    Ok(())
}

#[cfg(feature = "digital-signature")]
fn sign_document(doc: &mut Document, options: DigitalSignOptions) -> PdfResult<SignedPdf> {
    let mut working = doc.clone();
    add_signature_objects(&mut working, &options)?;
    let bytes = crate::core::util::document_to_bytes(&working)?;
    finalize_signature(bytes, &options)
}

/// Add a signature as an incremental update on top of `original` bytes, keeping
/// existing bytes (and therefore previously added signatures) intact.
#[cfg(feature = "digital-signature")]
pub(crate) fn sign_document_incremental(
    original: &[u8],
    doc: &Document,
    options: DigitalSignOptions,
) -> PdfResult<SignedPdf> {
    let mut working = doc.clone();
    add_signature_objects(&mut working, &options)?;
    let bytes = crate::operations::incremental::incremental_bytes(original, &working)?;
    finalize_signature(bytes, &options)
}

#[cfg(feature = "digital-signature")]
fn finalize_signature(mut bytes: Vec<u8>, options: &DigitalSignOptions) -> PdfResult<SignedPdf> {
    use crate::operations::signature::{cms, hash::DigestAlgorithm, keys};

    let contents_marker = format!("<{}>", "00".repeat(options.reserve_bytes));
    let contents_range = find_marker_range(&bytes, &contents_marker)
        .ok_or_else(|| PdfError::SignatureError("signature placeholder not found".to_string()))?;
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
    if byte_range_string.len() > BYTE_RANGE_PLACEHOLDER.len() {
        return Err(PdfError::SignatureError(
            "byte range placeholder is too small".to_string(),
        ));
    }

    overwrite_marker(
        &mut bytes,
        byte_range_pos.start,
        BYTE_RANGE_PLACEHOLDER.len(),
        &byte_range_string,
    );

    let signed_payload = [&bytes[..contents_range.start], &bytes[contents_range.end..]].concat();

    let credential = keys::load_credential(&options.credential)?;
    let pades = options.format.is_pades();
    let digest_algorithm = DigestAlgorithm::Sha256;
    let signing_time = Utc::now();
    let builder = cms::CmsBuilder::new(
        &signed_payload,
        &credential,
        pades,
        signing_time,
        digest_algorithm,
    )?;

    let timestamp_token = if options.format.uses_timestamp() {
        let tsa_url = options.tsa_url.as_deref().filter(|url| !url.trim().is_empty());
        match tsa_url {
            Some(tsa_url) => {
                let signature_digest = digest_algorithm.hash(builder.signature());
                let request = cms::build_timestamp_request(digest_algorithm, &signature_digest);
                let response = crate::operations::signature::net::http_post(
                    tsa_url,
                    "application/timestamp-query",
                    &request,
                    options.tsa_timeout_secs,
                )?;
                let token = cms::parse_timestamp_response(&response)?;
                let verification = cms::verify_timestamp_token(&token, builder.signature());
                if !verification.valid {
                    return Err(PdfError::SignatureError(format!(
                        "TSA returned an invalid timestamp token: {}",
                        verification
                            .error
                            .unwrap_or_else(|| "unknown error".to_string())
                    )));
                }
                Some(token)
            }
            None if matches!(options.format, SignatureFormat::PadesBaselineT) => {
                return Err(PdfError::SignatureError(
                    "PAdES-B-T requires `tsa_url` for the RFC 3161 timestamp".to_string(),
                ));
            }
            None => None,
        }
    } else {
        None
    };

    finish_with_signature(
        bytes,
        &builder,
        timestamp_token.as_deref(),
        &credential,
        options,
    )
}

#[cfg(feature = "digital-signature")]
fn finish_with_signature(
    mut bytes: Vec<u8>,
    builder: &crate::operations::signature::cms::CmsBuilder,
    timestamp_token: Option<&[u8]>,
    credential: &crate::operations::signature::keys::LoadedCredential,
    options: &DigitalSignOptions,
) -> PdfResult<SignedPdf> {
    use crate::operations::signature::dss;

    let der = builder.finish(timestamp_token);
    let signature_hex = hex::encode(&der);
    let max_hex_len = options.reserve_bytes * 2;
    if signature_hex.len() > max_hex_len {
        return Err(PdfError::SignatureError(format!(
            "signature payload exceeds reserved size: {} > {}",
            signature_hex.len(),
            max_hex_len
        )));
    }

    let contents_marker = format!("<{}>", "00".repeat(options.reserve_bytes));
    let contents_range = find_marker_range(&bytes, &contents_marker)
        .ok_or_else(|| PdfError::SignatureError("signature placeholder not found".to_string()))?;
    let padded_hex = format!("{signature_hex:0<max_hex_len$}");
    overwrite_marker(
        &mut bytes,
        contents_range.start + 1,
        max_hex_len,
        &padded_hex,
    );

    // PAdES-LT: append `/DSS` validation data (defaults to the signer chain).
    let dss_data: Option<DssData> = match (&options.dss, options.format.embeds_dss()) {
        (Some(data), _) => Some(data.clone()),
        (None, true) => {
            let mut data = DssData::new();
            for cert in credential.chain() {
                data.certs.push(cert.clone());
            }
            Some(data)
        }
        (None, false) => None,
    };
    if let Some(mut dss_data) = dss_data {
        if dss_data.include_signature_certs && dss_data.certs.is_empty() {
            for cert in credential.chain() {
                dss_data.certs.push(cert.clone());
            }
        }
        let vri_hash = dss::signature_vri_hash(&der);
        bytes = dss::append_dss_incremental(&bytes, &dss_data, &[vri_hash])?;
    }

    Ok(SignedPdf::new(bytes))
}

#[cfg(feature = "digital-signature")]
pub(crate) fn find_marker_range(bytes: &[u8], marker: &str) -> Option<std::ops::Range<usize>> {
    let marker = marker.as_bytes();
    bytes
        .windows(marker.len())
        .position(|window| window == marker)
        .map(|start| start..start + marker.len())
}

#[cfg(feature = "digital-signature")]
pub(crate) fn overwrite_marker(bytes: &mut [u8], start: usize, len: usize, replacement: &str) {
    let mut padded = replacement.as_bytes().to_vec();
    if padded.len() < len {
        padded.extend(std::iter::repeat_n(b' ', len - padded.len()));
    }
    bytes[start..start + len].copy_from_slice(&padded[..len]);
}

#[cfg(feature = "digital-signature")]
pub(crate) const BYTE_RANGE_PLACEHOLDER: &str = "[0000000000 0000000000 0000000000 0000000000]";
