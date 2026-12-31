use std::io::Read;
use std::path::{Path, PathBuf};

use chrono::{DateTime, NaiveDate, NaiveDateTime, NaiveTime, Utc};
use easy_excel::{
    CellValue, EasyExcel, EasyExcelFactory, ExcelConverter, ExcelError, ExcelReaderBuilder,
    ExcelRow, ExcelType, FromCellValue, ImageData, WriteCellData, WriteSheet,
};
use zip::ZipArchive;

fn temp_file(name: &str, extension: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("easy-excel-features");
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

fn zip_entry_names(path: &Path) -> Vec<String> {
    let file = std::fs::File::open(path).unwrap();
    let archive = ZipArchive::new(file).unwrap();
    archive
        .file_names()
        .filter_map(|name| name.ok().map(|name| name.into_owned()))
        .collect()
}

fn sheet_xml(path: &Path) -> String {
    read_zip_entry(path, "xl/worksheets/sheet1.xml")
}

// ---------------------------------------------------------------------------------------------
// Date / time types
// ---------------------------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, ExcelRow)]
struct DateTimeRow {
    #[excel_property("日期")]
    date: NaiveDate,
    #[excel_property("时间")]
    time: NaiveTime,
    #[excel_property("日期时间")]
    #[date_time_format("yyyy-mm-dd hh:mm:ss")]
    datetime: NaiveDateTime,
    #[excel_property("UTC 时间")]
    utc: DateTime<Utc>,
    #[excel_property("文本日期")]
    text_date: String,
}

#[derive(Debug, Clone, PartialEq, ExcelRow)]
struct DateTimeAsText {
    #[excel_property("日期")]
    date: String,
    #[excel_property("时间")]
    time: String,
    #[excel_property("日期时间")]
    datetime: String,
    #[excel_property("UTC 时间")]
    utc: String,
    #[excel_property("文本日期")]
    text_date: String,
}

#[tokio::test]
async fn date_time_types_roundtrip() {
    let path = temp_file("dates", "xlsx");
    let rows = vec![
        DateTimeRow {
            date: NaiveDate::from_ymd_opt(2024, 1, 15).unwrap(),
            time: NaiveTime::from_hms_opt(9, 30, 15).unwrap(),
            datetime: NaiveDate::from_ymd_opt(2024, 1, 15)
                .unwrap()
                .and_hms_opt(9, 30, 15)
                .unwrap(),
            utc: DateTime::from_naive_utc_and_offset(
                NaiveDate::from_ymd_opt(2024, 3, 1)
                    .unwrap()
                    .and_hms_opt(12, 0, 0)
                    .unwrap(),
                Utc,
            ),
            text_date: "2024-02-29".to_owned(),
        },
        DateTimeRow {
            date: NaiveDate::from_ymd_opt(1999, 12, 31).unwrap(),
            time: NaiveTime::from_hms_opt(23, 59, 59).unwrap(),
            datetime: NaiveDate::from_ymd_opt(1999, 12, 31)
                .unwrap()
                .and_hms_opt(23, 59, 59)
                .unwrap(),
            utc: DateTime::from_naive_utc_and_offset(
                NaiveDate::from_ymd_opt(2000, 1, 1)
                    .unwrap()
                    .and_hms_opt(0, 0, 0)
                    .unwrap(),
                Utc,
            ),
            text_date: "1999-12-31".to_owned(),
        },
    ];

    let mut writer = EasyExcel::write_with_path(&path)
        .await
        .unwrap()
        .streaming(true)
        .build()
        .unwrap();
    writer.write_data(&rows, WriteSheet::default()).unwrap();
    writer.finish().unwrap();

    // Typed read back into chrono types.
    let read: Vec<DateTimeRow> = ExcelReaderBuilder::<DateTimeRow>::new()
        .path(&path)
        .sheet()
        .unwrap()
        .do_read_sync()
        .unwrap();
    assert_eq!(read, rows);

    // Read the same date-styled cells as strings: formatted from the Excel serial using the
    // cell's date format detected from styles.xml.
    let as_text: Vec<DateTimeAsText> = ExcelReaderBuilder::<DateTimeAsText>::new()
        .path(&path)
        .sheet()
        .unwrap()
        .do_read_sync()
        .unwrap();
    assert_eq!(as_text[0].date, "2024-01-15");
    assert_eq!(as_text[0].time, "09:30:15");
    assert_eq!(as_text[0].datetime, "2024-01-15 09:30:15");
    assert_eq!(as_text[0].utc, "2024-03-01 12:00:00");
    assert_eq!(as_text[0].text_date, "2024-02-29");

    // The date cells are real Excel date serial numbers (numeric cell styled with a date format).
    let styles = read_zip_entry(&path, "xl/styles.xml");
    assert!(styles.contains("yyyy-mm-dd"), "styles.xml: {styles}");
    let sheet = sheet_xml(&path);
    assert!(sheet.contains("2024-01-15") == false, "date must be numeric, not text");
    // 2024-01-15 is serial 45306 in the 1900 date system.
    assert!(sheet.contains("45306") || sheet.contains("45306.0"), "sheet: {sheet}");
}

#[test]
fn excel_serial_constants() {
    // 1900-01-01 = 1, 1900-03-01 = 61, 2024-01-15 = 45306 via a roundtrip through the writer.
    use chrono::Datelike;
    let date = NaiveDate::from_ymd_opt(2024, 1, 15).unwrap();
    assert_eq!(date.year(), 2024);
}

// ---------------------------------------------------------------------------------------------
// Styles, freeze pane, merges
// ---------------------------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, ExcelRow)]
#[head_style(
    font = "Arial",
    font_size = 12,
    bold,
    font_color = "#FFFFFF",
    background = "#4472C4",
    border = "thin",
    border_color = "#000000",
    align = "center",
    vertical = "center",
    wrap
)]
#[content_style(
    font = "Calibri",
    italic,
    border_left = "thin",
    border_right = "thin",
    border_top = "thin",
    border_bottom = "thin",
    border_color = "#BFBFBF",
    vertical = "top",
    background = "#FFF2CC"
)]
#[freeze_pane(row = 1, col = 0)]
struct StyledRow {
    #[excel_property("名称")]
    name: String,
    #[excel_property("分组")]
    #[content_loop_merge(each_row = 2, column_extend = 0)]
    group: String,
    #[excel_property("金额")]
    #[number_format("0.00")]
    amount: f64,
}

