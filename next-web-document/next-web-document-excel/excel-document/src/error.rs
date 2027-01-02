use std::fmt::{Display, Formatter};

/// Error type used across the excel-document crate.
#[derive(Debug)]
#[non_exhaustive]
pub enum ExcelError {
    /// File system / IO failure.
    Io(std::io::Error),
    /// Failure while writing an xlsx workbook.
    Xlsx(rust_xlsxwriter::XlsxError),
    /// Failure while parsing an xls/xlsx workbook.
    Calamine(calamine::Error),
    /// Failure while parsing a csv file.
    Csv(csv::Error),
    /// Invalid usage of the builder/writer API.
    GenerateError(String),
    /// Generic error (kept for compatibility with the previous API).
    CommonError(String),
    /// A cell value could not be converted.
    DataConvertError(String),
    /// The requested feature is not implemented yet.
    Unsupported(String),
}

impl Display for ExcelError {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        match self {
            ExcelError::Io(e) => write!(f, "io error: {e}"),
            ExcelError::Xlsx(e) => write!(f, "xlsx write error: {e}"),
            ExcelError::Calamine(e) => write!(f, "excel read error: {e}"),
            ExcelError::Csv(e) => write!(f, "csv error: {e}"),
            ExcelError::GenerateError(e) => write!(f, "{e}"),
            ExcelError::CommonError(e) => write!(f, "{e}"),
            ExcelError::DataConvertError(e) => write!(f, "data convert error: {e}"),
            ExcelError::Unsupported(e) => write!(f, "unsupported: {e}"),
        }
    }
}

impl std::error::Error for ExcelError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            ExcelError::Io(e) => Some(e),
            ExcelError::Xlsx(e) => Some(e),
            ExcelError::Calamine(e) => Some(e),
            ExcelError::Csv(e) => Some(e),
            _ => None,
        }
    }
}

impl From<std::io::Error> for ExcelError {
    fn from(e: std::io::Error) -> Self {
        ExcelError::Io(e)
    }
}

impl From<rust_xlsxwriter::XlsxError> for ExcelError {
    fn from(e: rust_xlsxwriter::XlsxError) -> Self {
        ExcelError::Xlsx(e)
    }
}

impl From<calamine::Error> for ExcelError {
    fn from(e: calamine::Error) -> Self {
        ExcelError::Calamine(e)
    }
}

impl From<csv::Error> for ExcelError {
    fn from(e: csv::Error) -> Self {
        ExcelError::Csv(e)
    }
}

impl From<String> for ExcelError {
    fn from(e: String) -> Self {
        ExcelError::CommonError(e)
    }
}

impl From<&str> for ExcelError {
    fn from(e: &str) -> Self {
        ExcelError::CommonError(e.to_owned())
    }
}
