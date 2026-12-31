//! Excel reader/writer facade for the Next Web workspace.
//!
//! This crate re-exports the full API of `next-web-easy-excel` and is compiled with the
//! library name `easy_excel`, so the source code stays the same no matter which package you
//! depend on:
//!
//! ```toml
//! # Cargo.toml (pick one)
//! next-web-document-excel = "0.1.0"
//! # or
//! next-web-easy-excel = "0.1.0"
//! ```
//!
//! ```ignore
//! use easy_excel::{EasyExcel, EasyExcelFactory, ExcelRow};
//! ```
//!
//! See the `next-web-easy-excel` README for full documentation of the API (streaming
//! read/write, template fill, styles, dates, CSV and more).

pub use easy_excel_core::*;