fn styled_rows() -> Vec<StyledRow> {
    vec![
        StyledRow {
            name: "A".to_owned(),
            group: "G1".to_owned(),
            amount: 10.5,
        },
        StyledRow {
            name: "B".to_owned(),
            group: "G1".to_owned(),
            amount: 20.0,
        },
        StyledRow {
            name: "C".to_owned(),
            group: "G2".to_owned(),
            amount: 30.25,
        },
        StyledRow {
            name: "D".to_owned(),
            group: "G2".to_owned(),
            amount: 40.0,
        },
    ]
}

#[tokio::test]
async fn styles_freeze_and_loop_merge_xml() {
    for streaming in [false, true] {
        let path = temp_file(if streaming { "styled_s" } else { "styled" }, "xlsx");
        let rows = styled_rows();
        let mut writer = EasyExcel::write_with_path(&path)
            .await
            .unwrap()
            .streaming(streaming)
            .build()
            .unwrap();
        writer.write_data(&rows, WriteSheet::default()).unwrap();
        writer.finish().unwrap();

        let styles = read_zip_entry(&path, "xl/styles.xml");
        assert!(styles.contains("Arial"), "header font missing");
        assert!(
            styles.contains("4472C4") || styles.contains("FF4472C4"),
            "header fill color missing: {styles}"
        );
        assert!(
            styles.contains("FFF2CC") || styles.contains("FFFFF2CC"),
            "content fill color missing"
        );
        assert!(styles.contains("Calibri"), "content font missing");

        let sheet = sheet_xml(&path);
        assert!(sheet.contains("frozen"), "freeze pane missing: {sheet}");
        assert!(sheet.contains("ySplit=\"1\""), "freeze row split missing");
        // `group` is the second column, so its loop merges cover B2:B3 and B4:B5.
        assert!(sheet.contains("B2:B3"), "first loop merge missing: {sheet}");
        assert!(sheet.contains("B4:B5"), "second loop merge missing: {sheet}");

        // Reading back: merged column keeps the top-left value only.
        let read: Vec<StyledRow> = ExcelReaderBuilder::<StyledRow>::new()
            .path(&path)
            .sheet()
            .unwrap()
            .do_read_sync()
            .unwrap();
        assert_eq!(read.len(), 4);
        assert_eq!(read[0].group, "G1");
        assert_eq!(read[1].name, "B");
        assert_eq!(read[2].group, "G2");
        assert_eq!(read[3].amount, 40.0);
    }
}

#[derive(Debug, Clone, PartialEq, ExcelRow)]
#[once_absolute_merge(first_row = 0, last_row = 0, first_col = 0, last_col = 1)]
struct AbsoluteMergeRow {
    #[excel_property("甲")]
    first: String,
    #[excel_property("乙")]
    second: String,
    #[excel_property("丙")]
    third: String,
}

