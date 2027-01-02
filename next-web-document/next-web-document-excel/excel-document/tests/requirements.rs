//! Integration tests for the feature parity items listed in `docs/requirements.md`.

use std::io::Read;
use std::path::{Path, PathBuf};

use excel_document::{
    CellValue, CsvFormat, CsvQuoteStyle, ExcelDocument, ExcelDocumentFactory, ExcelError,
    ExcelReaderBuilder, ExcelRow, ExcelRowMap, FromCellValue, WriteSheet,
};
#[cfg(feature = "xls")]
use excel_document::ExcelType;
use zip::ZipArchive;

fn temp_file(name: &str, extension: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("excel-document-requirements");
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join(format!("{name}_{}.{extension}", std::process::id()));
    let _ = std::fs::remove_file(&path);
    path
}

fn read_zip_entry(path: &Path, name: &str) -> String {
    let file = std::fs::File::open(path).unwrap();
    let mut archive = ZipArchive::new(file).unwrap();
    let mut entry = archive.by_name(name).unwrap();
    let mut content = String::new();
    entry.read_to_string(&mut content).unwrap();
    content
}

// ---------------------------------------------------------------------------------------------
// R1 Decimal (rust_decimal)
// ---------------------------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, ExcelRow)]
struct DecimalRow {
    #[excel_property("金额")]
    amount: rust_decimal::Decimal,
    #[excel_property("数量")]
    quantity: rust_decimal::Decimal,
    #[excel_property("备注")]
    note: Option<rust_decimal::Decimal>,
}

#[test]
fn decimal_roundtrip() {
    let path = temp_file("decimal", "xlsx");
    let rows = vec![
        DecimalRow {
            amount: "1299.50".parse().unwrap(),
            quantity: "-3".parse().unwrap(),
            note: Some("12.345".parse().unwrap()),
        },
        DecimalRow {
            amount: "0.01".parse().unwrap(),
            quantity: "1000000".parse().unwrap(),
            note: None,
        },
    ];
    let mut writer = ExcelDocument::write_with_path(&path).unwrap().build().unwrap();
    writer.write_data(&rows, WriteSheet::default()).unwrap();
    writer.finish().unwrap();

    let read: Vec<DecimalRow> = ExcelReaderBuilder::<DecimalRow>::new()
        .path(&path)
        .sheet()
        .unwrap()
        .do_read()
        .unwrap();
    assert_eq!(read.len(), 2);
    let as_f64 = |value: &rust_decimal::Decimal| -> f64 {
        use rust_decimal::prelude::ToPrimitive;
        value.to_f64().unwrap()
    };
    assert_eq!(as_f64(&read[0].amount), 1299.5);
    assert_eq!(as_f64(&read[0].quantity), -3.0);
    assert_eq!(as_f64(read[0].note.as_ref().unwrap()), 12.345);
    assert_eq!(as_f64(&read[1].amount), 0.01);
    assert_eq!(read[1].quantity, "1000000".parse::<rust_decimal::Decimal>().unwrap());
    assert_eq!(read[1].note, None);

    // Strings and booleans are accepted as well (like Fesod's converters).
    assert_eq!(
        rust_decimal::Decimal::from_cell_value(&CellValue::String(" 42.5 ".to_owned())).unwrap(),
        "42.5".parse::<rust_decimal::Decimal>().unwrap()
    );
    assert_eq!(
        rust_decimal::Decimal::from_cell_value(&CellValue::Bool(true)).unwrap(),
        "1".parse::<rust_decimal::Decimal>().unwrap()
    );
    assert!(matches!(
        rust_decimal::Decimal::from_cell_value(&CellValue::String("abc".to_owned())),
        Err(ExcelError::DataConvertError(_))
    ));
}

// ---------------------------------------------------------------------------------------------
// R2 CSV charset and format options
// ---------------------------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, ExcelRow)]
struct CsvRow {
    #[excel_property("名称")]
    name: String,
    #[excel_property("备注")]
    note: String,
    #[excel_property("数值")]
    value: i64,
}

