use lopdf::Document;
use std::{
    collections::HashSet,
    path::{Path, PathBuf},
};

#[cfg(feature = "html")]
use crate::html::{HtmlToPdfOptions, render_html_to_document};
#[cfg(feature = "word-convert")]
use crate::operations::{
    pdf_to_word::{PdfToWordOperation, PdfToWordOptions, WordDocument},
    word_to_pdf::{WordToPdfOperation, WordToPdfOptions},
};
use crate::{
    PdfResult,
    operation::{PdfOperation, PdfQuery},
    operations::{
        compress::PdfCompressOperation,
        decrypt::PdfDecryptOperation,
        encrypt::PdfEncryptOperation,
        extract_text::PdfExtractTextOperation,
        merge::PdfMergeOperation,
        pages::{self, PageBoxKind, PdfRect},
        rotate::PdfRotateOperation,
        signature::{
            DigitalSignOptions, DssData, PdfDigitalSignOperation, PdfVisibleSignatureOperation,
            SignatureVerifyOptions, VisibleSignatureOptions,
        },
        split::{PdfSplitOperation, SplitType},
        watermark::{PdfWatermarkOperation, WatermarkLayout, WatermarkType},
    },
};

/// 以后所有功能都挂在这里的最终高层入口
pub struct PdfProcessor {
    pub(crate) doc: Document,
    /// Original file bytes when loaded from a file/bytes; enables incremental updates.
    pub(crate) original_bytes: Option<Vec<u8>>,
}

impl std::fmt::Debug for PdfProcessor {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PdfProcessor")
            .field("pages", &self.doc.get_pages().len())
            .finish_non_exhaustive()
    }
}

impl std::fmt::Display for PdfProcessor {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "PdfProcessor({} pages)", self.doc.get_pages().len())
    }
}

impl PdfProcessor {
    pub fn load<P: AsRef<Path>>(path: P) -> PdfResult<Self> {
        let bytes = std::fs::read(&path)?;
        let doc = Document::load_from(bytes.as_slice())?;
        Ok(Self {
            doc,
            original_bytes: Some(bytes),
        })
    }

    pub fn from_bytes(bytes: &[u8]) -> PdfResult<Self> {
        let doc = Document::load_from(bytes)?;
        Ok(Self {
            doc,
            original_bytes: Some(bytes.to_vec()),
        })
    }

    /// Load a password-protected PDF, decrypting it with `password`.
    pub fn load_with_password<P: AsRef<Path>>(path: P, password: &str) -> PdfResult<Self> {
        let bytes = std::fs::read(&path)?;
        Self::from_bytes_with_password(&bytes, password)
    }

    pub fn from_bytes_with_password(bytes: &[u8], password: &str) -> PdfResult<Self> {
        let doc = Document::load_from_with_options(
            bytes,
            lopdf::LoadOptions::with_password(password),
        )?;
        Ok(Self {
            doc,
            original_bytes: Some(bytes.to_vec()),
        })
    }

    pub fn from_document(doc: Document) -> Self {
        Self {
            doc,
            original_bytes: None,
        }
    }

    pub fn document(&self) -> &Document {
        &self.doc
    }

    pub fn into_document(self) -> Document {
        self.doc
    }

    pub fn merge_files<P: AsRef<Path>>(
        self,
        paths: impl IntoIterator<Item = P>,
    ) -> PdfResult<Self> {
        let docs = paths
            .into_iter()
            .map(Document::load)
            .collect::<Result<Vec<_>, _>>()?;
        self.merge_docs(docs)
    }

    pub fn merge_docs(mut self, docs: Vec<Document>) -> PdfResult<Self> {
        self.doc = PdfMergeOperation { docs }.execute(&mut self.doc)?;
        Ok(self)
    }

    pub fn split(&self, split_type: SplitType) -> PdfResult<Vec<Self>> {
        let mut cloned = self.doc.clone();
        let docs = PdfSplitOperation { split_type }.execute(&mut cloned)?;
        Ok(docs.into_iter().map(Self::from_document).collect())
    }

    pub fn rotate_all(mut self, angle: i64) -> PdfResult<Self> {
        PdfRotateOperation::with_angle(angle).execute(&mut self.doc)?;
        Ok(self)
    }

    pub fn rotate_pages<I>(mut self, pages: I, angle: i64) -> PdfResult<Self>
    where
        I: IntoIterator<Item = u32>,
    {
        let pages = pages.into_iter().collect::<HashSet<_>>();
        PdfRotateOperation::new(angle, pages).execute(&mut self.doc)?;
        Ok(self)
    }

