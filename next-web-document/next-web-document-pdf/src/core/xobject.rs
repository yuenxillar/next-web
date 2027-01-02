use image::DynamicImage;
use lopdf::{Dictionary, Document, Object, ObjectId, Stream};

use crate::{PdfResult, error::pdf_error::PdfError};

/// Add a DeviceRGB image XObject. `alpha` must have `width * height` bytes when provided.
pub fn add_rgb_image(
    doc: &mut Document,
    width: u32,
    height: u32,
    rgb: &[u8],
    alpha: Option<&[u8]>,
) -> ObjectId {
    let smask_id = alpha.map(|alpha| {
        let mut mask_dict = Dictionary::new();
        mask_dict.set("Type", Object::Name(b"XObject".to_vec()));
        mask_dict.set("Subtype", Object::Name(b"Image".to_vec()));
        mask_dict.set("Width", width);
        mask_dict.set("Height", height);
        mask_dict.set("ColorSpace", Object::Name(b"DeviceGray".to_vec()));
        mask_dict.set("BitsPerComponent", 8);
        doc.add_object(Stream::new(mask_dict, alpha.to_vec()))
    });

    let mut image_dict = Dictionary::new();
    image_dict.set("Type", Object::Name(b"XObject".to_vec()));
    image_dict.set("Subtype", Object::Name(b"Image".to_vec()));
    image_dict.set("Width", width);
    image_dict.set("Height", height);
    image_dict.set("ColorSpace", Object::Name(b"DeviceRGB".to_vec()));
    image_dict.set("BitsPerComponent", 8);

    if let Some(smask_id) = smask_id {
        image_dict.set("SMask", Object::Reference(smask_id));
    }

    doc.add_object(Stream::new(image_dict, rgb.to_vec()))
}

/// Add a `DynamicImage` as an image XObject, keeping its alpha channel as an SMask.
pub fn add_dynamic_image(doc: &mut Document, image: &DynamicImage) -> ObjectId {
    let rgba = image.to_rgba8();
    let (width, height) = rgba.dimensions();
    let pixel_count = (width as usize) * (height as usize);
    let mut rgb = Vec::with_capacity(pixel_count * 3);
    let mut alpha = Vec::with_capacity(pixel_count);
    let mut has_alpha = false;

    for pixel in rgba.pixels() {
        rgb.extend_from_slice(&pixel.0[..3]);
        alpha.push(pixel[3]);
        has_alpha |= pixel[3] < 255;
    }

    add_rgb_image(doc, width, height, &rgb, has_alpha.then_some(alpha.as_slice()))
}

/// Add a JPEG image XObject using the original JPEG bytes (`/DCTDecode` passthrough).
///
/// `components` must be 1 (grayscale) or 3 (RGB); CMYK JPEG streams are not
/// passed through because they require viewer-dependent inversion handling.
pub fn add_jpeg_image(
    doc: &mut Document,
    width: u32,
    height: u32,
    components: u8,
    jpeg: &[u8],
) -> Option<ObjectId> {
    let color_space = match components {
        1 => "DeviceGray",
        3 => "DeviceRGB",
        _ => return None,
    };
    let mut dict = Dictionary::new();
    dict.set("Type", Object::Name(b"XObject".to_vec()));
    dict.set("Subtype", Object::Name(b"Image".to_vec()));
    dict.set("Width", width);
    dict.set("Height", height);
    dict.set("ColorSpace", Object::Name(color_space.as_bytes().to_vec()));
    dict.set("BitsPerComponent", 8);
    dict.set("Filter", Object::Name(b"DCTDecode".to_vec()));
    Some(doc.add_object(Stream::new(dict, jpeg.to_vec())))
}

/// Load an image file from disk and add it as an image XObject.
pub fn add_image_file(doc: &mut Document, path: &std::path::Path) -> PdfResult<ObjectId> {
    let image = image::open(path).map_err(|error| PdfError::image(error.to_string()))?;
    Ok(add_dynamic_image(doc, &image))
}