#[test]
fn csv_charset_gbk_roundtrip() {
    let path = temp_file("gbk", "csv");
    let rows = vec![CsvRow {
        name: "张三".to_owned(),
        note: "杭州,西湖".to_owned(),
        value: 42,
    }];
    let mut writer = ExcelDocument::write_with_path(&path)
        .unwrap()
        .charset("GBK")
        .build()
        .unwrap();
    writer.write_data(&rows, WriteSheet::default()).unwrap();
    writer.finish().unwrap();

    let bytes = std::fs::read(&path).unwrap();
    // GBK encoding of "张" is D5 C5; the UTF-8 bytes must not appear.
    assert!(bytes.windows(2).any(|window| window == [0xD5, 0xC5]));
    assert!(!bytes.windows(3).any(|window| window == [0xE5, 0xBC, 0xA0]));

    let read: Vec<CsvRow> = ExcelReaderBuilder::<CsvRow>::new()
        .path(&path)
        .charset("gbk")
        .sheet()
        .unwrap()
        .do_read()
        .unwrap();
    assert_eq!(read, rows);

    // Unknown charsets fail with a clear error on both sides.
    assert!(matches!(
        ExcelDocument::write_with_path(&path)
            .unwrap()
            .charset("not-a-charset")
            .build(),
        Err(ExcelError::GenerateError(_))
    ));
    let read_err = ExcelReaderBuilder::<CsvRow>::new()
        .path(&path)
        .charset("not-a-charset")
        .sheet()
        .unwrap()
        .do_read();
    assert!(matches!(read_err, Err(ExcelError::GenerateError(_))));
}

#[test]
fn csv_format_options_roundtrip() {
    let path = temp_file("csv_format", "csv");
    let rows = vec![CsvRow {
        name: "A;B".to_owned(),
        note: "say \"hi\"".to_owned(),
        value: -7,
    }];
    let format = CsvFormat::default()
        .delimiter(b';')
        .quote(b'\'')
        .quote_style(CsvQuoteStyle::All)
        .record_separator("\n")
        .with_bom(true);
    let mut writer = ExcelDocument::write_with_path(&path)
        .unwrap()
        .csv_format(format.clone())
        .build()
        .unwrap();
    writer.write_data(&rows, WriteSheet::default()).unwrap();
    writer.finish().unwrap();

    let bytes = std::fs::read(&path).unwrap();
    assert!(bytes.starts_with(&[0xEF, 0xBB, 0xBF]));
    let text = String::from_utf8(bytes[3..].to_vec()).unwrap();
    assert!(text.contains("'A;B'"), "fields must be quoted with ': {text}");
    assert!(!text.contains("\r\n"), "record separator must be \\n: {text:?}");

    let read: Vec<CsvRow> = ExcelReaderBuilder::<CsvRow>::new()
        .path(&path)
        .csv_format(format)
        .sheet()
        .unwrap()
        .do_read()
        .unwrap();
    assert_eq!(read, rows);
}

#[test]
fn csv_utf16le_read_supported() {
    let path = temp_file("utf16le", "csv");
    let text = "名称,数值\r\n张三,42\r\n";
    let mut bytes = vec![0xFF, 0xFE];
    for unit in text.encode_utf16() {
        bytes.extend_from_slice(&unit.to_le_bytes());
    }
    std::fs::write(&path, bytes).unwrap();

    let rows: Vec<ExcelRowMap> = ExcelReaderBuilder::<ExcelRowMap>::new()
        .path(&path)
        .charset("utf-16le")
        .sheet()
        .unwrap()
        .do_read()
        .unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(
        rows[0].value::<String>("名称").unwrap().as_deref(),
        Some("张三")
    );
    assert_eq!(rows[0].value::<i64>("数值").unwrap(), Some(42));

    // UTF-16 cannot be written (encoding_rs has no UTF-16 encoder).
    let out = temp_file("utf16le_out", "csv");
    let result = ExcelDocument::write_with_path(&out)
        .unwrap()
        .charset("utf-16le")
        .build();
    assert!(matches!(result, Err(ExcelError::GenerateError(_))));
}

