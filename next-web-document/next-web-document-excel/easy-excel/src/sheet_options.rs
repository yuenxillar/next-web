//! Declarative sheet options: auto filter, conditional formats and data validations.
//!
//! Fesod exposes these through `WriteHandler` interceptors that operate on the underlying POI
//! sheet; this crate provides a small declarative configuration on [`crate::WriteSheet`] that
//! covers the common cases (filter ranges, cell/formula/text/duplicate conditional rules and
//! list / numeric / text-length / custom data validations).

use rust_xlsxwriter::{
    ConditionalFormatCell, ConditionalFormatCellRule, ConditionalFormatDuplicate,
    ConditionalFormatFormula, ConditionalFormatText, ConditionalFormatTextRule, DataValidation,
    DataValidationErrorStyle as XlsxDataValidationErrorStyle, DataValidationRule,
    IntoDataValidationValue,
};

use crate::error::ExcelError;
use crate::style::ExcelStyle;

/// Comparison operator shared by conditional formats and numeric data validations.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ComparisonOperator {
    Equal,
    NotEqual,
    GreaterThan,
    GreaterThanOrEqual,
    LessThan,
    LessThanOrEqual,
    Between,
    NotBetween,
}

/// Text match operator for [`ConditionalFormatRule::Text`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextOperator {
    Contains,
    NotContains,
    BeginsWith,
    EndsWith,
}

/// Conditional formatting rule (Fesod/POI `ConditionalFormattingRule` common types).
#[derive(Debug, Clone, PartialEq)]
pub enum ConditionalFormatRule {
    /// Compare cell values with one value (or a range for `Between` / `NotBetween`).
    CellValue {
        operator: ComparisonOperator,
        value: f64,
        /// Upper bound used by `Between` / `NotBetween`.
        second: Option<f64>,
    },
    /// Formula rule; cells where the formula evaluates to true are formatted.
    Formula(String),
    /// Text match rule.
    Text { operator: TextOperator, text: String },
    /// Highlight duplicate values (`unique = false`) or unique values (`unique = true`).
    Duplicate { unique: bool },
}

/// Conditional format applied to `range` (A1 notation, for example `"C2:C100"`).
#[derive(Debug, Clone, PartialEq)]
pub struct ConditionalFormatSpec {
    pub range: String,
    pub rule: ConditionalFormatRule,
    pub format: ExcelStyle,
    pub stop_if_true: bool,
}

impl ConditionalFormatSpec {
    pub fn new(
        range: impl Into<String>,
        rule: ConditionalFormatRule,
        format: ExcelStyle,
    ) -> Self {
        Self {
            range: range.into(),
            rule,
            format,
            stop_if_true: false,
        }
    }

    pub fn stop_if_true(mut self, stop: bool) -> Self {
        self.stop_if_true = stop;
        self
    }
}

/// Error dialog style for data validation failures.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DataValidationErrorStyle {
    #[default]
    Stop,
    Warning,
    Information,
}

impl DataValidationErrorStyle {
    fn to_xlsxwriter(self) -> XlsxDataValidationErrorStyle {
        match self {
            DataValidationErrorStyle::Stop => XlsxDataValidationErrorStyle::Stop,
            DataValidationErrorStyle::Warning => XlsxDataValidationErrorStyle::Warning,
            DataValidationErrorStyle::Information => XlsxDataValidationErrorStyle::Information,
        }
    }
}

/// Rule of a data validation.
#[derive(Debug, Clone, PartialEq)]
pub enum DataValidationRuleSpec {
    /// In-cell dropdown with a fixed list of values (at most 255 characters in total).
    List(Vec<String>),
    /// List sourced from a range or formula, for example `"=$A$1:$A$10"`.
    ListFormula(String),
    /// Whole number comparison.
    Whole {
        operator: ComparisonOperator,
        value: i32,
        second: Option<i32>,
    },
    /// Decimal number comparison.
    Decimal {
        operator: ComparisonOperator,
        value: f64,
        second: Option<f64>,
    },
    /// Text length comparison.
    TextLength {
        operator: ComparisonOperator,
        value: u32,
        second: Option<u32>,
    },
    /// Custom formula validation.
    Custom(String),
    /// Allow any value (only useful together with input/error messages).
    Any,
}

