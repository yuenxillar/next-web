//! PDF toolkit for the next-web workspace.
//!
//! The crate is organized around a single high level entry point, [`PdfProcessor`],
//! plus low level [`operations`] that can be used directly:
//!
//! - Document assembly & page geometry: merge, split, rotate, compress, encrypt/decrypt
//! - Content extraction & conversion: text extraction, PDF -> DOCX, DOCX -> PDF, PDF -> images, OCR
//! - Stamping: text/image watermarks, visible signatures, PKCS#7 digital signatures
//! - Authoring: HTML + CSS -> PDF (openhtmltopdf style paged media engine, `html` feature)
//!
//! ```no_run
//! use next_web_document_pdf::PdfProcessor;
//!
//! let pdf = PdfProcessor::load("input.pdf")?
//!     .rotate_all(90)?
//!     .compress()?;
//! pdf.save("output.pdf")?;
//! # Ok::<(), next_web_document_pdf::error::pdf_error::PdfError>(())
//! ```
//!
//! HTML to PDF (`html` feature):
//!
//! ```no_run
//! # #[cfg(feature = "html")]
//! {
//! use next_web_document_pdf::{HtmlToPdfOptions, PdfProcessor};
//!
//! let pdf = PdfProcessor::from_html(
//!     "<h1>Hello</h1><p>Generated from <b>HTML</b>.</p>",
//!     HtmlToPdfOptions::default(),
//! ).unwrap();
//! pdf.save("hello.pdf").unwrap();
//! # }
//! ```

pub mod core;
pub mod error;
#[cfg(feature = "html")]
pub mod html;
pub mod operation;
pub mod operations;
pub mod processor;
pub mod util;

pub type PdfResult<T> = std::result::Result<T, crate::error::pdf_error::PdfError>;

pub use operation::{PdfOperation, PdfQuery};
pub use operations::encrypt::{EncryptionAlgorithm, PdfEncryptOptions};
pub use operations::forms::{FieldValue, FormField, FormFieldType};
pub use operations::pages::{PageBoxKind, PdfRect};
pub use operations::signature::{
    CertificateInfo, DssData, RevocationStatus, SignatureFormat, SignatureInfo,
    SignatureVerifyOptions, TimestampInfo, verify_signatures_with_options,
};
#[cfg(feature = "html")]
pub use html::{HeaderFooter, HtmlPageSize, HtmlToPdfOptions, Margins, PageOrientation};
#[cfg(feature = "word-convert")]
pub use operations::{
    pdf_to_word::{EmptyPageBehavior, PdfToWordOptions, WordDocument},
    word_to_pdf::{PdfPageSize, WordInputFormat, WordToPdfOptions},
};
pub use processor::PdfProcessor;