#[test]
fn csv_invalid_format_rejected() {
    let path = temp_file("csv_invalid_format", "csv");
    let result = ExcelDocument::write_with_path(&path)
        .unwrap()
        .csv_format(CsvFormat::default().record_separator("||"))
        .build();
    assert!(matches!(result, Err(ExcelError::GenerateError(_))));

    let result = ExcelDocument::write_with_path(&path)
        .unwrap()
        .csv_format(CsvFormat::default().delimiter(b'"'))
        .build();
    assert!(matches!(result, Err(ExcelError::GenerateError(_))));
}

// ---------------------------------------------------------------------------------------------
// R3 Field level style overrides
// ---------------------------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, ExcelRow)]
#[head_style(bold, background = "#FFCC00", font_color = "#FFFFFF")]
#[content_style(border = "thin", font = "Arial", font_size = 10)]
struct StyledColumnRow {
    #[excel_property("名称")]
    #[head_style(background = "#00FF00")]
    name: String,
    #[excel_property("数量")]
    #[head_font_style(italic)]
    #[content_style(bold, num_format = "0.000")]
    qty: f64,
    #[excel_property("备注")]
    note: String,
}

fn cell_style_id(sheet: &str, reference: &str) -> Option<u32> {
    let marker = format!("r=\"{reference}\"");
    let start = sheet.find(&marker)?;
    let end = start + sheet[start..].find('>')?;
    let tag = &sheet[start..end];
    let style_start = tag.find(" s=\"")? + 4;
    let style_end = tag[style_start..].find('"')?;
    tag[style_start..style_start + style_end].parse().ok()
}

#[test]
fn field_level_styles_override_struct_level() {
    let path = temp_file("field_styles", "xlsx");
    let rows = vec![StyledColumnRow {
        name: "苹果".to_owned(),
        qty: 12.5,
        note: "ok".to_owned(),
    }];
    let mut writer = ExcelDocument::write_with_path(&path).unwrap().build().unwrap();
    writer.write_data(&rows, WriteSheet::default()).unwrap();
    writer.finish().unwrap();

    let sheet = read_zip_entry(&path, "xl/worksheets/sheet1.xml");
    let styles = read_zip_entry(&path, "xl/styles.xml");
    assert!(styles.contains("formatCode=\"0.000\""), "field num_format missing: {styles}");
    assert!(styles.contains("FFCC00"), "struct head background missing: {styles}");
    assert!(styles.contains("00FF00"), "field head background missing: {styles}");
    assert!(styles.contains("Arial"), "struct content font missing: {styles}");

    // Header: column A has its own background override, column B keeps the struct style.
    let (a1, b1) = (
        cell_style_id(&sheet, "A1").unwrap(),
        cell_style_id(&sheet, "B1").unwrap(),
    );
    assert_ne!(a1, b1, "field head style must create a distinct header format");
    // Data: column B adds bold + num_format, columns A/C only have the struct content style.
    let (a2, b2, c2) = (
        cell_style_id(&sheet, "A2").unwrap(),
        cell_style_id(&sheet, "B2").unwrap(),
        cell_style_id(&sheet, "C2").unwrap(),
    );
    assert_ne!(b2, a2, "field content style must create a distinct data format");
    assert_eq!(a2, c2, "columns without overrides share the struct content style");

    // The sheet still reads back correctly.
    let read: Vec<StyledColumnRow> = ExcelReaderBuilder::<StyledColumnRow>::new()
        .path(&path)
        .sheet()
        .unwrap()
        .do_read()
        .unwrap();
    assert_eq!(read, rows);
}

// ---------------------------------------------------------------------------------------------
// R4 Formula text reading
// ---------------------------------------------------------------------------------------------

#[derive(Debug, Clone, ExcelRow)]
struct FormulaTemplateRow {
    #[excel_property("H")]
    h: String,
}

