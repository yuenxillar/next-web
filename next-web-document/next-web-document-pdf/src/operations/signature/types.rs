//! Public types shared by signing and verification (available with or without
//! the `digital-signature` feature).

/// Validation material to embed in the catalog `/DSS` dictionary.
#[derive(Debug, Clone, Default)]
pub struct DssData {
    /// Also collect the signer certificate chains from existing signatures.
    pub include_signature_certs: bool,
    /// Extra X.509 certificates (DER).
    pub certs: Vec<Vec<u8>>,
    /// CRLs (DER).
    pub crls: Vec<Vec<u8>>,
    /// OCSP responses (DER).
    pub ocsp_responses: Vec<Vec<u8>>,
    /// Write per-signature `/VRI` entries keyed by the signature hash.
    pub vri: bool,
}

impl DssData {
    pub fn new() -> Self {
        Self {
            include_signature_certs: true,
            vri: true,
            ..Self::default()
        }
    }

    pub fn with_cert(mut self, cert_der: impl Into<Vec<u8>>) -> Self {
        self.certs.push(cert_der.into());
        self
    }

    pub fn with_crl(mut self, crl_der: impl Into<Vec<u8>>) -> Self {
        self.crls.push(crl_der.into());
        self
    }

    pub fn with_ocsp(mut self, ocsp_der: impl Into<Vec<u8>>) -> Self {
        self.ocsp_responses.push(ocsp_der.into());
        self
    }
}

/// A parsed certificate summary included in a signer chain.
#[derive(Debug, Clone)]
pub struct CertificateInfo {
    pub subject: String,
    pub issuer: String,
    pub serial: String,
    pub not_before: String,
    pub not_after: String,
    pub is_ca: bool,
    pub self_signed: bool,
    pub sha256: String,
}

/// Revocation state of the signer certificate.
#[derive(Debug, Clone, PartialEq, Default)]
pub enum RevocationStatus {
    #[default]
    NotChecked,
    Good,
    Revoked {
        date: Option<String>,
        reason: Option<String>,
    },
    Unknown,
}

/// Information about an RFC 3161 signature timestamp token.
#[derive(Debug, Clone)]
pub struct TimestampInfo {
    pub time: Option<String>,
    pub signer_subject: Option<String>,
    pub valid: bool,
    pub imprint_matches: bool,
    pub error: Option<String>,
}

/// Options for signature verification (trust anchors, revocation material).
#[derive(Debug, Clone)]
pub struct SignatureVerifyOptions {
    /// Trusted root certificates (DER). When empty, chain trust is reported as `None`.
    pub trusted_certs: Vec<Vec<u8>>,
    /// CRLs (DER) used for offline revocation checks.
    pub crls: Vec<Vec<u8>>,
    /// OCSP responses (DER) used for offline revocation checks.
    pub ocsp_responses: Vec<Vec<u8>>,
    /// Check revocation using DSS / options material (and online when enabled).
    pub check_revocation: bool,
    /// Fetch CRLs / OCSP responses over HTTP(S) when missing locally.
    pub online: bool,
    /// Network timeout in seconds.
    pub timeout_secs: u64,
}

impl Default for SignatureVerifyOptions {
    fn default() -> Self {
        Self {
            trusted_certs: Vec::new(),
            crls: Vec::new(),
            ocsp_responses: Vec::new(),
            check_revocation: false,
            online: false,
            timeout_secs: 10,
        }
    }
}

impl SignatureVerifyOptions {
    pub fn with_trusted_certs(mut self, certs: Vec<Vec<u8>>) -> Self {
        self.trusted_certs = certs;
        self
    }

    pub fn with_revocation(mut self) -> Self {
        self.check_revocation = true;
        self
    }
}

/// Verification result for one signature dictionary.
#[derive(Debug, Clone)]
pub struct SignatureInfo {
    pub field_name: Option<String>,
    pub signer_name: Option<String>,
    pub reason: Option<String>,
    pub location: Option<String>,
    /// Raw PDF date string from `/M`.
    pub signing_time: Option<String>,
    pub sub_filter: String,
    /// Parsed `/ByteRange`: `[offset1, length1, offset2, length2]`.
    pub byte_range: Option<[usize; 4]>,
    /// Whether the CMS signature cryptographically verifies against the byte ranges.
    pub valid: bool,
    /// Whether the signed byte ranges cover the whole file outside the Contents entry.
    pub covers_whole_document: bool,
    pub error: Option<String>,

    // Extended verification details
    pub signer_subject: Option<String>,
    pub signer_issuer: Option<String>,
    pub signer_serial: Option<String>,
    pub digest_algorithm: Option<String>,
    pub signature_algorithm: Option<String>,
    pub certificate_chain: Vec<CertificateInfo>,
    /// `Some(true)` anchored in `trusted_certs`, `Some(false)` not anchored,
    /// `None` when no trust anchors were supplied.
    pub chain_trusted: Option<bool>,
    pub chain_error: Option<String>,
    pub revocation: RevocationStatus,
    pub timestamp: Option<TimestampInfo>,
    /// PAdES level: `none`, `B-B`, `B-T`, `B-LT`, `B-LTA` or `DocTimeStamp`.
    pub pades_level: String,
    /// Whether the document contains a `/DSS` security store.
    pub has_dss: bool,
}
