//! Date/time cell support: Excel serial numbers, default formatting and `chrono` conversions.

use chrono::{DateTime, NaiveDate, NaiveDateTime, NaiveTime, Timelike, Utc};

use crate::error::ExcelError;
use crate::row::{CellValue, FromCellValue, IntoCellValue};

/// Which parts an Excel date/time cell carries. Determined from the cell's number format when
/// reading, or from the Rust type when writing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DateTimeKind {
    /// Date only (`yyyy-mm-dd`).
    Date,
    /// Time only (`hh:mm:ss`).
    Time,
    /// Date and time (`yyyy-mm-dd hh:mm:ss`).
    DateTime,
}

impl DateTimeKind {
    /// Default Excel number format written for a date/time cell that has no explicit format.
    pub(crate) fn default_format(self) -> &'static str {
        match self {
            DateTimeKind::Date => "yyyy-mm-dd",
            DateTimeKind::Time => "hh:mm:ss",
            DateTimeKind::DateTime => "yyyy-mm-dd hh:mm:ss",
        }
    }
}

fn epoch_1900() -> NaiveDate {
    NaiveDate::from_ymd_opt(1899, 12, 30).expect("valid epoch")
}

fn march_1900() -> NaiveDate {
    NaiveDate::from_ymd_opt(1900, 3, 1).expect("valid date")
}

/// Convert a calendar date into an Excel 1900-system serial number.
pub(crate) fn date_to_serial(date: NaiveDate) -> f64 {
    let days = (date - epoch_1900()).num_days();
    // Excel's 1900 system contains the fictitious 1900-02-29, so serials below 61 are shifted.
    let serial = if date < march_1900() { days - 1 } else { days };
    serial as f64
}

/// Convert the integer (day) part of an Excel serial into a calendar date.
pub(crate) fn serial_to_date(serial: f64) -> Option<NaiveDate> {
    if !serial.is_finite() {
        return None;
    }
    let days = serial.floor() as i64;
    if days < 0 {
        return None;
    }
    if days < 60 {
        // serial 1 = 1900-01-01 ... serial 59 = 1900-02-28
        NaiveDate::from_ymd_opt(1899, 12, 31)?.checked_add_signed(chrono::Duration::days(days))
    } else if days == 60 {
        // Excel's fictitious 1900-02-29: clamp to 1900-02-28.
        NaiveDate::from_ymd_opt(1900, 2, 28)
    } else {
        epoch_1900().checked_add_signed(chrono::Duration::days(days))
    }
}

/// Fraction of a day for a time-of-day value.
pub(crate) fn time_to_fraction(time: NaiveTime) -> f64 {
    let seconds = time.num_seconds_from_midnight() as f64
        + time.nanosecond() as f64 / 1_000_000_000.0;
    seconds / 86_400.0
}

/// Convert the fractional part of a serial into a time-of-day (rounded to milliseconds).
pub(crate) fn serial_to_time(serial: f64) -> Option<NaiveTime> {
    if !serial.is_finite() {
        return None;
    }
    let fraction = serial - serial.floor();
    let millis = (fraction * 86_400_000.0).round() as i64;
    if !(0..=86_400_000).contains(&millis) {
        return None;
    }
    if millis == 86_400_000 {
        return NaiveTime::from_hms_opt(0, 0, 0);
    }
    let seconds = (millis / 1000) as u32;
    let nanos = ((millis % 1000) * 1_000_000) as u32;
    NaiveTime::from_num_seconds_from_midnight_opt(seconds, nanos)
}

pub(crate) fn datetime_to_serial(datetime: NaiveDateTime) -> f64 {
    date_to_serial(datetime.date()) + time_to_fraction(datetime.time())
}

pub(crate) fn serial_to_datetime(serial: f64) -> Option<NaiveDateTime> {
    let date = serial_to_date(serial)?;
    let time = serial_to_time(serial)?;
    Some(date.and_time(time))
}

/// Default text representation used when converting a date/time cell into a `String`.
pub(crate) fn format_serial(serial: f64, kind: DateTimeKind) -> String {
    match kind {
        DateTimeKind::Date => serial_to_date(serial)
            .map(|date| date.format("%Y-%m-%d").to_string())
            .unwrap_or_else(|| serial.to_string()),
        DateTimeKind::Time => serial_to_time(serial)
            .map(|time| time.format("%H:%M:%S").to_string())
            .unwrap_or_else(|| serial.to_string()),
        DateTimeKind::DateTime => serial_to_datetime(serial)
            .map(|dt| dt.format("%Y-%m-%d %H:%M:%S").to_string())
            .unwrap_or_else(|| serial.to_string()),
    }
}