#[derive(Debug, Clone, ExcelRow)]
struct FormulaProbeRow {
    #[excel_property("H")]
    h: excel_document::WriteCellData<f64>,
}

#[test]
fn formula_text_with_cached_value_is_readable() {
    // Build a template cell holding `{f}`, then fill it with a Formula cell so the output has
    // both `<f>` and a cached `<v>` value.
    let template = temp_file("formula_tpl", "xlsx");
    let mut writer = ExcelDocument::write_with_path(&template).unwrap().build().unwrap();
    writer
        .write_data(
            &[FormulaTemplateRow {
                h: "{f}".to_owned(),
            }],
            WriteSheet::default(),
        )
        .unwrap();
    writer.finish().unwrap();

    let formula = "=CONCATENATE(A1,\"&\")";
    let output = temp_file("formula_filled", "xlsx");
    let mut writer = ExcelDocument::write_with_path(&output)
        .unwrap()
        .with_template(&template)
        .build()
        .unwrap();
    let mut vars = ExcelRowMap::new();
    vars.insert(
        "f",
        CellValue::Formula {
            formula: formula.to_owned(),
            value: Box::new(CellValue::Number(3.5)),
        },
    );
    writer.fill_variables(&vars).unwrap();
    writer.finish().unwrap();

    let rows: Vec<ExcelRowMap> = ExcelReaderBuilder::<ExcelRowMap>::new()
        .path(&output)
        .sheet()
        .unwrap()
        .do_read()
        .unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].formula("H"), Some(formula));
    assert_eq!(rows[0].value::<f64>("H").unwrap(), Some(3.5));

    // Typed mapping keeps the cached value and exposes the formula through WriteCellData.
    let probes: Vec<FormulaProbeRow> = ExcelReaderBuilder::<FormulaProbeRow>::new()
        .path(&output)
        .sheet()
        .unwrap()
        .do_read()
        .unwrap();
    assert_eq!(probes.len(), 1);
    assert_eq!(probes[0].h.value, Some(3.5));
    assert_eq!(probes[0].h.formula.as_deref(), Some(formula));
}

#[derive(Debug, Clone, ExcelRow)]
struct FormulaWriterRow {
    #[excel_property("H")]
    h: excel_document::WriteCellData<f64>,
}

#[test]
fn written_formula_text_reads_back() {
    let path = temp_file("formula_written", "xlsx");
    let rows = vec![FormulaWriterRow {
        h: excel_document::WriteCellData::formula("=1+2"),
    }];
    let mut writer = ExcelDocument::write_with_path(&path).unwrap().build().unwrap();
    writer.write_data(&rows, WriteSheet::default()).unwrap();
    writer.finish().unwrap();

    let rows: Vec<ExcelRowMap> = ExcelReaderBuilder::<ExcelRowMap>::new()
        .path(&path)
        .sheet()
        .unwrap()
        .do_read()
        .unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].formula("H"), Some("=1+2"));
}

// ---------------------------------------------------------------------------------------------
// R5 Auto filter / conditional formats / data validations
// ---------------------------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, ExcelRow)]
struct SheetOptionRow {
    #[excel_property("名称")]
    name: String,
    #[excel_property("分数")]
    score: f64,
    #[excel_property("备注")]
    note: String,
    #[excel_property("状态")]
    status: String,
}

