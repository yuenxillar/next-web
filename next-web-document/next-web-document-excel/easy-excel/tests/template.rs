use std::io::Read;
use std::path::{Path, PathBuf};

use easy_excel::{
    CellValue, EasyExcel, EasyExcelFactory, ExcelReaderBuilder, ExcelRow, ExcelRowMap, FillConfig,
    FillDirection, WriteSheet,
};
use zip::ZipArchive;

fn temp_file(name: &str, extension: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("easy-excel-template");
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

/// Write a template with no header row (every row is written exactly as given).
async fn write_template(path: &Path, rows: &[&[&str]], streaming: bool) {
    let data: Vec<Vec<CellValue>> = rows
        .iter()
        .map(|row| {
            row.iter()
                .map(|text| CellValue::String((*text).to_owned()))
                .collect()
        })
        .collect();
    let mut writer = EasyExcel::write_with_path(path)
        .await
        .unwrap()
        .streaming(streaming)
        .build()
        .unwrap();
    writer.write_data(&data, WriteSheet::default()).unwrap();
    writer.finish().unwrap();
}

fn item(name: &str, qty: i64) -> ExcelRowMap {
    let mut map = ExcelRowMap::new();
    map.insert("name", name);
    map.insert("qty", qty);
    map
}

fn read_all(path: &Path) -> Vec<ExcelRowMap> {
    ExcelReaderBuilder::<ExcelRowMap>::new()
        .path(path)
        .head_row_number(0)
        .sheet()
        .unwrap()
        .do_read_sync()
        .unwrap()
}

#[tokio::test]
async fn template_variables_and_list_fill_with_shift() {
    let template = temp_file("order_tpl", "xlsx");
    let output = temp_file("order_out", "xlsx");
    write_template(
        &template,
        &[
            &["标题", "{title}", "说明"],
            &["名称", "数量", "备注"],
            &["{.name}", "{.qty}", "line"],
            &["合计", "100", "footer"],
        ],
        false,
    )
    .await;

    // Replace the variable, then fill the list twice (second call appends rows).
    let mut writer = EasyExcel::write_with_path(&output)
        .await
        .unwrap()
        .with_template(&template)
        .build()
        .unwrap();

    let mut vars = ExcelRowMap::new();
    vars.insert("title", "订单");
    writer.fill_variables(&vars).unwrap();
    writer
        .fill_list(&[item("苹果", 2), item("香蕉", 5)], FillConfig::default())
        .unwrap();
    writer
        .fill_list(&[item("橙子", 7)], FillConfig::default())
        .unwrap();
    writer.finish().unwrap();

    let sheet = read_zip_entry(&output, "xl/worksheets/sheet1.xml");
    // Footer (template row 4) is pushed past the three generated data rows -> row 6.
    assert!(sheet.contains("<row r=\"6\""), "footer row should be row 6: {sheet}");
    assert!(!sheet.contains("{title}"), "variable placeholder left: {sheet}");
    assert!(!sheet.contains("{.name}"), "list placeholder left: {sheet}");
    assert!(sheet.contains("订单"), "variable not filled: {sheet}");
    assert!(sheet.contains("苹果") && sheet.contains("香蕉") && sheet.contains("橙子"));
    assert!(sheet.contains("<v>2</v>") && sheet.contains("<v>5</v>") && sheet.contains("<v>7</v>"));

    let rows = read_all(&output);
    assert_eq!(rows.len(), 6);
    assert_eq!(rows[0].value::<String>("0").unwrap().as_deref(), Some("标题"));
    assert_eq!(rows[0].value::<String>("1").unwrap().as_deref(), Some("订单"));
    assert_eq!(rows[0].value::<String>("2").unwrap().as_deref(), Some("说明"));
    assert_eq!(rows[1].value::<String>("0").unwrap().as_deref(), Some("名称"));
    assert_eq!(rows[2].value::<String>("0").unwrap().as_deref(), Some("苹果"));
    assert_eq!(rows[2].value::<i64>("1").unwrap(), Some(2));
    assert_eq!(rows[2].value::<String>("2").unwrap().as_deref(), Some("line"));
    assert_eq!(rows[3].value::<String>("0").unwrap().as_deref(), Some("香蕉"));
    assert_eq!(rows[4].value::<String>("0").unwrap().as_deref(), Some("橙子"));
    assert_eq!(rows[4].value::<i64>("1").unwrap(), Some(7));
    assert_eq!(rows[5].value::<String>("0").unwrap().as_deref(), Some("合计"));
    assert_eq!(rows[5].value::<String>("1").unwrap().as_deref(), Some("100"));
    assert_eq!(rows[5].value::<String>("2").unwrap().as_deref(), Some("footer"));
}

#[tokio::test]
async fn template_variable_typed_and_mixed_text() {
    let template = temp_file("vars_tpl", "xlsx");
    let output = temp_file("vars_out", "xlsx");
    // Inline strings (streaming template) exercise the inlineStr parsing path.
    write_template(
        &template,
        &[&["{num}", "共 {count} 件", "{flag}"]],
        true,
    )
    .await;

    let mut vars = ExcelRowMap::new();
    vars.insert("num", 42i64);
    vars.insert("count", 3i64);
    vars.insert("flag", true);
    let mut writer = EasyExcel::write_with_path(&output)
        .await
        .unwrap()
        .with_template(&template)
        .build()
        .unwrap();
    writer.fill_variables(&vars).unwrap();
    writer.finish().unwrap();

    let sheet = read_zip_entry(&output, "xl/worksheets/sheet1.xml");
    assert!(sheet.contains("<v>42</v>"), "single numeric variable should stay numeric: {sheet}");
    assert!(sheet.contains("共 3 件"), "mixed text variable: {sheet}");
    assert!(sheet.contains("t=\"b\""), "boolean variable should be boolean: {sheet}");

    let rows = read_all(&output);
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].value::<i64>("0").unwrap(), Some(42));
    assert_eq!(rows[0].value::<String>("1").unwrap().as_deref(), Some("共 3 件"));
    assert_eq!(rows[0].value::<bool>("2").unwrap(), Some(true));
}