/// Classify an Excel number format code (from `styles.xml`) as date / time / date-time.
pub(crate) fn classify_format_code(code: &str) -> Option<DateTimeKind> {
    let mut has_date = false;
    let mut has_time = false;
    let mut in_quotes = false;
    let mut escaped = false;
    let mut bracket_depth = 0usize;

    for ch in code.chars() {
        if escaped {
            escaped = false;
            continue;
        }
        match ch {
            '\\' => escaped = true,
            '"' => in_quotes = !in_quotes,
            '[' if !in_quotes => bracket_depth += 1,
            ']' if !in_quotes => bracket_depth = bracket_depth.saturating_sub(1),
            _ if in_quotes || bracket_depth > 0 => {}
            'y' | 'Y' | 'd' | 'D' => has_date = true,
            'h' | 'H' | 's' | 'S' => has_time = true,
            'm' | 'M' => {
                // `m` is month when a date token is present, otherwise minutes.
                if !has_time && !has_date {
                    // resolved later: remember as a weak date candidate
                }
            }
            _ => {}
        }
    }
    if !has_date && !has_time {
        // Only `m`/`M` present: Excel treats it as month in date formats.
        let only_m = code
            .chars()
            .any(|c| matches!(c, 'm' | 'M'));
        let has_other_digits = code.chars().any(|c| c.is_ascii_digit() || c == '.');
        if only_m && !has_other_digits {
            return Some(DateTimeKind::Date);
        }
        return None;
    }
    match (has_date, has_time) {
        (true, true) => Some(DateTimeKind::DateTime),
        (true, false) => Some(DateTimeKind::Date),
        (false, true) => Some(DateTimeKind::Time),
        (false, false) => None,
    }
}

/// Map an Excel built-in number format id to a date/time kind.
pub(crate) fn builtin_date_format_kind(id: u32) -> Option<DateTimeKind> {
    match id {
        14..=17 => Some(DateTimeKind::Date),
        18..=21 => Some(DateTimeKind::Time),
        22 => Some(DateTimeKind::DateTime),
        27..=31 => Some(DateTimeKind::Date),
        32..=35 => Some(DateTimeKind::Time),
        36 => Some(DateTimeKind::Date),
        45..=47 => Some(DateTimeKind::Time),
        50..=54 => Some(DateTimeKind::Date),
        55..=58 => Some(DateTimeKind::DateTime),
        _ => None,
    }
}

fn parse_date_text(text: &str) -> Option<NaiveDate> {
    let trimmed = text.trim();
    let date_part = trimmed
        .split(|c| c == ' ' || c == 'T')
        .next()
        .unwrap_or(trimmed);
    for format in ["%Y-%m-%d", "%Y/%m/%d", "%Y.%m.%d", "%Y%m%d"] {
        if let Ok(date) = NaiveDate::parse_from_str(date_part, format) {
            return Some(date);
        }
    }
    None
}

fn parse_time_text(text: &str) -> Option<NaiveTime> {
    let trimmed = text.trim();
    let time_part = trimmed
        .split(|c| c == ' ' || c == 'T')
        .nth(1)
        .unwrap_or(trimmed);
    for format in ["%H:%M:%S%.f", "%H:%M:%S", "%H:%M"] {
        if let Ok(time) = NaiveTime::parse_from_str(time_part, format) {
            return Some(time);
        }
    }
    None
}

fn parse_datetime_text(text: &str) -> Option<NaiveDateTime> {
    let trimmed = text.trim();
    if let Ok(dt) = DateTime::parse_from_rfc3339(trimmed) {
        return Some(dt.naive_utc());
    }
    for format in [
        "%Y-%m-%d %H:%M:%S%.f",
        "%Y-%m-%d %H:%M:%S",
        "%Y-%m-%dT%H:%M:%S%.f",
        "%Y-%m-%dT%H:%M:%S",
        "%Y/%m/%d %H:%M:%S",
    ] {
        if let Ok(dt) = NaiveDateTime::parse_from_str(trimmed, format) {
            return Some(dt);
        }
    }
    parse_date_text(trimmed).map(|date| date.and_time(NaiveTime::from_hms_opt(0, 0, 0).unwrap()))
}