    /// List AcroForm fields with their current values and options.
    pub fn form_fields(&self) -> PdfResult<Vec<crate::operations::forms::FormField>> {
        crate::operations::forms::list_fields(&self.doc)
    }

    /// Fill form fields using typed values.
    pub fn fill_form(
        mut self,
        values: &std::collections::HashMap<String, crate::operations::forms::FieldValue>,
    ) -> PdfResult<Self> {
        crate::operations::forms::fill_form(&mut self.doc, values)?;
        Ok(self)
    }

    /// Fill form fields using plain strings (converted according to the field type).
    pub fn fill_form_text(mut self, values: &[(&str, &str)]) -> PdfResult<Self> {
        crate::operations::forms::fill_form_text(&mut self.doc, values)?;
        Ok(self)
    }

    /// Flatten form fields into page content and remove the AcroForm.
    pub fn flatten_form(mut self) -> PdfResult<Self> {
        crate::operations::forms::flatten_form(&mut self.doc)?;
        Ok(self)
    }

    /// Export current form values as an FDF document.
    pub fn export_fdf(&self) -> PdfResult<Vec<u8>> {
        crate::operations::forms::export_fdf(&self.doc)
    }

    /// Export current form values as XFDF XML.
    pub fn export_xfdf(&self) -> PdfResult<String> {
        crate::operations::forms::export_xfdf(&self.doc)
    }

    /// Import form values from FDF bytes.
    pub fn import_fdf(mut self, fdf: &[u8]) -> PdfResult<Self> {
        crate::operations::forms::import_fdf(&mut self.doc, fdf)?;
        Ok(self)
    }

    /// Import form values from XFDF XML.
    pub fn import_xfdf(mut self, xml: &str) -> PdfResult<Self> {
        crate::operations::forms::import_xfdf(&mut self.doc, xml)?;
        Ok(self)
    }

    // ------------------------------------------------------------------

    /// Set a page boundary box (`MediaBox` / `CropBox` / `BleedBox` / `TrimBox` / `ArtBox`).
    pub fn set_page_box(
        mut self,
        page: u32,
        kind: PageBoxKind,
        rect: PdfRect,
    ) -> PdfResult<Self> {
        pages::set_page_box(&mut self.doc, page, kind, rect)?;
        Ok(self)
    }

    /// Read a page boundary box.
    pub fn page_box(&self, page: u32, kind: PageBoxKind) -> PdfResult<PdfRect> {
        pages::page_box(&self.doc, page, kind)
    }

    /// Reorder pages using 1-based page numbers.
    pub fn reorder_pages(mut self, order: &[u32]) -> PdfResult<Self> {
        pages::reorder_pages(&mut self.doc, order)?;
        Ok(self)
    }

    /// Overlay another document's pages as Form XObjects on top of this document.
    pub fn overlay(mut self, overlay: &Self) -> PdfResult<Self> {
        pages::overlay_pages(&mut self.doc, &overlay.doc)?;
        Ok(self)
    }

    /// Overlay a single page of `overlay` onto a page of this document.
    pub fn overlay_page(
        mut self,
        overlay: &Self,
        target_page: u32,
        overlay_page: u32,
    ) -> PdfResult<Self> {
        pages::overlay_page(&mut self.doc, &overlay.doc, target_page, overlay_page)?;
        Ok(self)
    }

    /// Create a new document arranging this document's pages into a rows x cols grid.
    pub fn n_up(&self, rows: usize, cols: usize) -> PdfResult<Self> {
        let doc = pages::n_up(&self.doc, rows, cols)?;
        Ok(Self::from_document(doc))
    }

    /// Physically remove content intersecting `regions` and paint a white mask over them.
    pub fn redact_regions(self, page: u32, regions: &[PdfRect]) -> PdfResult<Self> {
        self.redact_regions_with_color(page, regions, None)
    }

    /// Like [`Self::redact_regions`] with a custom opaque mask color (0..=1 RGB).
    pub fn redact_regions_with_color(
        mut self,
        page: u32,
        regions: &[PdfRect],
        mask_color: Option<(f32, f32, f32)>,
    ) -> PdfResult<Self> {
        pages::redact_regions(&mut self.doc, page, regions, mask_color)?;
        Ok(self)
    }

    pub fn encrypt<T: Into<String>>(mut self, password: T) -> PdfResult<Self> {
        PdfEncryptOperation::new(password).execute(&mut self.doc)?;
        Ok(self)
    }

