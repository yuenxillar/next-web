use thiserror::Error;

/// Errors returned by PDF operations.
#[derive(Error, Debug)]
pub enum PdfError {
    #[error("IO error: {0}")]
    Io(#[from] std::io::Error),
    #[error("PDF error: {0}")]
    Lopdf(#[from] lopdf::Error),
    #[error("Invalid page number: {0}")]
    InvalidPageNumber(u32),
    #[error("Custom error: {0}")]
    Custom(String),
    #[error("Operation failed: {0}")]
    Operation(String),
    #[error("Analysis error: {0}")]
    AnalysisError(String),
    #[error("Invalid argument: {0}")]
    InvalidArgument(String),
    #[error("Feature not enabled: {0}")]
    FeatureDisabled(&'static str),
    #[error("Missing runtime dependency: {0}")]
    RuntimeDependencyMissing(String),
    #[error("Render error: {0}")]
    RenderError(String),
    #[error("OCR error: {0}")]
    OcrError(String),
    #[error("Signature error: {0}")]
    SignatureError(String),
    #[error("Unsupported Word format: {0}")]
    UnsupportedWordFormat(String),
    #[error("Word parse failed: {0}")]
    WordParseFailed(String),
    #[error("Unsupported Word element: {0}")]
    WordElementUnsupported(String),
    #[error("Word conversion failed: {0}")]
    WordConversionFailed(String),
    #[error("HTML parse error: {0}")]
    HtmlParse(String),
    #[error("HTML layout error: {0}")]
    HtmlLayout(String),
    #[error("Font error: {0}")]
    Font(String),
    #[error("Image error: {0}")]
    Image(String),
}

impl PdfError {
    /// Build a font related error from any displayable message.
    pub fn font(message: impl std::fmt::Display) -> Self {
        Self::Font(message.to_string())
    }

    /// Build an image related error from any displayable message.
    pub fn image(message: impl std::fmt::Display) -> Self {
        Self::Image(message.to_string())
    }
}