impl DataValidationRuleSpec {
    /// Dropdown list from string values.
    pub fn list<I, S>(values: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        Self::List(values.into_iter().map(Into::into).collect())
    }
}

/// Data validation applied to `range` (A1 notation, for example `"E2:E100"`).
#[derive(Debug, Clone, PartialEq)]
pub struct DataValidationSpec {
    pub range: String,
    pub rule: DataValidationRuleSpec,
    /// Allow blank cells (default `true`).
    pub ignore_blank: bool,
    /// Show the in-cell dropdown for list validations (default `true`).
    pub show_dropdown: bool,
    /// Show an error dialog when the input is invalid (default `true`).
    pub show_error_message: bool,
    pub error_style: DataValidationErrorStyle,
    pub error_title: Option<String>,
    pub error_message: Option<String>,
    /// Show an input prompt when the cell is selected (default `false`; enabled automatically
    /// when [`DataValidationSpec::input_title`] / [`DataValidationSpec::input_message`] is set).
    pub show_input_message: bool,
    pub input_title: Option<String>,
    pub input_message: Option<String>,
}

impl DataValidationSpec {
    pub fn new(range: impl Into<String>, rule: DataValidationRuleSpec) -> Self {
        Self {
            range: range.into(),
            rule,
            ignore_blank: true,
            show_dropdown: true,
            show_error_message: true,
            error_style: DataValidationErrorStyle::Stop,
            error_title: None,
            error_message: None,
            show_input_message: false,
            input_title: None,
            input_message: None,
        }
    }

    pub fn ignore_blank(mut self, ignore: bool) -> Self {
        self.ignore_blank = ignore;
        self
    }

    pub fn show_dropdown(mut self, show: bool) -> Self {
        self.show_dropdown = show;
        self
    }

    pub fn show_error_message(mut self, show: bool) -> Self {
        self.show_error_message = show;
        self
    }

    pub fn error_style(mut self, style: DataValidationErrorStyle) -> Self {
        self.error_style = style;
        self
    }

    pub fn error_title(mut self, title: impl Into<String>) -> Self {
        self.error_title = Some(title.into());
        self.show_error_message = true;
        self
    }

    pub fn error_message(mut self, message: impl Into<String>) -> Self {
        self.error_message = Some(message.into());
        self.show_error_message = true;
        self
    }

    pub fn input_title(mut self, title: impl Into<String>) -> Self {
        self.input_title = Some(title.into());
        self.show_input_message = true;
        self
    }

    pub fn input_message(mut self, message: impl Into<String>) -> Self {
        self.input_message = Some(message.into());
        self.show_input_message = true;
        self
    }
}

/// Parse an A1 range such as `"A1"` or `"A1:F100"` into zero-based inclusive bounds.
///
/// `$` anchors are accepted and ignored (`"$A$1:$F$100"`).
pub(crate) fn parse_a1_range(range: &str) -> Result<(u32, u32, u32, u32), ExcelError> {
    let trimmed = range.trim();
    if trimmed.is_empty() {
        return Err(ExcelError::GenerateError(
            "sheet range must not be empty".to_owned(),
        ));
    }
    let cleaned = trimmed.replace('$', "");
    let invalid = || {
        ExcelError::GenerateError(format!(
            "invalid A1 range `{trimmed}`: expected `A1` or `A1:C10`"
        ))
    };
    let (start, end) = match cleaned.split_once(':') {
        Some((start, end)) => (start, end),
        None => {
            let cell = parse_a1_cell(&cleaned).ok_or_else(invalid)?;
            return Ok((cell.0, cell.1, cell.0, cell.1));
        }
    };
    let start = parse_a1_cell(start).ok_or_else(invalid)?;
    let end = parse_a1_cell(end).ok_or_else(invalid)?;
    let first_row = start.0.min(end.0);
    let last_row = start.0.max(end.0);
    let first_col = start.1.min(end.1);
    let last_col = start.1.max(end.1);
    Ok((first_row, first_col, last_row, last_col))
}

