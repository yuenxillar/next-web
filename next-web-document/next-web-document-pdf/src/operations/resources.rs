//! Extraction of document resources: images, fonts and attached files.

use std::collections::HashSet;

use lopdf::{Dictionary, Document, Object, ObjectId, Stream, dictionary};

use crate::{
    PdfResult,
    core::page::{page_dict, page_resources},
    error::pdf_error::PdfError,
};

/// An image XObject found in a page's resources.
#[derive(Debug, Clone)]
pub struct ImageResource {
    pub page_number: u32,
    pub name: String,
    pub width: u32,
    pub height: u32,
    pub color_space: String,
    pub filter: String,
    /// Decoded stream bytes (JPEG/JPX payloads are returned as-is).
    pub data: Vec<u8>,
}

impl ImageResource {
    pub fn is_jpeg(&self) -> bool {
        self.filter.eq_ignore_ascii_case("DCTDecode")
            || self.filter.eq_ignore_ascii_case("JPXDecode")
    }

    /// Decode into a `DynamicImage` for JPEG/PNG and uncompressed RGB/Gray images.
    pub fn to_image(&self) -> Option<image::DynamicImage> {
        if self.is_jpeg() {
            return image::load_from_memory(&self.data).ok();
        }
        let width = self.width as usize;
        let height = self.height as usize;
        if self.color_space.contains("DeviceRGB") && self.data.len() >= width * height * 3 {
            let image = image::RgbImage::from_raw(self.width, self.height, self.data[..width * height * 3].to_vec())?;
            return Some(image.into());
        }
        if self.color_space.contains("DeviceGray") && self.data.len() >= width * height {
            let image = image::GrayImage::from_raw(self.width, self.height, self.data[..width * height].to_vec())?;
            return Some(image.into());
        }
        None
    }
}

/// A font resource referenced by a page.
#[derive(Debug, Clone)]
pub struct FontResource {
    pub page_number: u32,
    pub name: String,
    pub base_font: String,
    pub subtype: String,
    pub embedded: bool,
}

/// A file attachment (from the catalog `EmbeddedFiles` name tree or FileAttachment annots).
#[derive(Debug, Clone)]
pub struct AttachmentResource {
    pub name: String,
    pub filename: String,
    pub description: Option<String>,
    pub data: Vec<u8>,
}

#[derive(Debug, Clone, Default)]
pub struct DocumentResources {
    pub images: Vec<ImageResource>,
    pub fonts: Vec<FontResource>,
    pub attachments: Vec<AttachmentResource>,
}

/// Extract images, fonts and attachments from the document.
pub fn extract_resources(doc: &Document) -> PdfResult<DocumentResources> {
    Ok(DocumentResources {
        images: extract_images(doc)?,
        fonts: extract_fonts(doc)?,
        attachments: extract_attachments(doc)?,
    })
}

/// Extract all image XObjects referenced by pages.
pub fn extract_images(doc: &Document) -> PdfResult<Vec<ImageResource>> {
    let mut images = Vec::new();
    for (page_number, page_id) in doc.get_pages() {
        let resources = page_resources(doc, page_id)?;
        let Some(xobjects) = resources
            .get(b"XObject")
            .ok()
            .and_then(|object| resolve(doc, object))
            .and_then(|object| object.as_dict().ok())
        else {
            continue;
        };
        for (name, object) in xobjects.iter() {
            let Some(resolved) = resolve(doc, object) else {
                continue;
            };
            let Ok(stream) = resolved.as_stream() else {
                continue;
            };
            let subtype = stream.dict.get(b"Subtype").ok().and_then(name_string);
            if subtype.as_deref() != Some("Image") {
                continue;
            }
            let width = stream.dict.get(b"Width").ok().map(object_to_u32).unwrap_or(0);
            let height = stream.dict.get(b"Height").ok().map(object_to_u32).unwrap_or(0);
            let filter = filter_names(doc, &stream.dict).join(",");
            let color_space = stream
                .dict
                .get(b"ColorSpace")
                .ok()
                .map(|object| color_space_name(doc, object))
                .unwrap_or_default();
            let data = if filter.eq_ignore_ascii_case("DCTDecode")
                || filter.eq_ignore_ascii_case("JPXDecode")
            {
                stream.content.clone()
            } else {
                stream
                    .decompressed_content()
                    .unwrap_or_else(|_| stream.content.clone())
            };
            images.push(ImageResource {
                page_number,
                name: String::from_utf8_lossy(name).into_owned(),
                width,
                height,
                color_space,
                filter,
                data,
            });
        }
    }
    Ok(images)
}

