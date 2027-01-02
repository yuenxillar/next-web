/// Supported spreadsheet formats.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ExcelType {
    /// Legacy binary BIFF8 workbook (`.xls`). Read via `calamine`; write via `easyexcel-xls`
    /// when the optional `xls` feature is enabled.
    Xls,
    /// Office Open XML workbook (`.xlsx`). Read/write (streaming).
    Xlsx,
    /// Comma separated values (`.csv`). Read/write.
    Csv,
}

impl ExcelType {
    /// Detect the format from the first bytes of a file.
    pub fn from_bytes(bytes: &[u8]) -> Self {
        const XLSX_MAGIC: [u8; 4] = [0x50, 0x4B, 0x03, 0x04]; // PK\x03\x04 (zip)
        const XLS_MAGIC: [u8; 8] = [0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1]; // OLE2

        if bytes.starts_with(&XLSX_MAGIC) {
            ExcelType::Xlsx
        } else if bytes.starts_with(&XLS_MAGIC) {
            ExcelType::Xls
        } else {
            ExcelType::Csv
        }
    }
}
