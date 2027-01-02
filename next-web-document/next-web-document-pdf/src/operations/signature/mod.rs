//! Visible stamps, pure-Rust PKCS#7/CMS & PAdES digital signatures, and
//! certificate/revocation verification.

#[cfg(feature = "digital-signature")]
mod asn1;
#[cfg(feature = "digital-signature")]
mod chain;
#[cfg(feature = "digital-signature")]
mod cms;
mod digital;
#[cfg(feature = "digital-signature")]
mod dss;
#[cfg(feature = "digital-signature")]
mod hash;
#[cfg(feature = "digital-signature")]
mod keys;
#[cfg(feature = "digital-signature")]
mod net;
#[cfg(feature = "digital-signature")]
mod oids;
#[cfg(feature = "digital-signature")]
mod pkcs12;
#[cfg(feature = "digital-signature")]
mod timestamp;
mod types;
#[cfg(feature = "digital-signature")]
mod verify;
#[cfg(not(feature = "digital-signature"))]
#[path = "verify_stub.rs"]
mod verify;
mod visible;

pub use digital::{
    DigitalSignOptions, PdfDigitalSignOperation, SignatureCredential, SignatureFormat, SignedPdf,
};
pub use types::{
    CertificateInfo, DssData, RevocationStatus, SignatureInfo, SignatureVerifyOptions,
    TimestampInfo,
};
pub use verify::{verify_signatures, verify_signatures_with_options};
pub use visible::{PdfVisibleSignatureOperation, SignatureRect, VisibleSignatureOptions};

#[cfg(feature = "digital-signature")]
pub(crate) use digital::sign_document_incremental;
#[cfg(feature = "digital-signature")]
pub(crate) use dss::append_dss_to_bytes;
#[cfg(feature = "digital-signature")]
pub(crate) use timestamp::add_document_timestamp;
