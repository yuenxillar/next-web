use std::{fs, path::Path};

use lopdf::Document;

use crate::{PdfResult, error::pdf_error::PdfError};

/// Serialize a `lopdf::Document` into bytes without consuming the document.
pub fn document_to_bytes(doc: &Document) -> PdfResult<Vec<u8>> {
    let mut cloned = doc.clone();
    let mut bytes = Vec::new();
    cloned.save_to(&mut bytes)?;
    Ok(bytes)
}

/// Write `bytes` to `path`.
pub fn save_bytes<P: AsRef<Path>>(path: P, bytes: &[u8]) -> PdfResult<()> {
    fs::write(path, bytes)?;
    Ok(())
}

/// Encode a `DynamicImage` into memory using `format`.
pub fn write_dynamic_image(
    image: &image::DynamicImage,
    format: image::ImageFormat,
) -> PdfResult<Vec<u8>> {
    let mut bytes = Vec::new();
    image
        .write_to(&mut std::io::Cursor::new(&mut bytes), format)
        .map_err(|error| PdfError::Custom(error.to_string()))?;
    Ok(bytes)
}

/// Convert PDF points to CSS pixels (96 dpi).
pub fn pt_to_px(points: f32) -> f32 {
    points * (96.0 / 72.0)
}

/// Convert CSS pixels (96 dpi) to PDF points.
pub fn px_to_pt(pixels: f32) -> f32 {
    pixels * (72.0 / 96.0)
}
