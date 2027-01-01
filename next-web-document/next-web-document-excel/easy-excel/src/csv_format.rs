//! CSV format options and charset (byte encoding) transcoding helpers.

use std::io::{self, Read, Write};

use encoding_rs::{CoderResult, Decoder, Encoder, Encoding};

use crate::error::ExcelError;

/// How fields are quoted when writing CSV (mirrors Fesod `CSVFormat` quote modes).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CsvQuoteStyle {
    /// Quote only fields that need it (default).
    #[default]
    Necessary,
    /// Quote every field.
    All,
    /// Quote every field that is not numeric.
    NonNumeric,
    /// Never quote fields.
    None,
}

/// CSV dialect options for both reading and writing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CsvFormat {
    /// Field delimiter byte (default `,`).
    pub delimiter: u8,
    /// Quote character byte (default `"`).
    pub quote: u8,
    /// Escape character used with a disabled double-quote escape (`None` doubles quotes).
    pub escape: Option<u8>,
    /// Record separator: `"\n"` (default), `"\r\n"` or `"\r"`.
    pub record_separator: String,
    /// Quote policy used when writing.
    pub quote_style: CsvQuoteStyle,
    /// Write a UTF-8 BOM at the start of the output.
    pub with_bom: bool,
}

impl Default for CsvFormat {
    fn default() -> Self {
        Self {
            delimiter: b',',
            quote: b'"',
            escape: None,
            record_separator: "\n".to_owned(),
            quote_style: CsvQuoteStyle::Necessary,
            with_bom: false,
        }
    }
}

impl CsvFormat {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn delimiter(mut self, delimiter: u8) -> Self {
        self.delimiter = delimiter;
        self
    }

    pub fn quote(mut self, quote: u8) -> Self {
        self.quote = quote;
        self
    }

    pub fn escape(mut self, escape: u8) -> Self {
        self.escape = Some(escape);
        self
    }

    pub fn record_separator(mut self, separator: impl Into<String>) -> Self {
        self.record_separator = separator.into();
        self
    }

    pub fn quote_style(mut self, style: CsvQuoteStyle) -> Self {
        self.quote_style = style;
        self
    }

    pub fn with_bom(mut self, with_bom: bool) -> Self {
        self.with_bom = with_bom;
        self
    }

    pub(crate) fn validate(&self) -> Result<(), ExcelError> {
        if !self.delimiter.is_ascii() {
            return Err(ExcelError::GenerateError(
                "CSV delimiter must be an ASCII byte".to_owned(),
            ));
        }
        if !self.quote.is_ascii() {
            return Err(ExcelError::GenerateError(
                "CSV quote character must be an ASCII byte".to_owned(),
            ));
        }
        if self.delimiter == self.quote {
            return Err(ExcelError::GenerateError(
                "CSV delimiter and quote character must differ".to_owned(),
            ));
        }
        if let Some(escape) = self.escape {
            if !escape.is_ascii() {
                return Err(ExcelError::GenerateError(
                    "CSV escape character must be an ASCII byte".to_owned(),
                ));
            }
        }
        if !matches!(self.record_separator.as_str(), "\r\n" | "\n" | "\r") {
            return Err(ExcelError::GenerateError(format!(
                "CSV record separator `{}` is not supported; use \"\\r\\n\", \"\\n\" or \"\\r\"",
                self.record_separator.escape_default()
            )));
        }
        Ok(())
    }

    pub(crate) fn terminator(&self) -> csv::Terminator {
        match self.record_separator.as_str() {
            "\r\n" => csv::Terminator::CRLF,
            "\n" => csv::Terminator::Any(b'\n'),
            _ => csv::Terminator::Any(b'\r'),
        }
    }

    /// Reader terminator: the default accepts LF, CRLF and lone CR line endings (matching how
    /// spreadsheets export CSV); an explicit `"\r"` restricts it to CR only.
    pub(crate) fn read_terminator(&self) -> csv::Terminator {
        match self.record_separator.as_str() {
            "\r" => csv::Terminator::Any(b'\r'),
            _ => csv::Terminator::CRLF,
        }
    }

    pub(crate) fn csv_quote_style(&self) -> csv::QuoteStyle {
        match self.quote_style {
            CsvQuoteStyle::Necessary => csv::QuoteStyle::Necessary,
            CsvQuoteStyle::All => csv::QuoteStyle::Always,
            CsvQuoteStyle::NonNumeric => csv::QuoteStyle::NonNumeric,
            CsvQuoteStyle::None => csv::QuoteStyle::Never,
        }
    }
}

/// Resolve a charset label (for example `GBK`, `gb18030`, `utf-8`) to an encoding.
///
/// Returns `Ok(None)` when the label is missing or UTF-8 (the default, no transcoding needed).
pub(crate) fn resolve_charset(label: Option<&str>) -> Result<Option<&'static Encoding>, ExcelError> {
    let Some(label) = label.map(str::trim).filter(|label| !label.is_empty()) else {
        return Ok(None);
    };
    let encoding = Encoding::for_label(label.as_bytes()).ok_or_else(|| {
        ExcelError::GenerateError(format!("unsupported charset `{label}`"))
    })?;
    if encoding == encoding_rs::REPLACEMENT {
        return Err(ExcelError::GenerateError(format!(
            "charset `{label}` is not a real text encoding"
        )));
    }
    if encoding == encoding_rs::UTF_8 {
        return Ok(None);
    }
    Ok(Some(encoding))
}