    pub fn encrypt_with<T: Into<String>, U: Into<String>>(
        mut self,
        owner_password: T,
        user_password: U,
    ) -> PdfResult<Self> {
        PdfEncryptOperation::with_pairs(owner_password, user_password).execute(&mut self.doc)?;
        Ok(self)
    }

    /// Encrypt with detailed options (algorithm AES-128/AES-256, custom permissions).
    pub fn encrypt_with_options(
        mut self,
        options: crate::operations::encrypt::PdfEncryptOptions,
    ) -> PdfResult<Self> {
        PdfEncryptOperation::with_options(options).execute(&mut self.doc)?;
        Ok(self)
    }

    /// Decrypt the document with `password`.
    ///
    /// When the document was loaded from bytes/a file, the original bytes are re-read
    /// with the password (lopdf requires the password at load time for non-empty user
    /// passwords). Otherwise the in-memory document is decrypted directly.
    pub fn decrypt<T: Into<String>>(mut self, password: T) -> PdfResult<Self> {
        let password = password.into();
        if let Some(bytes) = self.original_bytes.clone() {
            if let Ok(doc) = Document::load_from_with_options(
                bytes.as_slice(),
                lopdf::LoadOptions::with_password(&password),
            ) {
                self.doc = doc;
                return Ok(self);
            }
        }
        PdfDecryptOperation::new(password).execute(&mut self.doc)?;
        Ok(self)
    }

    pub fn compress(mut self) -> PdfResult<Self> {
        PdfCompressOperation::new(true).execute(&mut self.doc)?;
        Ok(self)
    }

    pub fn watermark_text<T, F>(
        mut self,
        content: T,
        font_name: Option<F>,
        font_size: f32,
        color_rgb: (f32, f32, f32),
        layout: WatermarkLayout,
        angle: f64,
        opacity: f32,
    ) -> PdfResult<Self>
    where
        T: Into<String>,
        F: Into<String>,
    {
        PdfWatermarkOperation {
            content: WatermarkType::Text {
                content: content.into(),
                font_name: font_name.map(Into::into),
                font_path: None,
                font_size,
                color_rgb,
            },
            layout,
            angle,
            opacity,
            offset: (0.0, 0.0),
        }
        .execute(&mut self.doc)?;
        Ok(self)
    }

    pub fn watermark_text_with_font_file<T, P>(
        mut self,
        content: T,
        font_path: P,
        font_size: f32,
        color_rgb: (f32, f32, f32),
        layout: WatermarkLayout,
        angle: f64,
        opacity: f32,
    ) -> PdfResult<Self>
    where
        T: Into<String>,
        P: Into<PathBuf>,
    {
        PdfWatermarkOperation {
            content: WatermarkType::Text {
                content: content.into(),
                font_name: None,
                font_path: Some(font_path.into()),
                font_size,
                color_rgb,
            },
            layout,
            angle,
            opacity,
            offset: (0.0, 0.0),
        }
        .execute(&mut self.doc)?;
        Ok(self)
    }

    pub fn watermark_text_at<T, F>(
        self,
        content: T,
        font_name: Option<F>,
        font_size: f32,
        color_rgb: (f32, f32, f32),
        x: f64,
        y: f64,
        angle: f64,
        opacity: f32,
    ) -> PdfResult<Self>
    where
        T: Into<String>,
        F: Into<String>,
    {
        self.watermark_text(
            content,
            font_name,
            font_size,
            color_rgb,
            WatermarkLayout::at(x, y),
            angle,
            opacity,
        )
    }

    pub fn watermark_text_with_font_file_at<T, P>(
        self,
        content: T,
        font_path: P,
        font_size: f32,
        color_rgb: (f32, f32, f32),
        x: f64,
        y: f64,
        angle: f64,
        opacity: f32,
    ) -> PdfResult<Self>
    where
        T: Into<String>,
        P: Into<PathBuf>,
    {
        self.watermark_text_with_font_file(
            content,
            font_path,
            font_size,
            color_rgb,
            WatermarkLayout::at(x, y),
            angle,
            opacity,
        )
    }

    pub fn watermark_image<P: Into<PathBuf>>(
        mut self,
        path: P,
        width: f32,
        height: f32,
        layout: WatermarkLayout,
        angle: f64,
        opacity: f32,
    ) -> PdfResult<Self> {
        PdfWatermarkOperation {
            content: WatermarkType::Image {
                path: path.into(),
                width,
                height,
            },
            layout,
            angle,
            opacity,
            offset: (0.0, 0.0),
        }
        .execute(&mut self.doc)?;
        Ok(self)
    }

