use lopdf::Document;

use crate::error::pdf_error::PdfError;

/// A mutating PDF operation.
pub trait PdfOperation<T> {
    /// Run the operation against `doc`, mutating it in place.
    fn execute(self, doc: &mut Document) -> Result<T, PdfError>;
}

/// A read-only query against a PDF document.
pub trait PdfQuery<T> {
    /// Run the query without mutating `doc`.
    fn query(&self, doc: &Document) -> Result<T, PdfError>;
}