/// Extract all font resources referenced by pages.
pub fn extract_fonts(doc: &Document) -> PdfResult<Vec<FontResource>> {
    let mut fonts = Vec::new();
    for (page_number, page_id) in doc.get_pages() {
        let resources = page_resources(doc, page_id)?;
        let Some(font_dict) = resources
            .get(b"Font")
            .ok()
            .and_then(|object| resolve(doc, object))
            .and_then(|object| object.as_dict().ok())
        else {
            continue;
        };
        for (name, object) in font_dict.iter() {
            let Some(resolved) = resolve(doc, object) else {
                continue;
            };
            let Ok(dict) = resolved.as_dict() else {
                continue;
            };
            let base_font = dict
                .get(b"BaseFont")
                .ok()
                .and_then(name_string)
                .unwrap_or_else(|| "Unknown".to_string());
            let subtype = dict
                .get(b"Subtype")
                .ok()
                .and_then(name_string)
                .unwrap_or_default();
            fonts.push(FontResource {
                page_number,
                name: String::from_utf8_lossy(name).into_owned(),
                base_font,
                subtype,
                embedded: font_is_embedded(doc, dict),
            });
        }
    }
    Ok(fonts)
}

/// Extract file attachments from `EmbeddedFiles` and `FileAttachment` annotations.
pub fn extract_attachments(doc: &Document) -> PdfResult<Vec<AttachmentResource>> {
    let mut attachments: Vec<AttachmentResource> = Vec::new();
    let mut visited_streams: HashSet<ObjectId> = HashSet::new();

    // 1. Catalog /Names /EmbeddedFiles name tree.
    if let Ok(catalog) = doc.catalog() {
        if let Some(names) = catalog
            .get(b"Names")
            .ok()
            .and_then(|object| resolve(doc, object))
            .and_then(|object| object.as_dict().ok())
        {
            if let Some(tree) = names.get(b"EmbeddedFiles").ok() {
                let mut entries = Vec::new();
                walk_name_tree(doc, tree, &mut entries, 0);
                for (key, value) in entries {
                    if let Some(mut attachment) = filespec_attachment(doc, &value, &mut visited_streams) {
                        if attachment.name.is_empty() {
                            attachment.name = key;
                        }
                        attachments.push(attachment);
                    }
                }
            }
        }
    }

    // 2. FileAttachment annotations on pages.
    for (_, page_id) in doc.get_pages() {
        let page = page_dict(doc, page_id)?;
        let Some(annots) = page
            .get(b"Annots")
            .ok()
            .and_then(|object| resolve(doc, object))
            .and_then(|object| object.as_array().ok())
        else {
            continue;
        };
        for annot in annots {
            let Some(annot_obj) = resolve(doc, annot) else {
                continue;
            };
            let Ok(annot_dict) = annot_obj.as_dict() else {
                continue;
            };
            let subtype = annot_dict
                .get(b"Subtype")
                .ok()
                .and_then(name_string)
                .unwrap_or_default();
            if subtype != "FileAttachment" {
                continue;
            }
            let Some(fs) = annot_dict.get(b"FS").ok() else {
                continue;
            };
            if let Some(mut attachment) = filespec_attachment(doc, fs, &mut visited_streams) {
                if attachment.description.is_none() {
                    attachment.description = annot_dict
                        .get(b"Contents")
                        .ok()
                        .and_then(pdf_text);
                }
                attachments.push(attachment);
            }
        }
    }

    Ok(attachments)
}

fn resolve<'a>(doc: &'a Document, object: &'a Object) -> Option<&'a Object> {
    match object {
        Object::Reference(id) => doc.get_object(*id).ok(),
        other => Some(other),
    }
}

fn name_string(object: &Object) -> Option<String> {
    match object {
        Object::Name(bytes) => Some(String::from_utf8_lossy(bytes).into_owned()),
        _ => None,
    }
}

fn object_to_u32(object: &Object) -> u32 {
    match object {
        Object::Integer(value) => *value as u32,
        Object::Real(value) => *value as u32,
        _ => 0,
    }
}

fn filter_names(doc: &Document, dict: &Dictionary) -> Vec<String> {
    let Some(filter) = dict.get(b"Filter").ok() else {
        return Vec::new();
    };
    let filter = resolve(doc, filter).unwrap_or(filter);
    match filter {
        Object::Name(name) => vec![String::from_utf8_lossy(name).into_owned()],
        Object::Array(items) => items
            .iter()
            .filter_map(|item| name_string(resolve(doc, item).unwrap_or(item)))
            .collect(),
        _ => Vec::new(),
    }
}