/// UTF-8 BOM bytes.
pub(crate) const UTF8_BOM: [u8; 3] = [0xEF, 0xBB, 0xBF];

/// Streams bytes from `inner` decoded to UTF-8 with the selected legacy encoding.
///
/// The decoder handles malformed input with the Unicode replacement character, matching
/// `encoding_rs`' decode semantics.
pub(crate) struct DecodingReader<R> {
    inner: R,
    decoder: Decoder,
    input: Vec<u8>,
    input_pos: usize,
    input_len: usize,
    output: String,
    output_pos: usize,
    eof: bool,
    finished: bool,
}

const DECODE_BUFFER: usize = 8 * 1024;

impl<R: Read> DecodingReader<R> {
    pub(crate) fn new(inner: R, encoding: &'static Encoding) -> Self {
        Self {
            inner,
            // Strips a leading BOM matching the encoding when present.
            decoder: encoding.new_decoder_with_bom_removal(),
            input: vec![0; DECODE_BUFFER],
            input_pos: 0,
            input_len: 0,
            output: String::new(),
            output_pos: 0,
            eof: false,
            finished: false,
        }
    }
}

impl<R: Read> Read for DecodingReader<R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if buf.is_empty() {
            return Ok(0);
        }
        loop {
            if self.output_pos < self.output.len() {
                let available = &self.output.as_bytes()[self.output_pos..];
                let count = available.len().min(buf.len());
                buf[..count].copy_from_slice(&available[..count]);
                self.output_pos += count;
                return Ok(count);
            }
            if self.finished {
                return Ok(0);
            }
            self.output.clear();
            self.output_pos = 0;

            if self.input_pos == self.input_len && !self.eof {
                let read = self.inner.read(&mut self.input)?;
                self.input_pos = 0;
                self.input_len = read;
                if read == 0 {
                    self.eof = true;
                }
            }

            let last = self.eof;
            let start = self.input_pos;
            let end = self.input_len;
            let mut consumed = 0usize;
            loop {
                let remaining = &self.input[start + consumed..end];
                let needed = remaining.len().saturating_mul(3) + 16;
                self.output.reserve(needed);
                let (result, read, _) =
                    self.decoder
                        .decode_to_string(remaining, &mut self.output, last);
                consumed += read;
                match result {
                    CoderResult::InputEmpty => break,
                    CoderResult::OutputFull => {
                        // Output buffer capacity was the limit; grow it and continue.
                        self.output.reserve(self.output.capacity().max(needed) + 16);
                    }
                }
            }
            self.input_pos = end;
            if self.eof {
                self.finished = true;
            }
            if !self.output.is_empty() {
                continue;
            }
            if self.finished {
                return Ok(0);
            }
        }
    }
}

/// Writes UTF-8 bytes into `inner`, transcoding them to the selected legacy encoding.
pub(crate) struct EncodingWriter<W: Write> {
    inner: W,
    encoder: Encoder,
    pending: Vec<u8>,
    scratch: Vec<u8>,
    finished: bool,
}

impl<W: Write> EncodingWriter<W> {
    pub(crate) fn new(inner: W, encoding: &'static Encoding) -> Self {
        Self {
            inner,
            encoder: encoding.new_encoder(),
            pending: Vec::new(),
            scratch: Vec::new(),
            finished: false,
        }
    }

    fn encode(&mut self, text: &str, last: bool) -> io::Result<()> {
        let mut consumed = 0usize;
        loop {
            let remaining = &text[consumed..];
            self.scratch.clear();
            self.scratch.reserve(remaining.len().saturating_mul(6) + 32);
            let (result, read, _) =
                self.encoder
                    .encode_from_utf8_to_vec(remaining, &mut self.scratch, last);
            consumed += read;
            if !self.scratch.is_empty() {
                self.inner.write_all(&self.scratch)?;
            }
            match result {
                CoderResult::InputEmpty => break,
                CoderResult::OutputFull => {
                    if read == 0 && remaining.is_empty() {
                        break;
                    }
                }
            }
        }
        Ok(())
    }
}

impl<W: Write> Write for EncodingWriter<W> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        if buf.is_empty() {
            return Ok(0);
        }
        let combined: Vec<u8>;
        let data: &[u8] = if self.pending.is_empty() {
            buf
        } else {
            let mut joined = std::mem::take(&mut self.pending);
            joined.extend_from_slice(buf);
            combined = joined;
            &combined
        };
        let valid_len = match std::str::from_utf8(data) {
            Ok(_) => data.len(),
            Err(error) => {
                if error.error_len().is_some() {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        "CSV output must be valid UTF-8",
                    ));
                }
                error.valid_up_to()
            }
        };
        if valid_len > 0 {
            let text = std::str::from_utf8(&data[..valid_len])
                .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "invalid UTF-8"))?;
            self.encode(text, false)?;
        }
        if valid_len < data.len() {
            self.pending = data[valid_len..].to_vec();
        }
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        self.inner.flush()
    }
}

impl<W: Write> Drop for EncodingWriter<W> {
    fn drop(&mut self) {
        if self.finished {
            return;
        }
        self.finished = true;
        if !self.pending.is_empty() {
            let text = String::from_utf8_lossy(&self.pending).into_owned();
            self.pending.clear();
            let _ = self.encode(&text, false);
        }
        let _ = self.encode("", true);
        let _ = self.inner.flush();
    }
}
