use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use easy_excel::{
    AnalysisContext, CellValue, ExcelError, ExcelReaderBuilder, ExcelRow, ExcelRowMap, EasyExcel,
    EasyExcelFactory, ReadListener, WriteSheet,
};

#[derive(Debug, Clone, PartialEq, ExcelRow)]
struct User {
    #[excel_property("编号")]
    id: i64,
    #[excel_property("姓名")]
    name: String,
    #[excel_property("分数")]
    score: f64,
    #[excel_property("启用")]
    active: bool,
    #[excel_property("备注")]
    note: Option<String>,
}

fn sample_users() -> Vec<User> {
    vec![
        User {
            id: 1,
            name: "张三".to_owned(),
            score: 88.5,
            active: true,
            note: Some("班长".to_owned()),
        },
        User {
            id: 2,
            name: "李四".to_owned(),
            score: 92.0,
            active: false,
            note: None,
        },
        User {
            id: 3,
            name: "王五".to_owned(),
            score: 67.25,
            active: true,
            note: Some("转学生".to_owned()),
        },
    ]
}

fn temp_xlsx(name: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("easy-excel-tests");
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join(format!("{name}_{}.xlsx", std::process::id()));
    let _ = std::fs::remove_file(&path);
    path
}

#[derive(Clone, Default)]
struct CollectingListener {
    rows: Arc<Mutex<Vec<User>>>,
    contexts: Arc<Mutex<Vec<(usize, String, u64)>>>,
    finished: Arc<Mutex<bool>>,
}

impl ReadListener<User> for CollectingListener {
    fn invoke(&mut self, data: &User, context: &mut AnalysisContext) -> Result<(), ExcelError> {
        self.rows.lock().unwrap().push(data.clone());
        self.contexts.lock().unwrap().push((
            context.sheet_index(),
            context.sheet_name().to_owned(),
            context.row_index(),
        ));
        Ok(())
    }

    fn do_after_all_analysed(&mut self, _context: &mut AnalysisContext) {
        *self.finished.lock().unwrap() = true;
    }
}

#[tokio::test]
async fn write_then_read_back_with_listener() {
    let path = temp_xlsx("listener");
    let users = sample_users();

    EasyExcel::write_with_path(&path)
        .await
        .unwrap()
        .sheet_with_name("用户")
        .unwrap()
        .do_write(&users)
        .unwrap();

    assert!(path.exists());

    let listener = CollectingListener::default();
    EasyExcel::read_with_path_head_and_listener::<User, _, _>(&path, listener.clone())
        .await
        .unwrap()
        .sheet()
        .unwrap()
        .do_read()
        .unwrap();

    assert_eq!(*listener.rows.lock().unwrap(), users);
    assert!(*listener.finished.lock().unwrap());

    // header row (0) is skipped, data starts at row 1 on the named sheet
    assert_eq!(
        *listener.contexts.lock().unwrap(),
        vec![
            (0, "用户".to_owned(), 1),
            (0, "用户".to_owned(), 2),
            (0, "用户".to_owned(), 3),
        ]
    );
}

#[tokio::test]
async fn write_then_read_sync_and_numbers_keep_their_types() {
    let path = temp_xlsx("sync");
    let users = sample_users();

    EasyExcel::write_with_path(&path)
        .await
        .unwrap()
        .sheet()
        .unwrap()
        .do_write(&users)
        .unwrap();

    let rows = ExcelReaderBuilder::<User>::new()
        .path(&path)
        .sheet()
        .unwrap()
        .do_read_sync()
        .unwrap();
    assert_eq!(rows, users);
}