fn color_space_name(doc: &Document, object: &Object) -> String {
    let resolved = resolve(doc, object).unwrap_or(object);
    match resolved {
        Object::Name(name) => String::from_utf8_lossy(name).into_owned(),
        Object::Array(items) => items
            .iter()
            .map(|item| match resolve(doc, item).unwrap_or(item) {
                Object::Name(name) => String::from_utf8_lossy(name).into_owned(),
                _ => String::new(),
            })
            .filter(|part| !part.is_empty())
            .collect::<Vec<_>>()
            .join(" "),
        _ => String::new(),
    }
}

fn font_is_embedded(doc: &Document, font_dict: &Dictionary) -> bool {
    let descriptor = if font_dict
        .get(b"Subtype")
        .ok()
        .and_then(name_string)
        .as_deref()
        == Some("Type0")
    {
        font_dict
            .get(b"DescendantFonts")
            .ok()
            .and_then(|object| resolve(doc, object))
            .and_then(|object| object.as_array().ok())
            .and_then(|array| array.first())
            .and_then(|object| resolve(doc, object))
            .and_then(|object| object.as_dict().ok())
            .and_then(|descendant| descendant.get(b"FontDescriptor").ok())
            .and_then(|object| resolve(doc, object))
            .and_then(|object| object.as_dict().ok())
    } else {
        font_dict
            .get(b"FontDescriptor")
            .ok()
            .and_then(|object| resolve(doc, object))
            .and_then(|object| object.as_dict().ok())
    };
    let Some(descriptor) = descriptor else {
        return false;
    };
    [b"FontFile".as_slice(), b"FontFile2".as_slice(), b"FontFile3".as_slice()]
        .iter()
        .any(|key| descriptor.get(key).is_ok())
}

fn walk_name_tree(
    doc: &Document,
    object: &Object,
    entries: &mut Vec<(String, Object)>,
    depth: usize,
) {
    if depth > 32 {
        return;
    }
    let Some(resolved) = resolve(doc, object) else {
        return;
    };
    let Ok(dict) = resolved.as_dict() else {
        return;
    };
    if let Some(names) = dict
        .get(b"Names")
        .ok()
        .and_then(|object| resolve(doc, object))
        .and_then(|object| object.as_array().ok())
    {
        let mut index = 0usize;
        while index + 1 < names.len() {
            let key = pdf_text(&names[index]).unwrap_or_default();
            entries.push((key, names[index + 1].clone()));
            index += 2;
        }
    }
    if let Some(kids) = dict
        .get(b"Kids")
        .ok()
        .and_then(|object| resolve(doc, object))
        .and_then(|object| object.as_array().ok())
    {
        for kid in kids {
            walk_name_tree(doc, kid, entries, depth + 1);
        }
    }
}

fn filespec_attachment(
    doc: &Document,
    object: &Object,
    visited: &mut HashSet<ObjectId>,
) -> Option<AttachmentResource> {
    let filespec_id = match object {
        Object::Reference(id) => Some(*id),
        _ => None,
    };
    let resolved = resolve(doc, object)?;
    let dict = resolved.as_dict().ok()?;
    let filename = dict
        .get(b"UF")
        .or_else(|_| dict.get(b"F"))
        .ok()
        .and_then(pdf_text)
        .unwrap_or_default();
    let description = dict.get(b"Desc").ok().and_then(pdf_text);
    let embedded_files = dict
        .get(b"EF")
        .ok()
        .and_then(|object| resolve(doc, object))
        .and_then(|object| object.as_dict().ok())?;
    let stream_object = embedded_files
        .get(b"UF")
        .or_else(|_| embedded_files.get(b"F"))
        .ok()?;
    let stream_id = match stream_object {
        Object::Reference(id) => Some(*id),
        _ => filespec_id,
    };
    if let Some(id) = stream_id {
        if !visited.insert(id) {
            return None;
        }
    }
    let stream_obj = resolve(doc, stream_object)?;
    let stream = stream_obj.as_stream().ok()?;
    let data = stream
        .decompressed_content()
        .unwrap_or_else(|_| stream.content.clone());
    Some(AttachmentResource {
        name: String::new(),
        filename,
        description,
        data,
    })
}

fn pdf_text(object: &Object) -> Option<String> {
    match object {
        Object::String(bytes, _) => Some(decode_pdf_string(bytes)),
        Object::Name(bytes) => Some(String::from_utf8_lossy(bytes).into_owned()),
        _ => None,
    }
}