fn parse_a1_cell(text: &str) -> Option<(u32, u32)> {
    let bytes = text.as_bytes();
    let mut index = 0;
    let mut column: u32 = 0;
    while index < bytes.len() && bytes[index].is_ascii_alphabetic() {
        column = column
            .checked_mul(26)?
            .checked_add((bytes[index].to_ascii_uppercase() - b'A' + 1) as u32)?;
        index += 1;
    }
    if column == 0 || index == 0 || index == bytes.len() {
        return None;
    }
    let row: u32 = text[index..].parse().ok()?;
    if row == 0 || row > 1_048_576 || column > 16_384 {
        return None;
    }
    Some((row - 1, column - 1))
}

pub(crate) fn apply_conditional_format(
    worksheet: &mut rust_xlsxwriter::Worksheet,
    spec: &ConditionalFormatSpec,
) -> Result<(), ExcelError> {
    let (first_row, first_col, last_row, last_col) = parse_a1_range(&spec.range)?;
    let format = spec.format.to_format(None);
    match &spec.rule {
        ConditionalFormatRule::CellValue {
            operator,
            value,
            second,
        } => {
            let rule = conditional_cell_rule(*operator, *value, *second)?;
            let conditional = ConditionalFormatCell::new()
                .set_rule(rule)
                .set_format(&format)
                .set_stop_if_true(spec.stop_if_true);
            worksheet.add_conditional_format(
                first_row,
                first_col as u16,
                last_row,
                last_col as u16,
                &conditional,
            )?;
        }
        ConditionalFormatRule::Formula(formula) => {
            let conditional = ConditionalFormatFormula::new()
                .set_rule(formula.as_str())
                .set_format(&format)
                .set_stop_if_true(spec.stop_if_true);
            worksheet.add_conditional_format(
                first_row,
                first_col as u16,
                last_row,
                last_col as u16,
                &conditional,
            )?;
        }
        ConditionalFormatRule::Text { operator, text } => {
            let rule = match operator {
                TextOperator::Contains => ConditionalFormatTextRule::Contains(text.clone()),
                TextOperator::NotContains => {
                    ConditionalFormatTextRule::DoesNotContain(text.clone())
                }
                TextOperator::BeginsWith => ConditionalFormatTextRule::BeginsWith(text.clone()),
                TextOperator::EndsWith => ConditionalFormatTextRule::EndsWith(text.clone()),
            };
            let conditional = ConditionalFormatText::new()
                .set_rule(rule)
                .set_format(&format)
                .set_stop_if_true(spec.stop_if_true);
            worksheet.add_conditional_format(
                first_row,
                first_col as u16,
                last_row,
                last_col as u16,
                &conditional,
            )?;
        }
        ConditionalFormatRule::Duplicate { unique } => {
            let mut conditional = ConditionalFormatDuplicate::new()
                .set_format(&format)
                .set_stop_if_true(spec.stop_if_true);
            if *unique {
                conditional = conditional.invert();
            }
            worksheet.add_conditional_format(
                first_row,
                first_col as u16,
                last_row,
                last_col as u16,
                &conditional,
            )?;
        }
    }
    Ok(())
}

fn conditional_cell_rule(
    operator: ComparisonOperator,
    value: f64,
    second: Option<f64>,
) -> Result<ConditionalFormatCellRule<f64>, ExcelError> {
    let rule = match operator {
        ComparisonOperator::Equal => ConditionalFormatCellRule::EqualTo(value),
        ComparisonOperator::NotEqual => ConditionalFormatCellRule::NotEqualTo(value),
        ComparisonOperator::GreaterThan => ConditionalFormatCellRule::GreaterThan(value),
        ComparisonOperator::GreaterThanOrEqual => {
            ConditionalFormatCellRule::GreaterThanOrEqualTo(value)
        }
        ComparisonOperator::LessThan => ConditionalFormatCellRule::LessThan(value),
        ComparisonOperator::LessThanOrEqual => ConditionalFormatCellRule::LessThanOrEqualTo(value),
        ComparisonOperator::Between => {
            let second = second.ok_or_else(|| {
                ExcelError::GenerateError(
                    "conditional format operator `Between` requires `second`".to_owned(),
                )
            })?;
            ConditionalFormatCellRule::Between(value, second)
        }
        ComparisonOperator::NotBetween => {
            let second = second.ok_or_else(|| {
                ExcelError::GenerateError(
                    "conditional format operator `NotBetween` requires `second`".to_owned(),
                )
            })?;
            ConditionalFormatCellRule::NotBetween(value, second)
        }
    };
    Ok(rule)
}

