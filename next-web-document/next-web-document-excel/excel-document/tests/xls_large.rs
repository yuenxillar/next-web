//! Return-round regression test for large `.xls` output (50,000 rows).
//!
//! 50,000 unique strings push the BIFF8 shared string table far past the 8,224-byte record
//! limit, so the writer has to split it across `CONTINUE` records. The file is read back through
//! the crate's own `.xls` reader (calamine backend) to prove the emitted stream is spec-compliant
//! and not just internally consistent.
#![cfg(feature = "xls")]

use std::path::{Path, PathBuf};

use excel_document::{ExcelDocument, ExcelDocumentFactory, ExcelReaderBuilder, ExcelRow};

const ROWS: u32 = 50_000;

fn temp_file(name: &str, extension: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("excel-document-xls-large");
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join(format!("{name}_{}.{extension}", std::process::id()));
    let _ = std::fs::remove_file(&path);
    path
}

#[derive(Debug, Clone, PartialEq, ExcelRow)]
struct LargeRow {
    #[excel_property("序号")]
    id: u32,
    #[excel_property("名称")]
    name: String,
    #[excel_property("金额")]
    amount: f64,
    #[excel_property("启用")]
    active: bool,
}

fn sample_row(index: u32) -> LargeRow {
    LargeRow {
        id: index,
        name: format!("商品-{index:05}"),
        amount: f64::from(index) * 1.25,
        active: index % 2 == 0,
    }
}

#[test]
fn xls_50k_rows_roundtrip() {
    let path = temp_file("xls_50k", "xls");
    let rows: Vec<LargeRow> = (1..=ROWS).map(sample_row).collect();

    ExcelDocument::write_with_path(&path)
        .unwrap()
        .sheet_with_name("大数据")
        .unwrap()
        .do_write(&rows)
        .unwrap();

    let bytes = std::fs::read(&path).unwrap();
    assert!(bytes.starts_with(&[0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1]));
    // The shared string table alone is several hundred KB; a truncated stream would be far smaller.
    assert!(
        bytes.len() > 1_000_000,
        "unexpectedly small .xls output: {} bytes",
        bytes.len()
    );

    // Read back through the crate's own `.xls` reader (calamine). This fails with
    // "Continued record too short while reading extended string" if SST CONTINUE records are
    // split incorrectly.
    let read: Vec<LargeRow> = ExcelReaderBuilder::<LargeRow>::new()
        .path(&path)
        .sheet_by_name("大数据")
        .unwrap()
        .do_read()
        .unwrap();

    assert_eq!(read.len(), ROWS as usize);
    assert_eq!(read[0], rows[0]);
    assert_eq!(read[ROWS as usize / 2], rows[ROWS as usize / 2]);
    assert_eq!(read[ROWS as usize - 1], rows[ROWS as usize - 1]);
    assert_eq!(read, rows);
}
