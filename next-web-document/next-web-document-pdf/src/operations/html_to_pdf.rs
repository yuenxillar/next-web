//! HTML to PDF operation wrapper.

use lopdf::Document;

use crate::{
    PdfResult,
    core::util::document_to_bytes,
    html::{self, HtmlToPdfOptions},
};

/// Convert an HTML string into a PDF document.
pub struct HtmlToPdfOperation {
    pub html: String,
    pub options: HtmlToPdfOptions,
}

impl HtmlToPdfOperation {
    pub fn new(html: impl Into<String>, options: HtmlToPdfOptions) -> Self {
        Self {
            html: html.into(),
            options,
        }
    }

    /// Render the HTML into a `lopdf::Document`.
    pub fn render(&self) -> PdfResult<Document> {
        html::render_html_to_document(&self.html, &self.options)
    }

    /// Render the HTML into raw PDF bytes.
    pub fn convert(&self) -> PdfResult<Vec<u8>> {
        let document = self.render()?;
        document_to_bytes(&document)
    }
}