#[tokio::test]
async fn template_horizontal_list_fill() {
    let template = temp_file("horiz_tpl", "xlsx");
    let output = temp_file("horiz_out", "xlsx");
    write_template(
        &template,
        &[&["row", "{.value}", "x", "y"], &["second", "{list.value}"]],
        false,
    )
    .await;

    let config = FillConfig::default().direction(FillDirection::Horizontal);
    let mut writer = EasyExcel::write_with_path(&output)
        .await
        .unwrap()
        .with_template(&template)
        .build()
        .unwrap();

    let mut one = ExcelRowMap::new();
    one.insert("value", "v1");
    writer.fill_list(&[one], config).unwrap();

    let mut items = Vec::new();
    for name in ["一", "二", "三"] {
        let mut map = ExcelRowMap::new();
        map.insert("value", name);
        items.push(map);
    }
    writer
        .fill_list_prefixed("list", &items, config)
        .unwrap();
    writer.finish().unwrap();

    let sheet = read_zip_entry(&output, "xl/worksheets/sheet1.xml");
    assert!(sheet.contains(">v1<"), "horizontal item missing: {sheet}");
    assert!(
        sheet.contains(">一<") && sheet.contains(">二<") && sheet.contains(">三<"),
        "prefixed horizontal items: {sheet}"
    );

    let rows = read_all(&output);
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0].value::<String>("0").unwrap().as_deref(), Some("row"));
    assert_eq!(rows[0].value::<String>("1").unwrap().as_deref(), Some("v1"));
    assert_eq!(rows[0].value::<String>("2").unwrap().as_deref(), Some("x"));
    assert_eq!(rows[0].value::<String>("3").unwrap().as_deref(), Some("y"));
    assert_eq!(rows[1].value::<String>("0").unwrap().as_deref(), Some("second"));
    assert_eq!(rows[1].value::<String>("1").unwrap().as_deref(), Some("一"));
    assert_eq!(rows[1].value::<String>("2").unwrap().as_deref(), Some("二"));
    assert_eq!(rows[1].value::<String>("3").unwrap().as_deref(), Some("三"));
}

#[derive(Debug, Clone, ExcelRow)]
struct Line {
    #[excel_property("name")]
    name: String,
    #[excel_property("qty")]
    qty: i64,
}

#[tokio::test]
async fn template_struct_list_and_buffer() {
    let template = temp_file("struct_tpl", "xlsx");
    write_template(
        &template,
        &[&["{.name}", "{.qty}"], &["end", ""]],
        false,
    )
    .await;

    let data = vec![
        Line {
            name: "甲".to_owned(),
            qty: 10,
        },
        Line {
            name: "乙".to_owned(),
            qty: 20,
        },
    ];

    // Build the template output into memory with `with_template_bytes` and `finish_to_bytes`.
    let template_bytes = std::fs::read(&template).unwrap();
    let mut writer = EasyExcel::write()
        .with_template_bytes(template_bytes)
        .build()
        .unwrap();
    writer.fill_list(&data, FillConfig::default()).unwrap();
    let bytes = writer.finish_to_bytes().unwrap();
    assert!(bytes.len() > 100);

    let out_path = temp_file("struct_out", "xlsx");
    std::fs::write(&out_path, &bytes).unwrap();
    let sheet = read_zip_entry(&out_path, "xl/worksheets/sheet1.xml");
    assert!(sheet.contains("甲") && sheet.contains("乙"));
    assert!(sheet.contains("<row r=\"3\""), "end row should shift to row 3: {sheet}");

    // The struct field names match the leaf headers ("name" / "qty").
    let rows = read_all(&out_path);
    assert_eq!(rows.len(), 3);
    assert_eq!(rows[0].value::<String>("0").unwrap().as_deref(), Some("甲"));
    assert_eq!(rows[0].value::<i64>("1").unwrap(), Some(10));
    assert_eq!(rows[1].value::<String>("0").unwrap().as_deref(), Some("乙"));
    assert_eq!(rows[1].value::<i64>("1").unwrap(), Some(20));
    assert_eq!(rows[2].value::<String>("0").unwrap().as_deref(), Some("end"));
}