    pub fn watermark_image_at<P: Into<PathBuf>>(
        self,
        path: P,
        width: f32,
        height: f32,
        x: f64,
        y: f64,
        angle: f64,
        opacity: f32,
    ) -> PdfResult<Self> {
        self.watermark_image(
            path,
            width,
            height,
            WatermarkLayout::at(x, y),
            angle,
            opacity,
        )
    }

    pub fn add_visible_signature(mut self, options: VisibleSignatureOptions) -> PdfResult<Self> {
        PdfVisibleSignatureOperation::new(options).execute(&mut self.doc)?;
        Ok(self)
    }

    pub fn extract_text(&self) -> PdfResult<String> {
        PdfExtractTextOperation::all_pages().query(&self.doc)
    }

    pub fn extract_text_from_pages<I>(&self, pages: I) -> PdfResult<String>
    where
        I: IntoIterator<Item = u32>,
    {
        PdfExtractTextOperation::from_pages(pages).query(&self.doc)
    }

    /// Extract text with positions, font size, font name and color.
    pub fn extract_text_layout(
        &self,
    ) -> PdfResult<crate::operations::text_layout::ExtractedText> {
        crate::operations::text_layout::extract_text_layout(
            &self.doc,
            &crate::operations::text_layout::TextLayoutOptions::default(),
        )
    }

    /// Extract layout-aware text with options.
    pub fn extract_text_layout_with(
        &self,
        options: crate::operations::text_layout::TextLayoutOptions,
    ) -> PdfResult<crate::operations::text_layout::ExtractedText> {
        crate::operations::text_layout::extract_text_layout(&self.doc, &options)
    }

    /// Extract images, fonts and attachments from the document.
    pub fn extract_resources(
        &self,
    ) -> PdfResult<crate::operations::resources::DocumentResources> {
        crate::operations::resources::extract_resources(&self.doc)
    }

    /// Attach a file to the document (catalog EmbeddedFiles name tree).
    pub fn add_attachment(
        mut self,
        name: &str,
        filename: &str,
        data: &[u8],
        description: Option<&str>,
    ) -> PdfResult<Self> {
        crate::operations::resources::add_attachment(
            &mut self.doc,
            name,
            filename,
            data,
            description,
        )?;
        Ok(self)
    }

    #[cfg(feature = "render")]
    pub fn pdf_to_images(
        &self,
        options: crate::operations::pdf_to_images::PdfToImagesOptions,
    ) -> PdfResult<crate::operations::pdf_to_images::PdfImageSet> {
        crate::operations::pdf_to_images::PdfToImagesOperation::new(options).query(&self.doc)
    }

    #[cfg(feature = "ocr")]
    pub fn ocr(
        &self,
        options: crate::operations::ocr::OcrOptions,
    ) -> PdfResult<crate::operations::ocr::OcrDocument> {
        crate::operations::ocr::PdfOcrOperation::new(options).query(&self.doc)
    }

    pub fn digital_sign(
        mut self,
        options: DigitalSignOptions,
    ) -> PdfResult<crate::operations::signature::SignedPdf> {
        PdfDigitalSignOperation::new(options).execute(&mut self.doc)
    }

    /// Sign the document as an incremental update on top of the original bytes.
    ///
    /// Previously added signatures stay valid because the original bytes are not modified.
    #[cfg(feature = "digital-signature")]
    pub fn digital_sign_incremental(
        &self,
        options: DigitalSignOptions,
    ) -> PdfResult<crate::operations::signature::SignedPdf> {
        let Some(original) = self.original_bytes.as_deref() else {
            return Err(crate::error::pdf_error::PdfError::InvalidArgument(
                "incremental signing requires a document loaded from bytes or a file".to_string(),
            ));
        };
        crate::operations::signature::sign_document_incremental(original, &self.doc, options)
    }

    /// Inspect and verify all signatures in the document.
    pub fn verify_signatures(
        &self,
    ) -> PdfResult<Vec<crate::operations::signature::SignatureInfo>> {
        let bytes = match &self.original_bytes {
            Some(original) => original.clone(),
            None => crate::core::util::document_to_bytes(&self.doc)?,
        };
        crate::operations::signature::verify_signatures(&bytes)
    }

    /// Inspect and verify all signatures with trust anchors and revocation data.
    pub fn verify_signatures_with_options(
        &self,
        options: &SignatureVerifyOptions,
    ) -> PdfResult<Vec<crate::operations::signature::SignatureInfo>> {
        let bytes = match &self.original_bytes {
            Some(original) => original.clone(),
            None => crate::core::util::document_to_bytes(&self.doc)?,
        };
        crate::operations::signature::verify_signatures_with_options(&bytes, options)
    }