fn sheet_option_sheet() -> WriteSheet {
    let highlight = excel_document::ExcelStyle {
        bold: Some(true),
        background_color: Some(0xFFC7CE),
        ..Default::default()
    };
    WriteSheet::default()
        .autofilter("A1:D4")
        .conditional_format(excel_document::ConditionalFormatSpec::new(
            "B2:B4",
            excel_document::ConditionalFormatRule::CellValue {
                operator: excel_document::ComparisonOperator::GreaterThan,
                value: 80.0,
                second: None,
            },
            highlight.clone(),
        ))
        .conditional_format(excel_document::ConditionalFormatSpec::new(
            "A2:A4",
            excel_document::ConditionalFormatRule::Text {
                operator: excel_document::TextOperator::Contains,
                text: "苹果".to_owned(),
            },
            highlight.clone(),
        ))
        .conditional_format(excel_document::ConditionalFormatSpec::new(
            "C2:C4",
            excel_document::ConditionalFormatRule::Formula("=LEN(C2)>3".to_owned()),
            highlight.clone(),
        ))
        .conditional_format(
            excel_document::ConditionalFormatSpec::new(
                "B2:B4",
                excel_document::ConditionalFormatRule::Duplicate { unique: false },
                highlight,
            )
            .stop_if_true(true),
        )
        .data_validation(
            excel_document::DataValidationSpec::new(
                "D2:D4",
                excel_document::DataValidationRuleSpec::list(["启用", "停用"]),
            )
            .input_title("状态")
            .input_message("请选择启用或停用")
            .error_title("状态无效")
            .error_message("只能填写 启用/停用"),
        )
        .data_validation(
            excel_document::DataValidationSpec::new(
                "B2:B4",
                excel_document::DataValidationRuleSpec::Whole {
                    operator: excel_document::ComparisonOperator::Between,
                    value: 0,
                    second: Some(100),
                },
            )
            .error_style(excel_document::DataValidationErrorStyle::Warning),
        )
}

fn option_rows() -> Vec<SheetOptionRow> {
    vec![
        SheetOptionRow {
            name: "苹果".to_owned(),
            score: 90.0,
            note: "fresh".to_owned(),
            status: "启用".to_owned(),
        },
        SheetOptionRow {
            name: "香蕉".to_owned(),
            score: 60.0,
            note: "ok".to_owned(),
            status: "停用".to_owned(),
        },
        SheetOptionRow {
            name: "苹果派".to_owned(),
            score: 90.0,
            note: "baked".to_owned(),
            status: "启用".to_owned(),
        },
    ]
}

#[test]
fn sheet_options_write_filter_conditional_formats_and_validations() {
    let path = temp_file("sheet_options", "xlsx");
    let rows = option_rows();
    let mut writer = ExcelDocument::write_with_path(&path).unwrap().build().unwrap();
    writer.write_data(&rows, sheet_option_sheet()).unwrap();
    writer.finish().unwrap();

    let sheet = read_zip_entry(&path, "xl/worksheets/sheet1.xml");
    assert!(sheet.contains("<autoFilter ref=\"A1:D4\"/>"), "autofilter missing: {sheet}");
    assert_eq!(sheet.matches("<cfRule ").count(), 4, "conditional formats missing: {sheet}");
    assert!(sheet.contains("<conditionalFormatting sqref=\"B2:B4\">"), "conditional range missing: {sheet}");
    assert!(sheet.contains("type=\"cellIs\""), "cell value rule missing: {sheet}");
    assert!(sheet.contains("containsText"), "text rule missing: {sheet}");
    assert!(sheet.contains("expression"), "formula rule missing: {sheet}");
    assert!(sheet.contains("duplicateValues"), "duplicate rule missing: {sheet}");
    assert!(sheet.contains("stopIfTrue=\"1\""), "stopIfTrue missing: {sheet}");
    assert!(sheet.contains("<dataValidations count=\"2\">"), "validations missing: {sheet}");
    assert!(sheet.contains("<dataValidation type=\"list\""), "list validation missing: {sheet}");
    assert!(sheet.contains("type=\"whole\""), "whole-number validation missing: {sheet}");
    assert!(sheet.contains("<formula2>100</formula2>"), "between bounds missing: {sheet}");
    assert!(sheet.contains("请选择启用或停用"), "input message missing: {sheet}");
    assert!(sheet.contains("errorStyle=\"warning\""), "warning error style missing: {sheet}");

    // The data still reads back unchanged.
    let read: Vec<SheetOptionRow> = ExcelReaderBuilder::<SheetOptionRow>::new()
        .path(&path)
        .sheet()
        .unwrap()
        .do_read()
        .unwrap();
    assert_eq!(read, rows);
}

