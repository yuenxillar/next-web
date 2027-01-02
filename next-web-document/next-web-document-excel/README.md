# next-web-document-excel

English | [简体中文](README.zh-CN.md)

Excel reader/writer for the Next Web workspace. This is a thin facade over
[`next-web-excel-document`](https://crates.io/crates/next-web-excel-document) and re-exports its full API.

The library target is named `excel_document`, so source code is identical whichever package you pick:

```toml
[dependencies]
next-web-document-excel = "0.1.0"
# equivalent alternative:
# next-web-excel-document = "0.1.0"
```

```rust
use excel_document::{ExcelDocument, ExcelDocumentFactory, ExcelRow};

#[derive(ExcelRow)]
struct User {
    #[excel_property("Name")]
    name: String,
    #[excel_property("Age")]
    age: i64,
}

ExcelDocument::write_with_path("users.xlsx")?
    .sheet_with_name("Users")?
    .do_write(&users)?;
```

Features (full documentation lives in the
[`next-web-excel-document` README](https://crates.io/crates/next-web-excel-document)):

- Streaming `.xlsx` read (`zip` + `quick-xml`, constant memory per row) and streaming write
  (`rust_xlsxwriter`, directly to any `Write + Send` target / HTTP response)
- Range reads (`start_row` / `num_rows`), `.xls` read via `calamine` and written as BIFF8, `.csv`
  read/write with `charset` and `CsvFormat` (delimiter / quote / escape / record separator / BOM)
- `#[derive(ExcelRow)]` with Fesod-style annotations (no `serde`), dynamic `ExcelRowMap`
- Styles (struct and field level), freeze panes, merged cells, rich cells (`WriteCellData`: formula /
  hyperlink / note / image), custom converters, `chrono` date/time types, `rust_decimal::Decimal`
- Formula text read back (`CellValue::Formula`, `ExcelRowMap::formula`, `WriteCellData.formula`)
- Sheet options on `WriteSheet`: `autofilter`, `conditional_format`, `data_validation`
- Template filling (`with_template` + `fill_variables` / `fill_list`); moved rows shift merged
  ranges and formula references

## License

MIT OR Apache-2.0
