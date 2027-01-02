//! Stub verification API when the `digital-signature` feature is disabled.

use super::types::{SignatureInfo, SignatureVerifyOptions};
use crate::{PdfResult, error::pdf_error::PdfError};

pub fn verify_signatures(_pdf_bytes: &[u8]) -> PdfResult<Vec<SignatureInfo>> {
    Err(PdfError::FeatureDisabled("digital-signature"))
}

pub fn verify_signatures_with_options(
    _pdf_bytes: &[u8],
    _options: &SignatureVerifyOptions,
) -> PdfResult<Vec<SignatureInfo>> {
    Err(PdfError::FeatureDisabled("digital-signature"))
}