#[test]
fn sheet_options_work_in_streaming_mode() {
    let path = temp_file("sheet_options_streaming", "xlsx");
    let rows = option_rows();
    let mut writer = ExcelDocument::write_with_path(&path)
        .unwrap()
        .streaming(true)
        .build()
        .unwrap();
    writer.write_data(&rows, sheet_option_sheet()).unwrap();
    writer.finish().unwrap();

    let sheet = read_zip_entry(&path, "xl/worksheets/sheet1.xml");
    assert!(sheet.contains("<autoFilter ref=\"A1:D4\"/>"));
    assert_eq!(sheet.matches("<cfRule ").count(), 4);
    assert!(sheet.contains("<dataValidations count=\"2\">"));
}

#[test]
fn sheet_options_reject_invalid_ranges() {
    let path = temp_file("sheet_options_invalid", "xlsx");
    let rows = option_rows();
    let mut writer = ExcelDocument::write_with_path(&path).unwrap().build().unwrap();
    let result = writer.write_data(
        &rows,
        WriteSheet::default().autofilter("not-a-range"),
    );
    assert!(matches!(result, Err(ExcelError::GenerateError(_))));

    let mut writer = ExcelDocument::write_with_path(&path).unwrap().build().unwrap();
    let result = writer.write_data(
        &rows,
        WriteSheet::default().data_validation(excel_document::DataValidationSpec::new(
            "B2:B4",
            excel_document::DataValidationRuleSpec::Whole {
                operator: excel_document::ComparisonOperator::Between,
                value: 1,
                second: None,
            },
        )),
    );
    assert!(matches!(result, Err(ExcelError::GenerateError(_))));
}

// ---------------------------------------------------------------------------------------------
// R6 Template fill shifts merged ranges and formula references
// ---------------------------------------------------------------------------------------------

#[derive(Debug, Clone, ExcelRow)]
#[once_absolute_merge(first_row = 3, last_row = 4, first_col = 0, last_col = 1)]
struct ShiftTemplateRow {
    #[excel_property("名称")]
    name: String,
    #[excel_property("数量")]
    qty: excel_document::WriteCellData<String>,
}

#[derive(Debug, Clone, ExcelRow)]
struct ShiftLine {
    #[excel_property("name")]
    name: String,
    #[excel_property("qty")]
    qty: i64,
}

fn build_shift_template(path: &Path) {
    let rows = vec![
        ShiftTemplateRow {
            name: "{.name}".to_owned(),
            qty: excel_document::WriteCellData::new("{.qty}".to_owned()),
        },
        ShiftTemplateRow {
            name: "合计".to_owned(),
            qty: excel_document::WriteCellData::formula("=B4&\"B4\"&SUM($B$4)"),
        },
        ShiftTemplateRow {
            name: "备注".to_owned(),
            qty: excel_document::WriteCellData::new(String::new()),
        },
        ShiftTemplateRow {
            name: "结束".to_owned(),
            qty: excel_document::WriteCellData::new(String::new()),
        },
    ];
    let mut writer = ExcelDocument::write_with_path(path).unwrap().build().unwrap();
    writer.write_data(&rows, WriteSheet::default()).unwrap();
    writer.finish().unwrap();
}

fn lines(names: &[&str]) -> Vec<ShiftLine> {
    names
        .iter()
        .enumerate()
        .map(|(index, name)| ShiftLine {
            name: (*name).to_owned(),
            qty: index as i64 + 1,
        })
        .collect()
}

