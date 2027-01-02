use std::path::PathBuf;

use lopdf::content::Operation;
use lopdf::{Dictionary, Document, Object};

use crate::{
    PdfResult,
    core::{
        content::{add_extgstate_opacity, append_operations, register_resource, unique_resource_name},
        page::{page_resources, set_page_resources},
        xobject::add_image_file,
    },
    error::pdf_error::PdfError,
    operation::PdfOperation,
};

#[derive(Debug, Clone)]
pub struct VisibleSignatureOptions {
    pub page: u32,
    pub rect: SignatureRect,
    pub image_path: Option<PathBuf>,
    pub text: Option<String>,
    pub font_name: String,
    pub font_size: f32,
    pub text_color_rgb: (f32, f32, f32),
    pub opacity: f32,
}

impl Default for VisibleSignatureOptions {
    fn default() -> Self {
        Self {
            page: 1,
            rect: SignatureRect::new(360.0, 48.0, 180.0, 72.0),
            image_path: None,
            text: None,
            font_name: "Helvetica".to_string(),
            font_size: 12.0,
            text_color_rgb: (0.15, 0.15, 0.15),
            opacity: 1.0,
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct SignatureRect {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

impl SignatureRect {
    pub fn new(x: f64, y: f64, width: f64, height: f64) -> Self {
        Self {
            x,
            y,
            width,
            height,
        }
    }
}

pub struct PdfVisibleSignatureOperation {
    pub options: VisibleSignatureOptions,
}

impl PdfVisibleSignatureOperation {
    pub fn new(options: VisibleSignatureOptions) -> Self {
        Self { options }
    }
}

impl PdfOperation<()> for PdfVisibleSignatureOperation {
    fn execute(self, doc: &mut Document) -> PdfResult<()> {
        let pages = doc.get_pages();
        let Some(&page_id) = pages.get(&self.options.page) else {
            return Err(PdfError::InvalidPageNumber(self.options.page));
        };

        let gs_id = add_extgstate_opacity(doc, self.options.opacity);
        let image_id = match self.options.image_path.as_deref() {
            Some(path) => Some(add_image_file(doc, path)?),
            None => None,
        };

        let mut resources = page_resources(doc, page_id)?;
        let gs_name = unique_resource_name(&resources, "ExtGState", "SigAlpha");
        register_resource(
            &mut resources,
            "ExtGState",
            &gs_name,
            Object::Reference(gs_id),
        );

        let font_name = unique_resource_name(&resources, "Font", "SigFont");
        register_resource(
            &mut resources,
            "Font",
            &font_name,
            Object::Dictionary(Dictionary::from_iter(vec![
                ("Type", "Font".into()),
                ("Subtype", "Type1".into()),
                (
                    "BaseFont",
                    Object::Name(self.options.font_name.as_bytes().to_vec()),
                ),
            ])),
        );

        let image_name = image_id.map(|image_id| {
            let name = unique_resource_name(&resources, "XObject", "SigImage");
            register_resource(
                &mut resources,
                "XObject",
                &name,
                Object::Reference(image_id),
            );
            name
        });

        set_page_resources(doc, page_id, resources)?;

        let mut operations = Vec::new();
        operations.push(Operation::new("q", vec![]));
        operations.push(Operation::new(
            "gs",
            vec![Object::Name(gs_name.as_bytes().to_vec())],
        ));

        if let Some(image_name) = image_name {
            operations.push(Operation::new(
                "q",
                vec![
                    self.options.rect.width.into(),
                    0.into(),
                    0.into(),
                    self.options.rect.height.into(),
                    self.options.rect.x.into(),
                    self.options.rect.y.into(),
                ],
            ));
            operations.push(Operation::new(
                "Do",
                vec![Object::Name(image_name.as_bytes().to_vec())],
            ));
            operations.push(Operation::new("Q", vec![]));
        }

        if let Some(text) = &self.options.text {
            let text_x = self.options.rect.x + 4.0;
            let text_y = self.options.rect.y + (self.options.rect.height / 2.0);

            operations.push(Operation::new("BT", vec![]));
            operations.push(Operation::new(
                "rg",
                vec![
                    self.options.text_color_rgb.0.into(),
                    self.options.text_color_rgb.1.into(),
                    self.options.text_color_rgb.2.into(),
                ],
            ));
            operations.push(Operation::new(
                "Tf",
                vec![
                    Object::Name(font_name.as_bytes().to_vec()),
                    self.options.font_size.into(),
                ],
            ));
            operations.push(Operation::new("Td", vec![text_x.into(), text_y.into()]));
            operations.push(Operation::new(
                "Tj",
                vec![Object::string_literal(text.as_bytes().to_vec())],
            ));
            operations.push(Operation::new("ET", vec![]));
        }

        operations.push(Operation::new("Q", vec![]));

        append_operations(doc, page_id, operations)
    }
}