pub(crate) fn apply_data_validation(
    worksheet: &mut rust_xlsxwriter::Worksheet,
    spec: &DataValidationSpec,
) -> Result<(), ExcelError> {
    let (first_row, first_col, last_row, last_col) = parse_a1_range(&spec.range)?;
    let model = match &spec.rule {
        DataValidationRuleSpec::List(values) => {
            DataValidation::new().allow_list_strings(values)?
        }
        DataValidationRuleSpec::ListFormula(formula) => {
            DataValidation::new().allow_list_formula(formula.as_str().into())
        }
        DataValidationRuleSpec::Whole {
            operator,
            value,
            second,
        } => DataValidation::new().allow_whole_number(validation_rule(*operator, *value, *second)?),
        DataValidationRuleSpec::Decimal {
            operator,
            value,
            second,
        } => DataValidation::new().allow_decimal_number(validation_rule(*operator, *value, *second)?),
        DataValidationRuleSpec::TextLength {
            operator,
            value,
            second,
        } => DataValidation::new().allow_text_length(validation_rule(*operator, *value, *second)?),
        DataValidationRuleSpec::Custom(formula) => {
            DataValidation::new().allow_custom(formula.as_str().into())
        }
        DataValidationRuleSpec::Any => DataValidation::new().allow_any_value(),
    };

    let mut validation = model
        .ignore_blank(spec.ignore_blank)
        .show_dropdown(spec.show_dropdown)
        .show_error_message(spec.show_error_message)
        .show_input_message(spec.show_input_message)
        .set_error_style(spec.error_style.to_xlsxwriter());
    if let Some(title) = &spec.error_title {
        validation = validation.set_error_title(title)?;
    }
    if let Some(message) = &spec.error_message {
        validation = validation.set_error_message(message)?;
    }
    if let Some(title) = &spec.input_title {
        validation = validation.set_input_title(title)?;
    }
    if let Some(message) = &spec.input_message {
        validation = validation.set_input_message(message)?;
    }
    worksheet.add_data_validation(
        first_row,
        first_col as u16,
        last_row,
        last_col as u16,
        &validation,
    )?;
    Ok(())
}

fn validation_rule<T>(
    operator: ComparisonOperator,
    value: T,
    second: Option<T>,
) -> Result<DataValidationRule<T>, ExcelError>
where
    T: IntoDataValidationValue + Clone,
{
    let rule = match operator {
        ComparisonOperator::Equal => DataValidationRule::EqualTo(value),
        ComparisonOperator::NotEqual => DataValidationRule::NotEqualTo(value),
        ComparisonOperator::GreaterThan => DataValidationRule::GreaterThan(value),
        ComparisonOperator::GreaterThanOrEqual => DataValidationRule::GreaterThanOrEqualTo(value),
        ComparisonOperator::LessThan => DataValidationRule::LessThan(value),
        ComparisonOperator::LessThanOrEqual => DataValidationRule::LessThanOrEqualTo(value),
        ComparisonOperator::Between => {
            let second = second.ok_or_else(|| {
                ExcelError::GenerateError(
                    "data validation operator `Between` requires `second`".to_owned(),
                )
            })?;
            DataValidationRule::Between(value, second)
        }
        ComparisonOperator::NotBetween => {
            let second = second.ok_or_else(|| {
                ExcelError::GenerateError(
                    "data validation operator `NotBetween` requires `second`".to_owned(),
                )
            })?;
            DataValidationRule::NotBetween(value, second)
        }
    };
    Ok(rule)
}