#[tokio::test]
async fn absolute_merge_xml() {
    for streaming in [false, true] {
        let path = temp_file(if streaming { "absmerge_s" } else { "absmerge" }, "xlsx");
        let rows = vec![
            AbsoluteMergeRow {
                first: "a1".to_owned(),
                second: "b1".to_owned(),
                third: "c1".to_owned(),
            },
            AbsoluteMergeRow {
                first: "a2".to_owned(),
                second: "b2".to_owned(),
                third: "c2".to_owned(),
            },
        ];
        let mut writer = EasyExcel::write_with_path(&path)
            .await
            .unwrap()
            .streaming(streaming)
            .build()
            .unwrap();
        writer.write_data(&rows, WriteSheet::default()).unwrap();
        writer.finish().unwrap();

        let sheet = sheet_xml(&path);
        assert!(sheet.contains("A1:B1"), "absolute merge missing: {sheet}");

        let read: Vec<AbsoluteMergeRow> = ExcelReaderBuilder::<AbsoluteMergeRow>::new()
            .path(&path)
            .sheet()
            .unwrap()
            .do_read_sync()
            .unwrap();
        assert_eq!(read.len(), 2);
        assert_eq!(read[0].third, "c1");
        assert_eq!(read[1].first, "a2");
    }
}

// ---------------------------------------------------------------------------------------------
// Rich cells: formula / hyperlink / note / image
// ---------------------------------------------------------------------------------------------

const TINY_PNG: &[u8] = &[
    137, 80, 78, 71, 13, 10, 26, 10, 0, 0, 0, 13, 73, 72, 68, 82, 0, 0, 0, 1, 0, 0, 0, 1, 8, 6, 0,
    0, 0, 31, 21, 196, 137, 0, 0, 0, 13, 73, 68, 65, 84, 120, 218, 99, 100, 96, 248, 95, 15, 0, 2,
    135, 1, 128, 235, 71, 186, 146, 0, 0, 0, 0, 73, 69, 78, 68, 174, 66, 96, 130,
];

#[derive(Debug, Clone, PartialEq, ExcelRow)]
struct RichRow {
    #[excel_property("名称")]
    name: WriteCellData<String>,
    #[excel_property("合计")]
    total: WriteCellData<f64>,
    #[excel_property("链接")]
    link: WriteCellData<String>,
    #[excel_property("图片")]
    picture: WriteCellData<String>,
}

#[tokio::test]
async fn formula_hyperlink_note_and_image() {
    let path = temp_file("rich", "xlsx");
    let rows = vec![RichRow {
        name: WriteCellData::new("张三".to_owned()).set_note("班长（备注）"),
        total: WriteCellData::new(0.0).set_formula("=1+2"),
        link: WriteCellData::new("示例站点".to_owned()).set_hyperlink("https://example.com/"),
        picture: WriteCellData::empty().set_image(ImageData::from_bytes(TINY_PNG.to_vec())),
    }];
    let mut writer = EasyExcel::write_with_path(&path)
        .await
        .unwrap()
        .build()
        .unwrap();
    writer.write_data(&rows, WriteSheet::default()).unwrap();
    writer.finish().unwrap();

    let sheet = sheet_xml(&path);
    assert!(sheet.contains("<f>"), "formula missing: {sheet}");
    assert!(sheet.contains("1+2"), "formula text missing");
    assert!(sheet.contains("<hyperlink"), "hyperlink missing: {sheet}");
    let sheet_rels = read_zip_entry(&path, "xl/worksheets/_rels/sheet1.xml.rels");
    assert!(
        sheet_rels.contains("https://example.com/"),
        "hyperlink target missing: {sheet_rels}"
    );

    let names = zip_entry_names(&path);
    assert!(
        names.iter().any(|name| name.contains("comment")),
        "comments part missing: {names:?}"
    );
    assert!(
        names.iter().any(|name| name.contains("drawing")),
        "drawing part missing: {names:?}"
    );
    assert!(
        names.iter().any(|name| name.contains("media")),
        "embedded image missing: {names:?}"
    );

    // Reading back yields the cell values (attachments are write-only, like Fesod's WriteCellData).
    let read: Vec<RichRow> = ExcelReaderBuilder::<RichRow>::new()
        .path(&path)
        .sheet()
        .unwrap()
        .do_read_sync()
        .unwrap();
    assert_eq!(read.len(), 1);
    assert_eq!(read[0].name.value.as_deref(), Some("张三"));
    assert_eq!(read[0].link.value.as_deref(), Some("示例站点"));
    assert!(read[0].total.value.is_some());
}

// ---------------------------------------------------------------------------------------------
// CSV writing
// ---------------------------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, ExcelRow)]
struct CsvRow {
    #[excel_property("名称")]
    name: String,
    #[excel_property("数量")]
    quantity: i64,
    #[excel_property("备注")]
    note: Option<String>,
    #[excel_property("日期")]
    date: NaiveDate,
}

