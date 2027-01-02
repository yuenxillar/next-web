//! Excel reader/writer facade for the Next Web workspace.
//!
//! This crate re-exports the full API of `next-web-excel-document` and is compiled with the
//! library name `excel_document`, so the source code stays the same no matter which package you
//! depend on:
//!
//! ```toml
//! # Cargo.toml (pick one)
//! next-web-document-excel = "0.1.0"
//! # or
//! next-web-excel-document = "0.1.0"
//! ```
//!
//! ```ignore
//! use excel_document::{ExcelDocument, ExcelDocumentFactory, ExcelRow};
//! ```
//!
//! See the `next-web-excel-document` README for full documentation of the API (streaming
//! read/write, template fill, styles, dates, CSV and more).

pub use excel_document_core::*;