#[test]
fn template_fill_shifts_merges_and_formula_references() {
    let template = temp_file("shift_tpl", "xlsx");
    build_shift_template(&template);
    let template_sheet = read_zip_entry(&template, "xl/worksheets/sheet1.xml");
    assert!(template_sheet.contains("ref=\"A4:B5\""), "template merge missing: {template_sheet}");

    let expected_formula = "=B6&\"B4\"&SUM($B$6)";

    // Single fill of three items.
    let output = temp_file("shift_single", "xlsx");
    let mut writer = ExcelDocument::write_with_path(&output)
        .unwrap()
        .with_template(&template)
        .build()
        .unwrap();
    writer
        .fill_list(&lines(&["a", "b", "c"]), excel_document::FillConfig::default())
        .unwrap();
    writer.finish().unwrap();

    let sheet = read_zip_entry(&output, "xl/worksheets/sheet1.xml");
    assert!(sheet.contains("ref=\"A6:B7\""), "merge not shifted: {sheet}");
    assert!(!sheet.contains("ref=\"A4:B5\""), "old merge still present: {sheet}");

    let rows: Vec<ExcelRowMap> = ExcelReaderBuilder::<ExcelRowMap>::new()
        .path(&output)
        .sheet()
        .unwrap()
        .do_read()
        .unwrap();
    assert_eq!(rows.len(), 6);
    assert_eq!(rows[0].value::<String>("名称").unwrap().as_deref(), Some("a"));
    assert_eq!(rows[2].value::<i64>("数量").unwrap(), Some(3));
    assert_eq!(rows[3].value::<String>("名称").unwrap().as_deref(), Some("合计"));
    assert_eq!(rows[3].formula("数量"), Some(expected_formula));
    assert_eq!(rows[4].value::<String>("名称").unwrap().as_deref(), Some("备注"));

    // Two consecutive fills must shift again from the updated positions.
    let output2 = temp_file("shift_multi", "xlsx");
    let mut writer = ExcelDocument::write_with_path(&output2)
        .unwrap()
        .with_template(&template)
        .build()
        .unwrap();
    writer
        .fill_list(&lines(&["a", "b"]), excel_document::FillConfig::default())
        .unwrap();
    writer
        .fill_list(&lines(&["c"]), excel_document::FillConfig::default())
        .unwrap();
    writer.finish().unwrap();
    let sheet2 = read_zip_entry(&output2, "xl/worksheets/sheet1.xml");
    assert!(sheet2.contains("ref=\"A6:B7\""), "merge not shifted twice: {sheet2}");
    let rows2: Vec<ExcelRowMap> = ExcelReaderBuilder::<ExcelRowMap>::new()
        .path(&output2)
        .sheet()
        .unwrap()
        .do_read()
        .unwrap();
    assert_eq!(rows2.len(), 6);
    assert_eq!(rows2[3].formula("数量"), Some(expected_formula));

    // After only the first (two-item) fill: one row less, so the merge and formula moved once.
    let output3 = temp_file("shift_partial", "xlsx");
    let mut writer = ExcelDocument::write_with_path(&output3)
        .unwrap()
        .with_template(&template)
        .build()
        .unwrap();
    writer
        .fill_list(&lines(&["a", "b"]), excel_document::FillConfig::default())
        .unwrap();
    writer.finish().unwrap();
    let sheet3 = read_zip_entry(&output3, "xl/worksheets/sheet1.xml");
    assert!(sheet3.contains("ref=\"A5:B6\""), "partial merge shift wrong: {sheet3}");
    let rows3: Vec<ExcelRowMap> = ExcelReaderBuilder::<ExcelRowMap>::new()
        .path(&output3)
        .sheet()
        .unwrap()
        .do_read()
        .unwrap();
    assert_eq!(rows3[2].formula("数量"), Some("=B5&\"B4\"&SUM($B$5)"));
}

// ---------------------------------------------------------------------------------------------
// R7 .xls output
// ---------------------------------------------------------------------------------------------

#[cfg(feature = "xls")]
#[derive(Debug, Clone, PartialEq, ExcelRow)]
#[head_style(bold, background = "#FFCC00")]
#[content_style(border = "thin")]
#[column_width(20)]
#[head_row_height(24)]
#[content_row_height(18)]
#[freeze_pane(row = 1, col = 0)]
#[once_absolute_merge(first_row = 4, last_row = 4, first_col = 0, last_col = 2)]
struct XlsRow {
    #[excel_property("编号")]
    id: i64,
    #[excel_property("名称")]
    name: String,
    #[excel_property("金额")]
    #[number_format("#,##0.00")]
    amount: f64,
    #[excel_property("启用")]
    active: bool,
}