    /// Append an RFC 3161 document timestamp (PAdES-LTA) as an incremental update.
    #[cfg(feature = "digital-signature")]
    pub fn add_document_timestamp(
        &self,
        tsa_url: &str,
    ) -> PdfResult<crate::operations::signature::SignedPdf> {
        let base = match &self.original_bytes {
            Some(original) => original.clone(),
            None => crate::core::util::document_to_bytes(&self.doc)?,
        };
        crate::operations::signature::add_document_timestamp(&base, tsa_url, 15)
    }

    /// Embed PAdES validation material (`/DSS` with certs, CRLs, OCSP responses)
    /// as an incremental update, preserving existing signatures.
    #[cfg(feature = "digital-signature")]
    pub fn add_dss(
        &self,
        data: DssData,
    ) -> PdfResult<crate::operations::signature::SignedPdf> {
        let base = match &self.original_bytes {
            Some(original) => original.clone(),
            None => crate::core::util::document_to_bytes(&self.doc)?,
        };
        let bytes = crate::operations::signature::append_dss_to_bytes(&base, &data)?;
        Ok(crate::operations::signature::SignedPdf::new(bytes))
    }

    /// Embed PAdES validation material (requires the `digital-signature` feature).
    #[cfg(not(feature = "digital-signature"))]
    pub fn add_dss(
        &self,
        _data: DssData,
    ) -> PdfResult<crate::operations::signature::SignedPdf> {
        Err(crate::error::pdf_error::PdfError::FeatureDisabled("digital-signature"))
    }

    pub fn save<P: AsRef<Path>>(mut self, path: P) -> PdfResult<()> {
        self.doc.save(path)?;
        Ok(())
    }

    /// Whether original bytes are available (loaded from a file or byte buffer).
    pub fn has_original_bytes(&self) -> bool {
        self.original_bytes.is_some()
    }

    /// Append the current edits as an incremental update to the original bytes.
    ///
    /// The original bytes are preserved verbatim; this keeps existing digital
    /// signatures valid while new revisions are appended.
    pub fn incremental_bytes(&self) -> PdfResult<Vec<u8>> {
        match &self.original_bytes {
            Some(original) => {
                crate::operations::incremental::incremental_bytes(original, &self.doc)
            }
            None => crate::util::document_to_bytes(&self.doc),
        }
    }

    /// Save as an incremental update (see [`Self::incremental_bytes`]).
    pub fn save_incremental<P: AsRef<Path>>(&self, path: P) -> PdfResult<()> {
        let bytes = self.incremental_bytes()?;
        crate::core::util::save_bytes(path, &bytes)
    }

    pub fn into_bytes(self) -> PdfResult<Vec<u8>> {
        crate::util::document_to_bytes(&self.doc)
    }

    /// Serialize the current document to bytes without consuming the processor.
    pub fn to_bytes(&self) -> PdfResult<Vec<u8>> {
        crate::util::document_to_bytes(&self.doc)
    }

    pub fn page_count(&self) -> usize {
        self.doc.get_pages().len()
    }

    #[cfg(feature = "word-convert")]
    pub fn to_word(&self, options: PdfToWordOptions) -> PdfResult<WordDocument> {
        PdfToWordOperation::new(options).query(&self.doc)
    }

    #[cfg(feature = "word-convert")]
    pub fn from_word<P: AsRef<Path>>(path: P, options: WordToPdfOptions) -> PdfResult<Self> {
        let doc = WordToPdfOperation::from_path(path, options).convert()?;
        Ok(Self::from_document(doc))
    }

    #[cfg(feature = "word-convert")]
    pub fn from_word_bytes(bytes: &[u8], options: WordToPdfOptions) -> PdfResult<Self> {
        let doc = WordToPdfOperation::from_bytes(bytes, options).convert()?;
        Ok(Self::from_document(doc))
    }

    /// Render an HTML + CSS document into a PDF.
    ///
    /// See [`HtmlToPdfOptions`] for page setup, margins, headers/footers and fonts.
    #[cfg(feature = "html")]
    pub fn from_html(html: &str, options: HtmlToPdfOptions) -> PdfResult<Self> {
        let doc = render_html_to_document(html, &options)?;
        Ok(Self::from_document(doc))
    }

    /// Render an HTML document directly to PDF bytes.
    #[cfg(feature = "html")]
    pub fn html_to_pdf_bytes(html: &str, options: HtmlToPdfOptions) -> PdfResult<Vec<u8>> {
        let processor = Self::from_html(html, options)?;
        processor.into_bytes()
    }
}