#[tokio::test]
async fn read_without_head_class_returns_dynamic_rows() {
    let path = temp_xlsx("dynamic_rows");
    let users = sample_users();

    EasyExcel::write_with_path(&path)
        .await
        .unwrap()
        .sheet()
        .unwrap()
        .do_write(&users)
        .unwrap();

    let rows: Vec<ExcelRowMap> = EasyExcel::read_with_path(&path)
        .await
        .unwrap()
        .sheet()
        .unwrap()
        .do_read_sync()
        .unwrap();

    assert_eq!(rows.len(), 3);
    assert_eq!(
        rows[0].headers(),
        &["编号".to_owned(), "姓名".to_owned(), "分数".to_owned(), "启用".to_owned(), "备注".to_owned()]
    );
    assert_eq!(rows[0].value::<i64>("编号").unwrap(), Some(1));
    assert_eq!(rows[0].value::<String>("姓名").unwrap().as_deref(), Some("张三"));
    assert_eq!(rows[0].value::<f64>("分数").unwrap(), Some(88.5));
    assert_eq!(rows[0].value::<bool>("启用").unwrap(), Some(true));
    assert_eq!(rows[0].value::<String>("备注").unwrap().as_deref(), Some("班长"));
    // `note: None` is a blank cell
    assert_eq!(rows[1].value::<String>("备注").unwrap(), None);
    assert_eq!(rows[1].cell("备注"), Some(&CellValue::Empty));
}

#[tokio::test]
async fn multiple_sheets_and_sheet_selection() {
    let path = temp_xlsx("multi_sheet");
    let first = sample_users();
    let second = vec![User {
        id: 10,
        name: "赵六".to_owned(),
        score: 100.0,
        active: true,
        note: None,
    }];

    let mut writer = EasyExcel::write_with_path(&path)
        .await
        .unwrap()
        .build()
        .unwrap();

    let mut sheet_a = WriteSheet::default();
    sheet_a.set_sheet_name("A");
    writer.write_data(&first, sheet_a).unwrap();

    let mut sheet_b = WriteSheet::default();
    sheet_b.set_sheet_name("B");
    writer.write_data(&second, sheet_b).unwrap();

    writer.finish().unwrap();

    // read one sheet by name
    let rows_b = ExcelReaderBuilder::<User>::new()
        .path(&path)
        .sheet_by_name("B")
        .unwrap()
        .do_read_sync()
        .unwrap();
    assert_eq!(rows_b, second);

    // read one sheet by number
    let rows_a = ExcelReaderBuilder::<User>::new()
        .path(&path)
        .sheet_by_number(0)
        .unwrap()
        .do_read_sync()
        .unwrap();
    assert_eq!(rows_a, first);

    // read all sheets in order
    let all = ExcelReaderBuilder::<User>::new()
        .path(&path)
        .do_read_all_sync()
        .unwrap();
    let mut expected = first;
    expected.extend(second);
    assert_eq!(all, expected);

    // selecting a missing sheet reports an error
    let missing = ExcelReaderBuilder::<User>::new()
        .path(&path)
        .sheet_by_name("NoSuchSheet")
        .unwrap()
        .do_read_sync();
    assert!(missing.is_err());
}

#[tokio::test]
async fn write_maps_in_memory_and_read_from_stream() {
    let mut rows: Vec<ExcelRowMap> = Vec::new();
    for row in 0..3 {
        let mut map = ExcelRowMap::new();
        map.insert("a", row);
        map.insert("b", row * 10);
        rows.push(map);
    }

    let mut writer = EasyExcel::write().build().unwrap();
    writer.write_data(&rows, WriteSheet::default()).unwrap();
    let bytes = writer.finish_to_bytes().unwrap();
    assert!(bytes.starts_with(b"PK\x03\x04"));

    let read_rows: Vec<ExcelRowMap> = EasyExcel::read_with_r(Cursor::new(bytes))
        .sheet()
        .unwrap()
        .do_read_sync()
        .unwrap();
    assert_eq!(read_rows.len(), 3);
    assert_eq!(read_rows[2].value::<i64>("a").unwrap(), Some(2));
    assert_eq!(read_rows[2].value::<i64>("b").unwrap(), Some(20));
}