fn date_error<T>(value: &CellValue, expected: &str) -> Result<T, ExcelError> {
    Err(ExcelError::DataConvertError(format!(
        "cannot convert `{value}` into {expected}"
    )))
}

// ---------------------------------------------------------------------------------------------
// IntoCellValue (writing)
// ---------------------------------------------------------------------------------------------

impl IntoCellValue for NaiveDate {
    fn into_cell_value(&self) -> Result<CellValue, ExcelError> {
        Ok(CellValue::DateTime {
            serial: date_to_serial(*self),
            kind: DateTimeKind::Date,
        })
    }
}

impl IntoCellValue for NaiveTime {
    fn into_cell_value(&self) -> Result<CellValue, ExcelError> {
        Ok(CellValue::DateTime {
            serial: time_to_fraction(*self),
            kind: DateTimeKind::Time,
        })
    }
}

impl IntoCellValue for NaiveDateTime {
    fn into_cell_value(&self) -> Result<CellValue, ExcelError> {
        Ok(CellValue::DateTime {
            serial: datetime_to_serial(*self),
            kind: DateTimeKind::DateTime,
        })
    }
}

impl IntoCellValue for DateTime<Utc> {
    fn into_cell_value(&self) -> Result<CellValue, ExcelError> {
        Ok(CellValue::DateTime {
            serial: datetime_to_serial(self.naive_utc()),
            kind: DateTimeKind::DateTime,
        })
    }
}

// ---------------------------------------------------------------------------------------------
// FromCellValue (reading)
// ---------------------------------------------------------------------------------------------

impl FromCellValue for NaiveDate {
    fn from_cell_value(value: &CellValue) -> Result<Self, ExcelError> {
        match value.plain() {
            CellValue::DateTime { serial, .. } => {
                serial_to_date(*serial).ok_or_else(|| ExcelError::DataConvertError(
                    format!("invalid Excel date serial `{serial}`"),
                ))
            }
            CellValue::Number(number) => serial_to_date(*number).ok_or_else(|| {
                ExcelError::DataConvertError(format!("invalid Excel date serial `{number}`"))
            }),
            CellValue::String(text) => {
                parse_date_text(text).ok_or_else(|| ExcelError::DataConvertError(format!(
                    "cannot parse `{text}` as a date"
                )))
            }
            other => date_error(other, "NaiveDate"),
        }
    }
}

impl FromCellValue for NaiveTime {
    fn from_cell_value(value: &CellValue) -> Result<Self, ExcelError> {
        match value.plain() {
            CellValue::DateTime { serial, .. } => serial_to_time(*serial).ok_or_else(|| {
                ExcelError::DataConvertError(format!("invalid Excel time serial `{serial}`"))
            }),
            CellValue::Number(number) => serial_to_time(*number).ok_or_else(|| {
                ExcelError::DataConvertError(format!("invalid Excel time serial `{number}`"))
            }),
            CellValue::String(text) => parse_time_text(text).ok_or_else(|| {
                ExcelError::DataConvertError(format!("cannot parse `{text}` as a time"))
            }),
            other => date_error(other, "NaiveTime"),
        }
    }
}

impl FromCellValue for NaiveDateTime {
    fn from_cell_value(value: &CellValue) -> Result<Self, ExcelError> {
        match value.plain() {
            CellValue::DateTime { serial, .. } => {
                serial_to_datetime(*serial).ok_or_else(|| {
                    ExcelError::DataConvertError(format!("invalid Excel serial `{serial}`"))
                })
            }
            CellValue::Number(number) => serial_to_datetime(*number).ok_or_else(|| {
                ExcelError::DataConvertError(format!("invalid Excel serial `{number}`"))
            }),
            CellValue::String(text) => {
                parse_datetime_text(text).ok_or_else(|| ExcelError::DataConvertError(format!(
                    "cannot parse `{text}` as a date-time"
                )))
            }
            other => date_error(other, "NaiveDateTime"),
        }
    }
}

impl FromCellValue for DateTime<Utc> {
    fn from_cell_value(value: &CellValue) -> Result<Self, ExcelError> {
        match value.plain() {
            CellValue::String(text) => {
                if let Ok(dt) = DateTime::parse_from_rfc3339(text.trim()) {
                    return Ok(dt.with_timezone(&Utc));
                }
                NaiveDateTime::from_cell_value(value).map(|naive| naive.and_utc())
            }
            _ => NaiveDateTime::from_cell_value(value).map(|naive| naive.and_utc()),
        }
    }
}