#[tokio::test]
async fn template_empty_list_is_noop_and_missing_variable_blanks() {
    let template = temp_file("empty_tpl", "xlsx");
    let output = temp_file("empty_out", "xlsx");
    write_template(
        &template,
        &[&["{known}", "固定"], &["{.name}", "tail"]],
        false,
    )
    .await;

    let mut vars = ExcelRowMap::new();
    vars.insert("known", "值");
    let mut writer = EasyExcel::write_with_path(&output)
        .await
        .unwrap()
        .with_template(&template)
        .build()
        .unwrap();
    writer.fill_variables(&vars).unwrap();
    writer.fill_list::<ExcelRowMap>(&[], FillConfig::default()).unwrap();
    writer.finish().unwrap();

    let rows = read_all(&output);
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0].value::<String>("0").unwrap().as_deref(), Some("值"));
    assert_eq!(rows[0].value::<String>("1").unwrap().as_deref(), Some("固定"));
    // Empty list leaves the template list row untouched (Fesod behaviour).
    assert_eq!(rows[1].value::<String>("0").unwrap().as_deref(), Some("{.name}"));
    assert_eq!(rows[1].value::<String>("1").unwrap().as_deref(), Some("tail"));
}

#[derive(Debug, Clone, ExcelRow)]
#[content_style(bold)]
struct StyledTemplateRow {
    #[excel_property("A")]
    a: String,
    #[excel_property("B")]
    b: String,
}

#[tokio::test]
async fn template_fill_keeps_and_drops_style_with_auto_style() {
    let template = temp_file("style_tpl", "xlsx");
    let rows = vec![
        StyledTemplateRow {
            a: "{.name}".to_owned(),
            b: "{.qty}".to_owned(),
        },
        StyledTemplateRow {
            a: "end".to_owned(),
            b: String::new(),
        },
    ];
    let mut writer = EasyExcel::write_with_path(&template)
        .await
        .unwrap()
        .build()
        .unwrap();
    writer.write_data(&rows, WriteSheet::default()).unwrap();
    writer.finish().unwrap();

    // Struct writer above wrote a header row first; placeholders are on row 2 (1-based A2/B2).
    let tpl_sheet = read_zip_entry(&template, "xl/worksheets/sheet1.xml");
    assert!(tpl_sheet.contains("<c r=\"A2\" s=\""), "template style missing: {tpl_sheet}");

    let data = vec![
        Line {
            name: "甲".to_owned(),
            qty: 1,
        },
        Line {
            name: "乙".to_owned(),
            qty: 2,
        },
    ];

    // auto_style = true (default): generated rows inherit the template cell style.
    let output = temp_file("style_keep", "xlsx");
    let mut writer = EasyExcel::write_with_path(&output)
        .await
        .unwrap()
        .with_template(&template)
        .build()
        .unwrap();
    writer.fill_list(&data, FillConfig::default()).unwrap();
    writer.finish().unwrap();
    let sheet = read_zip_entry(&output, "xl/worksheets/sheet1.xml");
    assert!(sheet.contains("<c r=\"A2\" s=\""), "style not inherited: {sheet}");
    assert!(sheet.contains("<c r=\"A3\" s=\""), "second row style not inherited: {sheet}");

    // auto_style = false: generated data cells drop the template style.
    let output2 = temp_file("style_drop", "xlsx");
    let mut writer = EasyExcel::write_with_path(&output2)
        .await
        .unwrap()
        .with_template(&template)
        .build()
        .unwrap();
    writer
        .fill_list(&data, FillConfig::default().auto_style(false))
        .unwrap();
    writer.finish().unwrap();
    let sheet2 = read_zip_entry(&output2, "xl/worksheets/sheet1.xml");
    assert!(!sheet2.contains("<c r=\"A2\" s=\""), "style should be dropped: {sheet2}");
}