#[tokio::test]
async fn empty_data_still_writes_a_valid_workbook() {
    let path = temp_xlsx("empty");
    let users: Vec<User> = Vec::new();

    EasyExcel::write_with_path(&path)
        .await
        .unwrap()
        .sheet_with_name("空表")
        .unwrap()
        .do_write(&users)
        .unwrap();

    let rows = ExcelReaderBuilder::<User>::new()
        .path(&path)
        .sheet()
        .unwrap()
        .do_read_sync()
        .unwrap();
    assert!(rows.is_empty());
}

#[tokio::test]
async fn num_rows_limits_the_result() {
    let path = temp_xlsx("num_rows");
    let users = sample_users();

    EasyExcel::write_with_path(&path)
        .await
        .unwrap()
        .sheet()
        .unwrap()
        .do_write(&users)
        .unwrap();

    let rows = ExcelReaderBuilder::<User>::new()
        .path(&path)
        .num_rows(2)
        .sheet()
        .unwrap()
        .do_read_sync()
        .unwrap();
    assert_eq!(rows, users[..2]);
}

#[tokio::test]
async fn read_csv_coerces_text_into_typed_fields() {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("easy-excel-tests");
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join(format!("csv_test_{}.csv", std::process::id()));
    std::fs::write(&path, "编号,姓名,分数,启用,备注\n1,张三,88.5,true,班长\n2,李四,92,false,\n")
        .unwrap();

    let rows = ExcelReaderBuilder::<User>::new()
        .path(&path)
        .sheet()
        .unwrap()
        .do_read_sync()
        .unwrap();

    assert_eq!(
        rows,
        vec![
            User {
                id: 1,
                name: "张三".to_owned(),
                score: 88.5,
                active: true,
                note: Some("班长".to_owned()),
            },
            User {
                id: 2,
                name: "李四".to_owned(),
                score: 92.0,
                active: false,
                note: None,
            },
        ]
    );
}

// ---------------------------------------------------------------------------
// EasyExcel-style annotation tests
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, ExcelRow)]
struct Ordered {
    #[excel_property("默认顺序A")]
    a: String,
    #[excel_property("默认顺序B")]
    b: String,
    #[excel_property(value = "固定第0列", index = 0)]
    fixed: String,
    #[excel_property(value = "排最前", order = 0)]
    first: String,
}

#[tokio::test]
async fn excel_property_index_and_order_control_column_positions() {
    let path = temp_xlsx("index_order");
    let data = vec![Ordered {
        a: "a1".to_owned(),
        b: "b1".to_owned(),
        fixed: "f1".to_owned(),
        first: "o1".to_owned(),
    }];

    // column order must be: fixed(index=0), first(order=0), a, b
    assert_eq!(
        Ordered::excel_columns()
            .unwrap()
            .iter()
            .map(|c| c.headers.join("/"))
            .collect::<Vec<_>>(),
        vec!["默认顺序A", "默认顺序B", "固定第0列", "排最前"]
    );

    EasyExcel::write_with_path(&path)
        .await
        .unwrap()
        .sheet()
        .unwrap()
        .do_write(&data)
        .unwrap();

    let dynamic: Vec<ExcelRowMap> = ExcelReaderBuilder::<ExcelRowMap>::new()
        .path(&path)
        .sheet()
        .unwrap()
        .do_read_sync()
        .unwrap();
    assert_eq!(
        dynamic[0].headers(),
        &[
            "固定第0列".to_owned(),
            "排最前".to_owned(),
            "默认顺序A".to_owned(),
            "默认顺序B".to_owned()
        ]
    );
    assert_eq!(dynamic[0].value::<String>("固定第0列").unwrap().as_deref(), Some("f1"));
    assert_eq!(dynamic[0].value::<String>("排最前").unwrap().as_deref(), Some("o1"));

    let typed = ExcelReaderBuilder::<Ordered>::new()
        .path(&path)
        .sheet()
        .unwrap()
        .do_read_sync()
        .unwrap();
    assert_eq!(typed, data);
}

#[derive(Debug, Clone, PartialEq, ExcelRow)]
struct WithIgnore {
    #[excel_property("名称")]
    name: String,
    #[excel_ignore]
    secret: i64,
    #[excel_property("年龄")]
    age: u32,
}