#[cfg(feature = "xls")]
#[test]
fn xls_write_roundtrip_values_and_structure() {
    let path = temp_file("xls_roundtrip", "xls");
    let rows = vec![
        XlsRow {
            id: 1,
            name: "苹果".to_owned(),
            amount: 12.5,
            active: true,
        },
        XlsRow {
            id: 2,
            name: "香蕉".to_owned(),
            amount: 3.25,
            active: false,
        },
    ];
    ExcelDocument::write_with_path(&path)
        .unwrap()
        .sheet_with_name("数据")
        .unwrap()
        .do_write(&rows)
        .unwrap();

    let bytes = std::fs::read(&path).unwrap();
    assert!(bytes.starts_with(&[0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1]));

    // Read back through our reader (calamine backend).
    let read: Vec<XlsRow> = ExcelReaderBuilder::<XlsRow>::new()
        .path(&path)
        .sheet_by_name("数据")
        .unwrap()
        .do_read()
        .unwrap();
    assert_eq!(read, rows);

    // Inspect the BIFF8 model for structure (sheet name, widths, heights, freeze, merge, styles).
    let workbook = easyexcel_xls::read_path(&path).unwrap();
    assert_eq!(workbook.sheets.len(), 1);
    let sheet = &workbook.sheets[0];
    assert_eq!(sheet.name, "数据");
    assert_eq!(sheet.frozen.rows, 1);
    assert!(!sheet.merged.is_empty(), "merged range missing");
    assert!(
        sheet.merged.iter().any(|range| range.start.row == 4 && range.end.row == 4),
        "merged range coordinates wrong: {:?}",
        sheet.merged
    );
    let amount_style = sheet.style_at(1, 2).expect("amount style missing");
    let amount = workbook.styles.get(amount_style).unwrap();
    assert_eq!(amount.number_format, "#,##0.00");
}

#[cfg(feature = "xls")]
#[test]
fn xls_write_to_memory_and_feature_errors() {
    let rows = vec![XlsRow {
        id: 7,
        name: "梨".to_owned(),
        amount: 1.0,
        active: true,
    }];
    let mut writer = ExcelDocument::write()
        .excel_type(ExcelType::Xls)
        .build()
        .unwrap();
    writer.write_data(&rows, WriteSheet::default()).unwrap();
    let bytes = writer.finish_to_bytes().unwrap();
    assert!(bytes.starts_with(&[0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1]));

    let read: Vec<XlsRow> = ExcelReaderBuilder::<XlsRow>::new()
        .bytes(bytes)
        .sheet()
        .unwrap()
        .do_read()
        .unwrap();
    assert_eq!(read, rows);

    // Streaming mode and sheet options are xlsx-only features.
    let path = temp_file("xls_errors", "xls");
    let result = ExcelDocument::write_with_path(&path)
        .unwrap()
        .streaming(true)
        .build();
    assert!(matches!(result, Err(ExcelError::GenerateError(_))));

    let mut writer = ExcelDocument::write_with_path(&path).unwrap().build().unwrap();
    let result = writer.write_data(
        &rows,
        WriteSheet::default().autofilter("A1:D2"),
    );
    assert!(matches!(result, Err(ExcelError::Unsupported(_))));
}


#[cfg(not(feature = "xls"))]
#[test]
fn xls_write_requires_xls_feature() {
    let path = temp_file("xls_disabled", "xls");
    let result = ExcelDocument::write_with_path(&path).unwrap().build();
    match result {
        Err(ExcelError::Unsupported(message)) => assert!(
            message.contains("xls"),
            "error should mention the xls feature: {message}"
        ),
        Err(other) => panic!("expected Unsupported, got {other:?}"),
        Ok(_) => panic!("expected Unsupported, got a writer"),
    }
}