fn decode_pdf_string(bytes: &[u8]) -> String {
    if bytes.len() >= 2 && bytes.len() % 2 == 0 && bytes[0] == 0xFE && bytes[1] == 0xFF {
        let units: Vec<u16> = bytes[2..]
            .chunks_exact(2)
            .map(|chunk| u16::from_be_bytes([chunk[0], chunk[1]]))
            .collect();
        return String::from_utf16_lossy(&units);
    }
    if let Ok(value) = std::str::from_utf8(bytes) {
        return value.to_string();
    }
    bytes.iter().map(|byte| char::from(*byte)).collect()
}

/// Create an `EmbeddedFile` stream + `/Filespec` dictionary and register it in the
/// document's `/Names /EmbeddedFiles` name tree.
pub fn add_attachment(
    doc: &mut Document,
    name: &str,
    filename: &str,
    data: &[u8],
    description: Option<&str>,
) -> PdfResult<()> {
    let mut stream_dict = Dictionary::new();
    stream_dict.set("Type", Object::Name(b"EmbeddedFile".to_vec()));
    let stream_id = doc.add_object(Stream::new(stream_dict, data.to_vec()));

    let mut filespec = Dictionary::new();
    filespec.set("Type", Object::Name(b"Filespec".to_vec()));
    filespec.set("F", Object::string_literal(filename));
    filespec.set("UF", pdf_unicode_string(filename));
    if let Some(description) = description {
        filespec.set("Desc", pdf_unicode_string(description));
    }
    let mut ef = Dictionary::new();
    ef.set("F", Object::Reference(stream_id));
    ef.set("UF", Object::Reference(stream_id));
    filespec.set("EF", Object::Dictionary(ef));
    let filespec_id = doc.add_object(filespec);

    let pdf_name = if name.trim().is_empty() { filename } else { name };
    let root_id = doc.new_object_id();

    // Existing name tree?
    let catalog_id = doc
        .trailer
        .get(b"Root")
        .and_then(|object| object.as_reference())
        .map_err(|error| PdfError::AnalysisError(format!("missing catalog: {error}")))?;

    let existing_names = doc
        .get_object(catalog_id)
        .ok()
        .and_then(|object| object.as_dict().ok())
        .and_then(|catalog| catalog.get(b"Names").ok())
        .and_then(|object| object.as_reference().ok());

    if let Some(names_id) = existing_names {
        let existing_tree = doc
            .get_object(names_id)
            .ok()
            .and_then(|object| object.as_dict().ok())
            .and_then(|names| names.get(b"EmbeddedFiles").ok())
            .and_then(|object| object.as_reference().ok());
        if let Some(tree_id) = existing_tree {
            if let Some(tree_dict) = doc
                .get_object_mut(tree_id)
                .ok()
                .and_then(|object| object.as_dict_mut().ok())
            {
                let mut names_array = tree_dict
                    .get(b"Names")
                    .ok()
                    .and_then(|object| object.as_array().ok())
                    .cloned()
                    .unwrap_or_default();
                names_array.push(pdf_unicode_string(pdf_name));
                names_array.push(Object::Reference(filespec_id));
                tree_dict.set("Names", Object::Array(names_array));
                let _ = (names_id, root_id);
                return Ok(());
            }
            return Ok(());
        }
        // Names dictionary exists but has no EmbeddedFiles tree: create one.
        let tree_dict = dictionary! {
            "Names" => Object::Array(vec![
                pdf_unicode_string(pdf_name),
                Object::Reference(filespec_id),
            ]),
        };
        let tree_id = doc.add_object(tree_dict);
        if let Some(names_dict) = doc
            .get_object_mut(names_id)
            .ok()
            .and_then(|object| object.as_dict_mut().ok())
        {
            names_dict.set("EmbeddedFiles", Object::Reference(tree_id));
        }
        return Ok(());
    }

    // Create Names dictionary + tree from scratch and attach to the catalog.
    let tree_id = doc.add_object(dictionary! {
        "Names" => Object::Array(vec![
            pdf_unicode_string(pdf_name),
            Object::Reference(filespec_id),
        ]),
    });
    let names_id = doc.add_object(dictionary! {
        "EmbeddedFiles" => Object::Reference(tree_id),
    });
    if let Some(catalog) = doc
        .get_object_mut(catalog_id)
        .ok()
        .and_then(|object| object.as_dict_mut().ok())
    {
        catalog.set("Names", Object::Reference(names_id));
    }
    Ok(())
}

fn pdf_unicode_string(value: &str) -> Object {
    if value.is_ascii() {
        return Object::string_literal(value.to_string());
    }
    let mut bytes = vec![0xFEu8, 0xFFu8];
    for unit in value.encode_utf16() {
        bytes.extend_from_slice(&unit.to_be_bytes());
    }
    Object::String(bytes, lopdf::StringFormat::Hexadecimal)
}