#[derive(Debug, Clone, PartialEq, ExcelRow)]
struct PartialAnnotated {
    #[excel_property("名称")]
    name: String,
    #[excel_property("年龄")]
    age: u32,
    // no `#[excel_property]`: exported by default with the Rust field name as header
    remark: String,
}

#[tokio::test]
async fn excel_ignore_skips_fields_and_unannotated_uses_field_name() {
    let path = temp_xlsx("ignore");

    let data = vec![WithIgnore {
        name: "张三".to_owned(),
        secret: 42,
        age: 20,
    }];
    EasyExcel::write_with_path(&path)
        .await
        .unwrap()
        .sheet()
        .unwrap()
        .do_write(&data)
        .unwrap();

    let rows: Vec<ExcelRowMap> = ExcelReaderBuilder::<ExcelRowMap>::new()
        .path(&path)
        .sheet()
        .unwrap()
        .do_read_sync()
        .unwrap();
    assert_eq!(rows[0].headers(), &["名称".to_owned(), "年龄".to_owned()]);

    let typed = ExcelReaderBuilder::<WithIgnore>::new()
        .path(&path)
        .sheet()
        .unwrap()
        .do_read_sync()
        .unwrap();
    // ignored fields are not written and come back as Default on read
    assert_eq!(
        typed,
        vec![WithIgnore {
            name: "张三".to_owned(),
            secret: 0,
            age: 20,
        }]
    );

    // fields without `#[excel_property]` are exported using the field name as header
    let path2 = temp_xlsx("partial_annotated");
    let data2 = vec![PartialAnnotated {
        name: "李四".to_owned(),
        age: 30,
        remark: "remark".to_owned(),
    }];
    EasyExcel::write_with_path(&path2)
        .await
        .unwrap()
        .sheet()
        .unwrap()
        .do_write(&data2)
        .unwrap();

    let rows2: Vec<ExcelRowMap> = ExcelReaderBuilder::<ExcelRowMap>::new()
        .path(&path2)
        .sheet()
        .unwrap()
        .do_read_sync()
        .unwrap();
    assert_eq!(
        rows2[0].headers(),
        &["名称".to_owned(), "年龄".to_owned(), "remark".to_owned()]
    );

    let typed2 = ExcelReaderBuilder::<PartialAnnotated>::new()
        .path(&path2)
        .sheet()
        .unwrap()
        .do_read_sync()
        .unwrap();
    assert_eq!(typed2, data2);
}

#[derive(Debug, Clone, PartialEq, ExcelRow)]
struct MultiHeader {
    #[excel_property(value = ["基本信息", "姓名"])]
    name: String,
    #[excel_property(value = ["基本信息", "年龄"])]
    age: i64,
    #[excel_property("备注")]
    note: String,
}

#[tokio::test]
async fn multi_level_headers() {
    let path = temp_xlsx("multi_header");
    let data = vec![MultiHeader {
        name: "张三".to_owned(),
        age: 20,
        note: "hi".to_owned(),
    }];

    EasyExcel::write_with_path(&path)
        .await
        .unwrap()
        .sheet()
        .unwrap()
        .do_write(&data)
        .unwrap();

    // dynamic read uses the leaf header row
    let dynamic: Vec<ExcelRowMap> = ExcelReaderBuilder::<ExcelRowMap>::new()
        .path(&path)
        .head_row_number(2)
        .sheet()
        .unwrap()
        .do_read_sync()
        .unwrap();
    assert_eq!(
        dynamic[0].headers(),
        &["姓名".to_owned(), "年龄".to_owned(), "备注".to_owned()]
    );

    // typed read derives head_row_number = 2 from the annotation depth
    let typed = ExcelReaderBuilder::<MultiHeader>::new()
        .path(&path)
        .sheet()
        .unwrap()
        .do_read_sync()
        .unwrap();
    assert_eq!(typed, data);
}

