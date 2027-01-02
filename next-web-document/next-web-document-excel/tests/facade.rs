use excel_document::{ExcelRow, IntoCellValue};

#[derive(Debug, PartialEq, ExcelRow)]
struct FacadeRow {
    #[excel_property("Name")]
    name: String,
    #[excel_property("Age")]
    age: i64,
}

#[test]
fn facade_reexports_api_and_derive_macro() {
    let row = FacadeRow {
        name: "Alice".to_owned(),
        age: 30,
    };
    let data = row.to_excel_row().unwrap();
    assert_eq!(data.cells.len(), 2);
    assert_eq!(IntoCellValue::into_cell_value(&"x").unwrap().to_string(), "x");
}