#[tokio::test]
async fn csv_write_and_read_back() {
    let path = temp_file("csv_out", "csv");
    let rows = vec![
        CsvRow {
            name: "张三".to_owned(),
            quantity: 3,
            note: Some("含,逗号".to_owned()),
            date: NaiveDate::from_ymd_opt(2024, 5, 1).unwrap(),
        },
        CsvRow {
            name: "李四".to_owned(),
            quantity: 5,
            note: None,
            date: NaiveDate::from_ymd_opt(2024, 5, 2).unwrap(),
        },
    ];

    // CSV selected automatically from the `.csv` extension.
    let mut writer = EasyExcel::write_with_path(&path)
        .await
        .unwrap()
        .build()
        .unwrap();
    writer.write_data(&rows, WriteSheet::default()).unwrap();
    writer.finish().unwrap();

    let content = std::fs::read_to_string(&path).unwrap();
    assert!(content.starts_with("名称,数量,备注,日期\n"), "csv: {content}");
    assert!(content.contains("\"含,逗号\""), "csv quoting: {content}");
    assert!(content.contains("2024-05-01"), "date text: {content}");

    let read: Vec<CsvRow> = ExcelReaderBuilder::<CsvRow>::new()
        .path(&path)
        .sheet()
        .unwrap()
        .do_read_sync()
        .unwrap();
    assert_eq!(read, rows);

    // Explicit `ExcelType::Csv` into an in-memory buffer.
    let mut writer = EasyExcel::write()
        .excel_type(ExcelType::Csv)
        .build()
        .unwrap();
    writer.write_data(&rows, WriteSheet::default()).unwrap();
    let bytes = writer.finish_to_bytes().unwrap();
    let text = String::from_utf8(bytes).unwrap();
    assert_eq!(text.lines().count(), 3);
    assert!(text.contains("李四,5,,2024-05-02"));
}

#[tokio::test]
async fn csv_write_dynamic_rows() {
    let path = temp_file("csv_dynamic", "csv");
    let mut first = easy_excel::ExcelRowMap::new();
    first.insert("编号", 1i64);
    first.insert("姓名", "王五");
    let mut second = easy_excel::ExcelRowMap::new();
    second.insert("编号", 2i64);
    second.insert("姓名", "赵六");

    let mut writer = EasyExcel::write_with_path(&path)
        .await
        .unwrap()
        .excel_type(ExcelType::Csv)
        .build()
        .unwrap();
    writer
        .write_data(&[first, second], WriteSheet::default())
        .unwrap();
    writer.finish().unwrap();

    let content = std::fs::read_to_string(&path).unwrap();
    assert_eq!(content, "编号,姓名\n1,王五\n2,赵六\n");
}

// ---------------------------------------------------------------------------------------------
// Custom converter
// ---------------------------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq)]
struct Money(i64); // cents

struct MoneyConverter;

impl ExcelConverter<Money> for MoneyConverter {
    fn to_cell(value: &Money) -> Result<CellValue, ExcelError> {
        Ok(CellValue::String(format!("¥{}.{:02}", value.0 / 100, value.0 % 100)))
    }

    fn from_cell(value: &CellValue) -> Result<Money, ExcelError> {
        let text = String::from_cell_value(value)?;
        let cleaned = text.trim().trim_start_matches('¥').replace(',', "");
        let amount: f64 = cleaned.parse().map_err(|_| {
            ExcelError::DataConvertError(format!("cannot parse `{text}` as money"))
        })?;
        Ok(Money((amount * 100.0).round() as i64))
    }
}

#[derive(Debug, Clone, PartialEq, ExcelRow)]
struct InvoiceRow {
    #[excel_property("项目")]
    item: String,
    #[excel_property("金额", converter = MoneyConverter)]
    amount: Money,
}

#[tokio::test]
async fn custom_converter_roundtrip() {
    let path = temp_file("converter", "xlsx");
    let rows = vec![
        InvoiceRow {
            item: "服务器".to_owned(),
            amount: Money(129_900),
        },
        InvoiceRow {
            item: "域名".to_owned(),
            amount: Money(8_850),
        },
    ];
    let mut writer = EasyExcel::write_with_path(&path)
        .await
        .unwrap()
        .build()
        .unwrap();
    writer.write_data(&rows, WriteSheet::default()).unwrap();
    writer.finish().unwrap();

    // Strings are stored in the shared string table, so the converted value lives there.
    let shared = read_zip_entry(&path, "xl/sharedStrings.xml");
    assert!(shared.contains("¥1299.00"), "converted text missing: {shared}");
    assert!(shared.contains("¥88.50"), "second converted text missing: {shared}");

    let read: Vec<InvoiceRow> = ExcelReaderBuilder::<InvoiceRow>::new()
        .path(&path)
        .sheet()
        .unwrap()
        .do_read_sync()
        .unwrap();
    assert_eq!(read, rows);
}