#[derive(Debug, Clone, PartialEq, ExcelRow)]
#[column_width(25)]
#[head_row_height(22)]
#[content_row_height(18)]
struct Styled {
    #[excel_property("名称")]
    name: String,
    #[excel_property("金额")]
    #[number_format("0.00")]
    amount: f64,
    #[excel_property(value = "日期", format = "yyyy-mm-dd")]
    date: String,
    #[column_width(40)]
    #[excel_property("备注")]
    note: String,
}

#[tokio::test]
async fn width_height_and_format_attributes_are_accepted() {
    let path = temp_xlsx("styled");
    let data = vec![Styled {
        name: "张三".to_owned(),
        amount: 12.5,
        date: "2026-12-31".to_owned(),
        note: "hi".to_owned(),
    }];

    EasyExcel::write_with_path(&path)
        .await
        .unwrap()
        .sheet()
        .unwrap()
        .do_write(&data)
        .unwrap();

    let typed = ExcelReaderBuilder::<Styled>::new()
        .path(&path)
        .sheet()
        .unwrap()
        .do_read_sync()
        .unwrap();
    assert_eq!(typed, data);
}

#[derive(Debug, Clone, PartialEq, ExcelRow)]
struct Simple {
    #[excel_property("编号")]
    id: i64,
    #[excel_property("姓名")]
    name: String,
}

#[tokio::test]
async fn typed_read_matches_file_columns_by_header_name() {
    let path = temp_xlsx("header_matching");
    let mut row = ExcelRowMap::new();
    // reversed order compared to the struct definition
    row.insert("姓名", "张三");
    row.insert("编号", 7);

    EasyExcel::write_with_path(&path)
        .await
        .unwrap()
        .sheet()
        .unwrap()
        .do_write(&[row])
        .unwrap();

    let typed = ExcelReaderBuilder::<Simple>::new()
        .path(&path)
        .sheet()
        .unwrap()
        .do_read_sync()
        .unwrap();
    assert_eq!(
        typed,
        vec![Simple {
            id: 7,
            name: "张三".to_owned(),
        }]
    );
}

// ---------------------------------------------------------------------------
// Web-server oriented features: streaming write / range read
// ---------------------------------------------------------------------------

#[tokio::test]
async fn streaming_write_roundtrip_to_file_and_buffer() {
    let path = temp_xlsx("streaming_write");
    let users = sample_users();

    // streaming to a file
    let mut writer = EasyExcel::write_with_path(&path)
        .await
        .unwrap()
        .streaming(true)
        .build()
        .unwrap();
    assert!(writer.is_streaming());
    let mut sheet = WriteSheet::default();
    sheet.set_sheet_name("用户");
    writer.write_data(&users, sheet).unwrap();
    writer.finish().unwrap();

    let rows = ExcelReaderBuilder::<User>::new()
        .path(&path)
        .sheet()
        .unwrap()
        .do_read_sync()
        .unwrap();
    assert_eq!(rows, users);

    // streaming to an in-memory buffer (no temp file)
    let mut writer = EasyExcel::write().streaming(true).build().unwrap();
    writer.write_data(&users, WriteSheet::default()).unwrap();
    let bytes = writer.finish_to_bytes().unwrap();
    assert!(bytes.starts_with(b"PK\x03\x04"));

    let rows: Vec<ExcelRowMap> = EasyExcel::read_with_r(Cursor::new(bytes))
        .sheet()
        .unwrap()
        .do_read_sync()
        .unwrap();
    assert_eq!(rows.len(), users.len());
    assert_eq!(
        rows[0].value::<String>("姓名").unwrap().as_deref(),
        Some("张三")
    );
}

