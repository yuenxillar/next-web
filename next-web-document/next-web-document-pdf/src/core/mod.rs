//! Core building blocks shared by every PDF operation.
//!
//! - [`operation`] defines the mutation (`PdfOperation`) and read-only (`PdfQuery`) traits.
//! - [`page`] exposes safe access to page dictionaries, inherited attributes and content streams.
//! - [`content`] provides helpers for resources, transparency states and content operations.
//! - [`xobject`] embeds raster images as PDF image XObjects.
//! - [`util`] groups small document/byte utilities.

pub mod content;
pub mod operation;
pub mod page;
pub mod util;
pub mod xobject;

pub use operation::{PdfOperation, PdfQuery};
pub use page::{
    MediaBox, append_content_stream, page_dict, page_dict_mut, page_ids, page_media_box,
    page_resources, resolve_inherited, set_page_resources, update_page_resources,
};