#[tokio::test]
async fn streaming_write_sheets_are_sequential() {
    let path = temp_xlsx("streaming_sheets");
    let users = sample_users();

    let mut writer = EasyExcel::write_with_path(&path)
        .await
        .unwrap()
        .streaming(true)
        .build()
        .unwrap();

    let mut sheet_a = WriteSheet::default();
    sheet_a.set_sheet_name("A");
    writer.write_data(&users, sheet_a.clone()).unwrap();

    let mut sheet_b = WriteSheet::default();
    sheet_b.set_sheet_name("B");
    writer.write_data(&users[..1], sheet_b).unwrap();

    // going back to a previous sheet is rejected in streaming mode
    assert!(writer.write_data(&users, sheet_a).is_err());

    writer.finish().unwrap();

    let rows_b = ExcelReaderBuilder::<User>::new()
        .path(&path)
        .sheet_by_name("B")
        .unwrap()
        .do_read_sync()
        .unwrap();
    assert_eq!(rows_b, users[..1]);

    let all = ExcelReaderBuilder::<User>::new()
        .path(&path)
        .do_read_all_sync()
        .unwrap();
    assert_eq!(all.len(), 4);
}

#[tokio::test]
async fn streaming_write_large_dataset_roundtrip() {
    let path = temp_xlsx("streaming_large");
    let data: Vec<Simple> = (0..5000)
        .map(|i| Simple {
            id: i,
            name: format!("用户{i}"),
        })
        .collect();

    let mut writer = EasyExcel::write_with_path(&path)
        .await
        .unwrap()
        .streaming(true)
        .build()
        .unwrap();
    writer.write_data(&data, WriteSheet::default()).unwrap();
    writer.finish().unwrap();

    let rows = ExcelReaderBuilder::<Simple>::new()
        .path(&path)
        .sheet()
        .unwrap()
        .do_read_sync()
        .unwrap();
    assert_eq!(rows.len(), data.len());
    assert_eq!(rows[0], data[0]);
    assert_eq!(rows[4999], data[4999]);
}

#[tokio::test]
async fn range_read_with_start_row_and_num_rows() {
    let path = temp_xlsx("range_read");
    let data: Vec<Simple> = (0..10)
        .map(|i| Simple {
            id: i,
            name: format!("用户{i}"),
        })
        .collect();

    EasyExcel::write_with_path(&path)
        .await
        .unwrap()
        .sheet()
        .unwrap()
        .do_write(&data)
        .unwrap();

    // slice [2, 5) of the data rows
    let rows = ExcelReaderBuilder::<Simple>::new()
        .path(&path)
        .sheet()
        .unwrap()
        .start_row(2)
        .num_rows(3)
        .do_read_sync()
        .unwrap();
    assert_eq!(rows, data[2..5]);

    // workbook-level options apply to every sheet
    let rows = ExcelReaderBuilder::<Simple>::new()
        .path(&path)
        .start_row(8)
        .num_rows(10)
        .sheet()
        .unwrap()
        .do_read_sync()
        .unwrap();
    assert_eq!(rows, data[8..]);

    // start_row beyond the end yields no rows
    let rows = ExcelReaderBuilder::<Simple>::new()
        .path(&path)
        .sheet()
        .unwrap()
        .start_row(100)
        .do_read_sync()
        .unwrap();
    assert!(rows.is_empty());
}

#[tokio::test]
async fn streaming_write_multiple_batches_appends_rows() {
    let path = temp_xlsx("streaming_batches");
    let mut writer = EasyExcel::write_with_path(&path)
        .await
        .unwrap()
        .streaming(true)
        .build()
        .unwrap();
    for _ in 0..3 {
        writer.write_data(&sample_users(), WriteSheet::default()).unwrap();
    }
    writer.finish().unwrap();

    let rows = ExcelReaderBuilder::<User>::new()
        .path(&path)
        .sheet()
        .unwrap()
        .do_read_sync()
        .unwrap();
    assert_eq!(rows.len(), 9);
}

#[tokio::test]
async fn streaming_write_to_write_only_sink() {
    use std::io::Write;
    use std::sync::{Arc, Mutex};

    struct ChannelSink(Arc<Mutex<Vec<u8>>>);

    impl Write for ChannelSink {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(buf);
            Ok(buf.len())
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    let sink = Arc::new(Mutex::new(Vec::new()));
    let users = sample_users();

    let mut writer = EasyExcel::write_with_w(ChannelSink(sink.clone()))
        .streaming(true)
        .build()
        .unwrap();
    writer.write_data(&users, WriteSheet::default()).unwrap();
    writer.finish().unwrap();

    let bytes = sink.lock().unwrap().clone();
    assert!(bytes.starts_with(b"PK\x03\x04"));

    let rows = ExcelReaderBuilder::<User>::new()
        .bytes(bytes)
        .sheet()
        .unwrap()
        .do_read_sync()
        .unwrap();
    assert_eq!(rows, users);
}

#[derive(Debug, Clone, PartialEq, ExcelRow)]
struct OwnedRow {
    #[excel_property("编号")]
    id: i64,
    #[excel_property("名称")]
    name: String,
    #[excel_property("备注")]
    note: Option<String>,
    #[excel_ignore]
    internal: String,
}

#[tokio::test]
async fn owned_write_moves_strings_and_roundtrips() {
    let path = temp_xlsx("owned_write");
    let rows = vec![
        OwnedRow {
            id: 1,
            name: "甲".to_owned(),
            note: Some("n1".to_owned()),
            internal: "ignored".to_owned(),
        },
        OwnedRow {
            id: 2,
            name: "乙".to_owned(),
            note: None,
            internal: "ignored".to_owned(),
        },
    ];

    let mut writer = EasyExcel::write_with_path(&path)
        .await
        .unwrap()
        .streaming(true)
        .build()
        .unwrap();
    writer
        .write_data_owned(rows.clone(), WriteSheet::default())
        .unwrap();
    writer.finish().unwrap();

    let read: Vec<OwnedRow> = ExcelReaderBuilder::<OwnedRow>::new()
        .path(&path)
        .sheet()
        .unwrap()
        .do_read_sync()
        .unwrap();
    assert_eq!(
        read,
        vec![
            OwnedRow {
                id: 1,
                name: "甲".to_owned(),
                note: Some("n1".to_owned()),
                internal: String::new(),
            },
            OwnedRow {
                id: 2,
                name: "乙".to_owned(),
                note: None,
                internal: String::new(),
            },
        ]
    );

    // `ExcelRowMap` with owned rows: headers and cells are moved into the sheet as-is.
    let path2 = temp_xlsx("owned_write_map");
    let mut map1 = ExcelRowMap::new();
    map1.insert("编号", 10i64);
    map1.insert("名称", "丙");
    let mut map2 = ExcelRowMap::new();
    map2.insert("编号", 11i64);
    map2.insert("名称", "丁");
    let mut writer = EasyExcel::write_with_path(&path2)
        .await
        .unwrap()
        .streaming(true)
        .build()
        .unwrap();
    writer
        .write_data_owned(vec![map1, map2], WriteSheet::default())
        .unwrap();
    writer.finish().unwrap();
    let maps: Vec<ExcelRowMap> = ExcelReaderBuilder::<ExcelRowMap>::new()
        .path(&path2)
        .sheet()
        .unwrap()
        .do_read_sync()
        .unwrap();
    assert_eq!(maps.len(), 2);
    assert_eq!(maps[0].value::<i64>("编号").unwrap(), Some(10));
    assert_eq!(maps[0].value::<String>("名称").unwrap().as_deref(), Some("丙"));
    assert_eq!(maps[1].value::<String>("名称").unwrap().as_deref(), Some("丁"));
}

#[tokio::test]
async fn compression_level_option_roundtrips_and_validates() {
    let path = temp_xlsx("compression_level");
    let users = sample_users();
    let mut writer = EasyExcel::write_with_path(&path)
        .await
        .unwrap()
        .compression_level(1)
        .build()
        .unwrap();
    writer.write_data(&users, WriteSheet::default()).unwrap();
    writer.finish().unwrap();

    let read: Vec<User> = ExcelReaderBuilder::<User>::new()
        .path(&path)
        .sheet()
        .unwrap()
        .do_read_sync()
        .unwrap();
    assert_eq!(read, users);

    let invalid = EasyExcel::write_with_path(&path)
        .await
        .unwrap()
        .compression_level(0)
        .build();
    assert!(matches!(invalid, Err(ExcelError::GenerateError(_))));
}
