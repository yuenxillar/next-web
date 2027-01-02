# excel-document

English | [简体中文](README.zh-CN.md)

A Rust Excel toolkit with fluent builders and annotation-style row mapping:

- **Write**: `.xlsx` via [`rust_xlsxwriter`](https://crates.io/crates/rust_xlsxwriter), with streaming row-by-row output to any `Write + Send` target (can feed an HTTP response directly); `.xls` (BIFF8) via `easyexcel-xls` behind the optional `xls` feature; `.csv` with configurable charset and dialect
- **Read**: `.xlsx` is streamed row by row with a built-in parser (`zip` + `quick-xml`) instead of loading the whole sheet into memory; `.xls` is read via [`calamine`](https://crates.io/crates/calamine); `.csv` is streamed record by record
- **Range reads**: `start_row` / `num_rows` / `head_row_number` control headers and the row range; skipped rows allocate no mapped data
- **Row mapping**: `#[derive(ExcelRow)]` + Fesod-style attributes (`#[excel_property]`, `#[excel_ignore]`, `#[column_width]`, ...), no `serde` dependency
- **Dynamic rows**: use `ExcelRowMap` to read/write header-keyed rows without defining a struct
- **Styles & layout**: struct and field level `#[head_style]` / `#[content_style]` (font, color, fill, borders, alignment, wrap), `#[freeze_pane]`, `#[once_absolute_merge]`, `#[content_loop_merge]`
- **Sheet options**: `WriteSheet::autofilter`, `conditional_format` and `data_validation` (applied before data rows, also in streaming mode)
- **Rich cells & formulas**: `WriteCellData<T>` for formulas, hyperlinks, notes and images; formula text is read back into `CellValue::Formula` / `ExcelRowMap::formula` / `WriteCellData.formula`
- **Date & time**: `chrono` `NaiveDate` / `NaiveTime` / `NaiveDateTime` / `DateTime<Utc>` <-> Excel date serials (dates are detected on read by parsing `styles.xml`)
- **Converters**: `#[excel_property(converter = ...)]` with a custom `ExcelConverter<T>`; `rust_decimal::Decimal` is built in (aligned with `rust_xlsxwriter`'s own `rust_decimal` support)
- **CSV**: read/write `.csv` with `charset(...)` (GBK, gb18030, UTF-16 read, ...), BOM and `CsvFormat` (delimiter, quote, escape, record separator, quote style)
- **Template filling (`fill`)**: open an existing `.xlsx` template, replace `{variable}` placeholders and expand `{.field}` / `{prefix.field}` list placeholders while preserving template styles and all other parts; rows moved down by a list update merged ranges and formula references

> Current version: `0.1.0` (under development, API may still change)

## Directory structure

```
excel-document/
├── Cargo.toml
├── README.md          # English (this file)
├── README.zh-CN.md    # 简体中文
├── src/
│   ├── lib.rs        # ExcelDocument / ExcelDocumentFactory entry points and re-exports
│   ├── enums.rs      # ExcelType (Xls / Xlsx / Csv)
│   ├── error.rs      # ExcelError
│   ├── row.rs        # ExcelRow trait, annotation metadata, CellValue, conversions, ExcelRowMap
│   ├── date.rs       # chrono types <-> Excel date serials, date format detection
│   ├── style.rs      # ExcelStyle / MergeRegion / BorderStyle / alignment enums
│   ├── cell_data.rs  # WriteCellData / HyperlinkData / ImageData (formula / link / note / image)
│   ├── csv_format.rs # CSV charset transcoding + CsvFormat / CsvQuoteStyle
│   ├── sheet_options.rs # Auto filter / conditional formats / data validations specs
│   ├── template.rs   # Template filling: parse template, fill variables/lists, write xlsx back
│   ├── write/        # Write path: builder / writer (xlsx, xls, csv) / sheet options
│   └── read/         # Read path: builder / streaming xlsx parser / reader
└── tests/
    ├── roundtrip.rs     # Integration tests (core features)
    ├── features.rs      # Dates, styles, merges, freeze, rich cells, converters, CSV writing
    ├── template.rs      # Template fill tests (variables, lists, direction, styles, repeated fills)
    ├── requirements.rs  # Feature parity tests: Decimal, CSV charset/format, field styles, formulas, sheet options, template shifts, xls write
    ├── xls_large.rs     # 50,000-row .xls write + read-back regression (SST CONTINUE splitting; `xls` feature only)
    ├── large_file.rs    # 1M-row performance / memory benchmark (#[ignore])
    └── benchmark_20col.rs # 20 columns x 10K/100K rows, aligned with the Fesod JMH benchmark (#[ignore])
```

The derive macro lives in the sibling crate `excel-document-macro`.

## Quick start

Add it to `Cargo.toml`:

```toml
[dependencies]
next-web-excel-document = "0.1.0"
# or the Next Web facade (same API, library name is still `excel_document`):
# next-web-document-excel = "0.1.0"
```

The Cargo package is `next-web-excel-document`; its library target is named `excel_document`, so imports
are still `use excel_document::...`. The `next-web-document-excel` package is a thin facade that
re-exports the same API under the same library name.

### Features

The default build has no optional dependencies. One optional feature is available:

| Feature | Default | Adds |
|---|---|---|
| `xls` | off | `.xls` (BIFF8) **output** via `easyexcel-xls` / `easyexcel-model` (pulls in that crate tree) |

```toml
next-web-excel-document = { version = "0.1.0", features = ["xls"] }
```

Reading `.xls` (through `calamine`) is always available and does not need the feature. Without
`xls`, writing to `.xls` (by `.xls` path or `ExcelType::Xls`) fails with
`ExcelError::Unsupported` explaining which feature to enable.

All APIs are synchronous and blocking. In an async runtime (tokio, async-std, ...) wrap reads and writes in `tokio::task::spawn_blocking` (or your runtime's blocking pool) — see [Web server integration](#web-server-integration).

## Writing

### 1. Struct + annotations

```rust
use excel_document::{ExcelDocument, ExcelDocumentFactory, ExcelRow};

#[derive(Debug, Clone, ExcelRow)]
struct User {
    #[excel_property("ID")]
    id: i64,
    #[excel_property("Name")]
    name: String,
    #[excel_property("Score")]
    score: f64,
    #[excel_property("Active")]
    active: bool,
    #[excel_property("Note")]
    note: Option<String>,
    #[excel_ignore]
    internal: String,
}

let users = vec![
    User {
        id: 1,
        name: "Alice".to_owned(),
        score: 88.5,
        active: true,
        note: Some("team lead".to_owned()),
        internal: "x".to_owned(),
    },
];

ExcelDocument::write_with_path("users.xlsx")?
    .sheet_with_name("Users")?
    .do_write(&users)?;
```

`do_write` writes the data and finishes (saves) the workbook. `Option::None` is written as an empty cell; `#[excel_ignore]` fields are not exported.

### 2. Multiple sheets / appending

```rust
let mut writer = ExcelDocument::write_with_path("multi.xlsx")?.build()?;

let mut sheet_a = WriteSheet::default();
sheet_a.set_sheet_name("A");
writer.write_data(&users_a, sheet_a)?;

let mut sheet_b = WriteSheet::default();
sheet_b.set_sheet_name("B");
writer.write_data(&users_b, sheet_b)?;

writer.finish()?;
```

`WriteSheet` can also select a 0-based sheet index with `sheet_no`. Repeated `write_data` calls on the same sheet name align columns by header and append rows (`WriteSheet::default()` targets the first sheet, so repeated calls append to the same `Sheet1`).

### 3. In-memory buffer / arbitrary output target

```rust
let mut writer = ExcelDocument::write().build()?; // defaults to an in-memory buffer
writer.write_data(&users, WriteSheet::default())?;
let bytes: Vec<u8> = writer.finish_to_bytes()?;
```

```rust
use std::io::Cursor;

// any Write + Send target (Cursor, file, channel, ...)
let cursor = Cursor::new(Vec::new());
let mut writer = ExcelDocument::write_with_w(cursor).build()?;
writer.write_data(&users, WriteSheet::default())?;
writer.finish()?;
```

### 4. Streaming writes (large files / HTTP responses)

With `.streaming(true)` the writer uses `rust_xlsxwriter` streaming mode: every row is written to the target immediately, without buffering the workbook or creating temporary files:

```rust
let mut writer = ExcelDocument::write_with_path("big.xlsx")?
    .streaming(true)
    .build()?;

// query in batches, write in batches: memory only holds the current batch
for batch in batches {
    writer.write_data(&batch, WriteSheet::default())?;
}

writer.finish()?; // writes the central directory and flushes
```

`writer.write_data_owned(rows, WriteSheet::default())?` accepts any `IntoIterator<Item = T>`, consumes each row and moves `String` fields straight into cells (no cloning). It suits query-and-stream exports; `#[excel_ignore]` fields are dropped.

`.compression_level(1..=9)` sets the zip compression level for the xlsx container (default 6): lower is faster and larger — for 10K rows x 20 columns, level 1 writes ~40% faster than the default with a ~45% larger file. Invalid values fail at `build()` with `ExcelError::GenerateError`.

Streaming-mode restrictions (violations return `ExcelError::GenerateError`):

- **Sheets must be written sequentially**: finish the current sheet before starting the next one; writing back to an earlier sheet is rejected (covered by the `streaming_write_sheets_are_sequential` test)
- Rows must be written in increasing row order; worksheet layout (headers, column widths, row heights) must be configured before cell data (the library already does this)
- The target only needs `Write + Send + 'static` — no `Seek` — so it can be wired directly to an HTTP response channel (see the web example below)
- Streaming mode uses inline strings (no shared string table), so memory stays roughly constant per row; the trade-off is that files with many repeated strings are slightly larger than shared-string workbooks

`writer.is_streaming()` reports whether the writer is in streaming mode.

### 5. Dynamic rows (no struct)

```rust
use excel_document::ExcelRowMap;

let mut rows: Vec<ExcelRowMap> = Vec::new();
for i in 0..3 {
    let mut row = ExcelRowMap::new();
    row.insert("ID", i);
    row.insert("Name", format!("user{i}"));
    rows.push(row);
}

ExcelDocument::write_with_path("dynamic.xlsx")?
    .sheet()?
    .do_write(&rows)?;
```

The first `ExcelRowMap`'s `headers` become the header row. You can also write `Vec<CellValue>` directly by column position (no header row).

### 6. Template filling (`fill`)

This mirrors Fesod `withTemplate` + `fill`: prepare a normal `.xlsx` template whose placeholders are plain text, then write the result through the template. Styles, column widths, merged cells, images, notes, data validation and other template parts are preserved; only the rows that are filled in the target sheet are rewritten.

Placeholder syntax (written as cell text):

| Syntax | Meaning |
|---|---|
| `{name}` | Variable placeholder replaced by `fill_variables` from an `ExcelRowMap` key `name`. If the cell contains only this placeholder, the value keeps its original type (number / bool / date); mixed with literal text or multiple placeholders in one cell, values are concatenated as text |
| `{.name}` | List placeholder (no prefix), expanded by `fill_list` into rows (default) or columns (horizontal direction) |
| `{list.name}` | Prefixed list placeholder filled by `fill_list_prefixed("list", ...)`; can coexist with `{.name}` in the same template |
| `\{` / `\}` | Escaped literal braces |

```rust
// Template content (ordinary cell text):
//   A1: {title}            order title
//   A2: Name   B2: Qty
//   A3: {.name}  B3: {.qty}
//   A4: Total  B4: 100

let mut writer = ExcelDocument::write_with_path("orders.xlsx")?
    .with_template("order_template.xlsx")   // or .with_template_bytes(bytes)
    .build()?;

// 1) variable fill
let mut vars = ExcelRowMap::new();
vars.insert("title", "September orders");
writer.fill_variables(&vars)?;

// 2) list fill:
//    - Vertical (default): one row per element; the template row is replaced by N rows and
//      all following template rows shift down
//    - repeated calls append rows (they do not overwrite)
//    - for structs, field names match the leaf #[excel_property("...")] header; ExcelRowMap works too
writer.fill_list(&lines, FillConfig::default())?;           // lines: Vec<Line>
writer.fill_list(&more_lines, FillConfig::default())?;      // append more rows

// 3) prefixed lists and horizontal direction
writer.fill_list_prefixed("list", &items, FillConfig::default())?;
writer.fill_list_prefixed(
    "cols",
    &items,
    FillConfig::default().direction(FillDirection::Horizontal),
)?;

writer.finish()?; // write the modified template out as xlsx
```

`FillConfig` (mirrors Fesod `FillConfig`):

| Field | Default | Description |
|---|---|---|
| `direction` | `FillDirection::Vertical` | `Vertical` expands downward into rows (standard list layout); `Horizontal` expands rightward into columns (cells generated to the right of the same placeholder cell) |
| `auto_style` | `true` | Generated data cells inherit the style (`s` attribute) of the template placeholder cell; when `false` that cell's style is dropped |
| `force_new_row` | `false` | Kept for Fesod compatibility; this library always inserts/shifts rows correctly, so the flag does not change the output |

Behaviour and limitations:

- **Multi-row template blocks**: if several consecutive rows all contain placeholders for the same list, the whole block is repeated once per element (a block of height H filled with N elements occupies N x H rows and following rows shift down by `(N-1) x H`).
- **Empty list**: a no-op like Fesod (placeholders are left as-is).
- **Missing variable**: a variable absent from the `ExcelRowMap` produces an empty cell (a single-placeholder cell is cleared).
- **Types**: numbers, booleans and dates are written with their original type; strings are written as inline strings (no new `sharedStrings` entries, the template's existing `sharedStrings` is untouched). Formula / note attachments on the placeholder cell are overwritten by the value.
- **Output**: always xlsx (the template must be xlsx; using `fill` with `.csv` / `.xls` returns an error). Supports file paths, `Write + Send` targets and the in-memory buffer (`finish_to_bytes`).
- **References**: when rows move down, `<mergeCell>` ranges, `conditionalFormatting` / `dataValidation` `sqref`, `hyperlink` / `autoFilter` `ref` and A1 references in `<f>` formulas that point at moved rows are shifted by the same offset (absolute `$` markers preserved; string literals, quoted sheet names and function names are skipped). Formulas inside generated rows are copied verbatim, so relative references that should be per-row need a template formula that behaves accordingly or filling them as values.
- **Target sheet only**: selected through `WriteSheet` (first sheet by default; use `sheet_no` / `sheet_name`). All other zip parts are copied byte for byte.
- The template must use the standard default namespace (`<worksheet xmlns="...spreadsheetml...">`, `<sheetData>`), i.e. a regular xlsx produced by Excel / WPS / this library / POI.

### 7. Sheet options (auto filter, conditional formats, data validations)

`WriteSheet` carries declarative options that map to Fesod's `WriteHandler` use cases. They are applied when the sheet starts (before header/data cells), so they work in streaming mode too:

```rust
use excel_document::{
    ComparisonOperator, ConditionalFormatRule, ConditionalFormatSpec, DataValidationRuleSpec,
    DataValidationSpec, ExcelStyle,
};

let highlight = ExcelStyle {
    bold: Some(true),
    background_color: Some(0xFFC7CE),
    ..Default::default()
};

let sheet = WriteSheet::default()
    .autofilter("A1:D100")
    .conditional_format(ConditionalFormatSpec::new(
        "B2:B100",
        ConditionalFormatRule::CellValue {
            operator: ComparisonOperator::GreaterThan,
            value: 80.0,
            second: None,
        },
        highlight.clone(),
    ))
    .conditional_format(ConditionalFormatSpec::new(
        "C2:C100",
        ConditionalFormatRule::Text {
            operator: TextOperator::Contains,
            text: "urgent".to_owned(),
        },
        highlight,
    ))
    .data_validation(
        DataValidationSpec::new("D2:D100", DataValidationRuleSpec::list(["Enabled", "Disabled"]))
            .input_title("Status")
            .input_message("Pick Enabled or Disabled")
            .error_title("Invalid status")
            .error_message("Choose Enabled or Disabled"),
    );

writer.write_data(&rows, sheet)?;
```

- **Conditional format rules**: `CellValue` (`ComparisonOperator`, plus `second` for `Between` / `NotBetween`), `Formula("=LEN(C2)>3")`, `Text` (`Contains` / `NotContains` / `BeginsWith` / `EndsWith`), `Duplicate { unique }`; optional `.stop_if_true(true)`.
- **Data validation rules**: `list([...])`, `ListFormula("=$A$1:$A$5")`, `Whole` / `Decimal` / `TextLength` with a comparison operator, `Custom("=...")`, `Any`. Chain `.error_style(DataValidationErrorStyle::Warning)`, `.error_title`, `.error_message`, `.input_title`, `.input_message`, `.ignore_blank`, `.show_dropdown`, `.show_error_message`.
- Ranges are explicit A1 ranges (`"A1"` or `"A1:D100"`; `$` are accepted). Invalid ranges or missing bounds fail with `ExcelError::GenerateError`.
- `.xls` and `.csv` output reject sheet options with `ExcelError::Unsupported`.

### 8. CSV encoding and dialect

`charset(...)` and `csv_format(CsvFormat)` work on both `ExcelReaderBuilder` and `ExcelWriterBuilder`:

```rust
let format = CsvFormat::default()
    .delimiter(b';')
    .quote(b'"')
    .quote_style(CsvQuoteStyle::All)
    .record_separator("\r\n")
    .with_bom(true);

// write GBK-encoded CSV with BOM and ';' delimiter
let mut writer = ExcelDocument::write_with_path("out.csv")?
    .charset("GBK")
    .csv_format(format.clone())
    .build()?;
writer.write_data(&rows, WriteSheet::default())?;
writer.finish()?;

// read it back
let rows: Vec<Row> = ExcelReaderBuilder::<Row>::new()
    .path("out.csv")
    .charset("GBK")
    .csv_format(format)
    .sheet()?
    .do_read()?;
```

- Charsets are `encoding_rs` labels (`gbk`, `gb18030`, `big5`, `shift_jis`, `euc-kr`, `windows-1252`, `utf-8`, ...). Reading also supports `utf-16le` / `utf-16be`; writing rejects encodings without an encoder (UTF-16) with `ExcelError::GenerateError`.
- UTF-8 output is the default (no transcoding); `with_bom` writes the UTF-8 BOM and the reader strips a leading UTF-8 BOM.
- `CsvFormat` fields: `delimiter`, `quote`, `escape` (with `double_quote` disabled), `record_separator` (`"\n"` default for writing, `"\r\n"` / `"\r"` also valid), `quote_style` (`CsvQuoteStyle::Necessary` / `All` / `NonNumeric` / `None`), `with_bom`.
- Reading auto-detects LF / CRLF / CR line endings unless `record_separator("\r")` is set explicitly; invalid format settings fail with `ExcelError::GenerateError`.

### 9. `.xls` output (BIFF8)

`.xls` is selected by the `.xls` extension or `.excel_type(ExcelType::Xls)`:

```rust
ExcelDocument::write_with_path("out.xls")?
    .sheet_with_name("Data")?
    .do_write(&rows)?;

let mut writer = ExcelDocument::write()
    .excel_type(ExcelType::Xls)
    .build()?;
writer.write_data(&rows, WriteSheet::default())?;
let bytes = writer.finish_to_bytes()?; // standard BIFF8/OLE2 bytes
```

Supported in `.xls`: all cell values (strings, numbers, booleans, dates, formulas with cached values), multi-sheet, struct and dynamic rows, fonts, fills, borders, alignment, wrap, number formats, column widths, row heights, frozen panes, absolute and loop merges. It uses `easyexcel-model` + `easyexcel-xls` (BIFF8) and keeps the whole model in memory until `finish`.

Writing `.xls` requires the optional `xls` feature (`features = ["xls"]`); without it `.xls` output returns `ExcelError::Unsupported`. Reading `.xls` needs no feature.

Limits: no streaming mode (`streaming(true)` is rejected), no template fill, unit notes/images/hyperlinks return `ExcelError::Unsupported`, sheet options (auto filter / conditional formats / data validations) are xlsx-only, and style features BIFF8 lacks (rotation, shrink-to-fit) are ignored.

## Reading

### 1. Streaming listener

```rust
use excel_document::{
    AnalysisContext, ExcelDocument, ExcelDocumentFactory, ExcelError, ReadListener,
};

#[derive(Default)]
struct UserListener {
    rows: Vec<User>,
}

impl ReadListener<User> for UserListener {
    fn invoke(&mut self, data: &User, context: &mut AnalysisContext) -> Result<(), ExcelError> {
        println!(
            "sheet={} index={} row={} data={data:?}",
            context.sheet_name(),
            context.sheet_index(),
            context.row_index()
        );
        self.rows.push(data.clone());
        Ok(())
    }

    fn do_after_all_analysed(&mut self, _context: &mut AnalysisContext) {
        println!("done, {} rows", self.rows.len());
    }
}

ExcelDocument::read_with_path_head_and_listener::<User, _, _>("users.xlsx", UserListener::default())?
    .sheet_by_name("Users")?
    .do_read_with_listener()?;
```

- `invoke`: called once per row; returning `Err` aborts the read
- `do_after_all_analysed`: called once after all sheets have been read
- `on_error`: called on read failure and returns the original error by default; returning `Ok(())` marks it handled
- `AnalysisContext` exposes the current `sheet_index()`, `sheet_name()` and `row_index()` (0-based absolute row number)

### 2. Collect into `Vec<T>`

```rust
use excel_document::ExcelReaderBuilder;

let users: Vec<User> = ExcelReaderBuilder::<User>::new()
    .path("users.xlsx")
    .sheet()
    .unwrap()
    .do_read()
    .unwrap();
```

Without a row type, rows are returned as dynamic `ExcelRowMap`s:

```rust
let rows: Vec<ExcelRowMap> = ExcelDocument::read_with_path("users.xlsx")?
    .sheet()?
    .do_read()?;
```

### 3. Read options

```rust
let rows: Vec<User> = ExcelReaderBuilder::<User>::new()
    .path("users.xlsx")
    .head_row_number(2)      // number of header rows (default: annotation depth, or 1; 0 = no header)
    .start_row(100)          // skip the first 100 data rows (0-based offset)
    .num_rows(100)           // read at most 100 data rows starting at start_row
    .ignore_empty_row(true)  // skip fully empty rows (default true)
    .sheet_by_number(0)      // select a sheet by index
    .do_read()?;
```

More builder options:

- `.sheet()`: first sheet
- `.sheet_by_name("name")` / `.sheet_by_number(0)` / `.sheet_with_details(Some(no), Some(name))`
- `.start_row(n)` / `.num_rows(m)`: row range reads (data-row offset + count; also available on the sheet builder)
- `.excel_type(ExcelType::Xlsx)`: force the format (default is auto-detected from magic bytes)
- `.path(P)` / `.file(File)` / `.seekable(R: Read + Seek)`: seekable streaming reads that **do not load the entire file into memory**
- `.bytes(Vec<u8>)` / `.reader(R: Read)`: read from memory or a plain stream (non-seekable streams are buffered into memory first)
- `.register_read_listener(listener)`: register a listener (consumed by `do_read_with_listener`)
- `.do_read_all()`: read all sheets and collect into `Vec<T>`; `.do_read_all_with_listener()`: invoke registered listeners for all sheets
- `ExcelReader::read(&mut self, Vec<ReadSheet<T>>)` / `read_all()`: lower-level multi-sheet reads

> For large files (especially web uploads) always prefer `.path(...)`, `.file(...)` or `.seekable(...)`. A non-seekable `.reader(...)` first reads the whole stream into `Vec<u8>` and can OOM on large inputs.

```rust
use excel_document::{ExcelReaderBuilder, ReadSheet};

// read several sheets at once
let sheets = vec![
    ReadSheet::with_sheet_no_and_sheet_name(0, "A"),
    ReadSheet::with_sheet_no_and_sheet_name(1, "B"),
];
let mut reader = ExcelReaderBuilder::<User>::new().path("multi.xlsx").build()?;
reader.collect_results(true);
reader.read(sheets)?;
let all = reader.take_results();
```

## Annotations

The attributes follow the Fesod annotation style instead of using `serde`:

| Java Fesod annotation | excel-document attribute |
|---|---|
| `@ExcelProperty("Name")` | `#[excel_property("Name")]` |
| `@ExcelProperty(value = {"Basic Info", "Name"}, index = 0, order = 1, format = "0.00")` | `#[excel_property(value = ["Basic Info", "Name"], index = 0, order = 1, format = "0.00")]` |
| `@ExcelProperty(index = 0)` | `#[excel_property(index = 0)]` (header defaults to the field name) |
| `@ExcelIgnore` | `#[excel_ignore]` |
| `@ColumnWidth(20)` | `#[column_width(20)]` (struct default / per-field override) |
| `@HeadRowHeight(22)` | `#[head_row_height(22)]` (struct) |
| `@ContentRowHeight(18)` | `#[content_row_height(18)]` (struct) |
| `@DateTimeFormat("yyyy-MM-dd")` | `#[date_time_format("yyyy-MM-dd")]` (field) |
| `@NumberFormat("0.00")` | `#[number_format("0.00")]` (field) |
| `@ExcelProperty(converter = MyConverter)` | `#[excel_property("Amount", converter = MoneyConverter)]` |
| `@HeadStyle` / `@HeadFontStyle` | `#[head_style(font = "Arial", font_size = 12, bold, font_color = "#FFFFFF", background = "#4472C4", border = "thin", border_color = "#000000", align = "center", vertical = "center", wrap)]` (struct or field); `#[head_font_style(...)]` / `#[content_font_style(...)]` are font-only aliases merged into the same style |
| `@ContentStyle` / `@ContentFontStyle` | `#[content_style(font = "Calibri", italic, border_left = "thin", ...)]` (struct or field) |
| `@FreezePane(rowSplit = 1, colSplit = 0)` | `#[freeze_pane(row = 1, col = 0)]` |
| `@OnceAbsoluteMerge(firstRowIndex = 0, lastRowIndex = 0, firstColumnIndex = 0, lastColumnIndex = 1)` | `#[once_absolute_merge(first_row = 0, last_row = 0, first_col = 0, last_col = 1)]` |
| `@ContentLoopMerge(eachRow = 2, columnExtend = 0)` | `#[content_loop_merge(each_row = 2, column_extend = 0)]` (on a field) |

### `#[excel_property]`

```rust
#[derive(ExcelRow)]
struct Row {
    // positional form: a single header name
    #[excel_property("Name")]
    name: String,

    // multi-level header: writes two header rows ("Basic Info" / "Age"); reads use depth 2
    #[excel_property(value = ["Basic Info", "Age"])]
    age: i64,

    // named arguments
    #[excel_property(value = "Fixed column 0", index = 0)]
    fixed: String,

    // smaller order comes first; columns without index fill remaining slots by (order, declaration order)
    #[excel_property("First", order = 0)]
    first: String,
}
```

- **All fields are exported by default**: fields without `#[excel_property]` are exported with the Rust field name as header (e.g. `remark`).
- **`index`**: explicit 0-based column index. Explicit columns claim their slot first; remaining columns are stably sorted by `order` and fill the free slots left to right. Duplicate `index` values fail.
- **`order`**: sort weight, default `i32::MAX`; equal values keep declaration order.
- **`value`**: header name or header chain; falls back to the field name when empty.
- **`format`**: equivalent to a field-level format, passed to `rust_xlsxwriter` as the number format for numeric cells (`#[number_format]` / `#[date_time_format]` also merge into it).
- **`#[excel_ignore]`**: field is not exported; on read it is filled with `Default::default()`.
- **`#[column_width(20)]`**: on the struct sets the default width for all columns; on a field overrides that column's width.
- **`#[head_row_height(..)]` / `#[content_row_height(..)]`**: header / data row heights in points.
- **`#[head_style(...)]` / `#[content_style(...)]`**: header / data cell styles, usable on the struct (all columns) or on a field (overrides that column; field properties win and unset properties keep the struct level style). `#[head_font_style(...)]` / `#[content_font_style(...)]` are aliases (e.g. `#[content_font_style(italic)]`). Supported keys: `font`, `font_size`, `bold`, `italic`, `underline`, `font_color`, `background`, `border` / `border_left` / `border_right` / `border_top` / `border_bottom`, `border_color`, `align` (`left`/`center`/`right`/`fill`/`justify`/`distributed`), `vertical` (`top`/`center`/`bottom`/`justify`/`distributed`), `wrap`, `shrink`, `rotation`, `num_format`. Colors accept `#RRGGBB`, `RRGGBB` or `black`/`white`/`red`/`green`/`blue`/`yellow`/`orange`/`gray`; border styles accept `thin`/`medium`/`dashed`/`dotted`/`double`/`thick`/`hair`/`none` etc.
- **`#[freeze_pane(row = 1, col = 0)]`**: freeze panes (freeze the first `row` rows and first `col` columns).
- **`#[once_absolute_merge(first_row = .., last_row = .., first_col = .., last_col = ..)]`**: a region merged once for the whole sheet (merged before headers/data are written; headers and data still go into the top-left cell).
- **`#[content_loop_merge(each_row = n, column_extend = m)]`**: field-level annotation that vertically merges every `n` rows into one block, optionally extending `m` columns to the right. Only the top-left cell of a merged block keeps its value; covered cells are not written.

### Rich cells `WriteCellData<T>`

Mirrors Fesod's `WriteCellData` / `CommentData` / `HyperlinkData` / `FormulaData` / `ImageData`. Declare a field as `WriteCellData<T>` to attach extras to a cell:

```rust
#[derive(ExcelRow)]
struct RichRow {
    #[excel_property("Name")]
    name: WriteCellData<String>,          // .set_note("note text") note
    #[excel_property("Total")]
    total: WriteCellData<f64>,            // .set_formula("=1+2") formula
    #[excel_property("Link")]
    link: WriteCellData<String>,          // .set_hyperlink("https://example.com/") hyperlink
    #[excel_property("Picture")]
    picture: WriteCellData<String>,       // .set_image(ImageData::from_bytes(png)) image (from_path works too)
}

WriteCellData::new("Zhang San".to_owned()).set_note("Team lead")
WriteCellData::new(0.0).set_formula("=1+2")
WriteCellData::new("Example".to_owned()).set_hyperlink("https://example.com/")
WriteCellData::empty().set_image(ImageData::from_bytes(png_bytes))
```

- `WriteCellData<T>` can also be read back: reading fills `value` with the cell value (the cached result for formulas) and `formula` with the formula text (`Some("=1+2")`); notes, images and hyperlinks are write-only.
- Hyperlinks can use `HyperlinkData` to specify display text; images support `ImageData::from_path` / `from_bytes` with optional `set_width` / `set_height`.
- Formulas are written as formula text (`=1+2` / `SUM(A1:A3)`); the cached value written to the cell is the `value` carried by `WriteCellData` (0 if absent).

### Custom converters (`converter`)

When a type does not implement `IntoCellValue` / `FromCellValue`, specify a converter with `#[excel_property("Amount", converter = MoneyConverter)]`. The converter implements `ExcelConverter<T>`:

```rust
struct Money(i64); // cents

struct MoneyConverter;

impl ExcelConverter<Money> for MoneyConverter {
    fn to_cell(value: &Money) -> Result<CellValue, ExcelError> {
        Ok(CellValue::String(format!("¥{}.{:02}", value.0 / 100, value.0 % 100)))
    }

    fn from_cell(value: &CellValue) -> Result<Money, ExcelError> {
        let text = String::from_cell_value(value)?;
        let amount: f64 = text.trim().trim_start_matches('¥').replace(',', "").parse()
            .map_err(|_| ExcelError::DataConvertError(text.clone()))?;
        Ok(Money((amount * 100.0).round() as i64))
    }
}
```

If a type needs only one conversion everywhere, implementing `IntoCellValue` + `FromCellValue` directly is simpler; `converter` is for cases where the same type behaves differently per column.

### Date & time types

Built-in conversions between `chrono` types and Excel date serials (1900 date system, including the 1900-02-29 leap-year bug):

| Rust type | Write | Default format | Read |
|---|---|---|---|
| `NaiveDate` | Date serial (number + date format) | `yyyy-mm-dd` | Converted back when `styles.xml` marks the cell as a date format |
| `NaiveTime` | Fractional serial | `hh:mm:ss` | Converted back from a time format |
| `NaiveDateTime` | Date + time serial | `yyyy-mm-dd hh:mm:ss` | Converted back from a date-time format |
| `DateTime<Utc>` | Same as `NaiveDateTime` (UTC wall clock) | `yyyy-mm-dd hh:mm:ss` | Converted back to UTC `DateTime` |

- `#[date_time_format("...")]` or `#[number_format("...")]` on the field overrides the written format; reading classifies date/time/date-time through `numFmtId` in `styles.xml`.
- When a date cell is read into a `String` field it is formatted with that cell's date format (e.g. `"2024-01-15"`, `"09:30:15"`).
- Reading a date cell into a numeric field such as `f64` yields the raw serial; `.xls` cells supplied as `Data::DateTime` by `calamine` are converted to date cells as well.
- Plain numbers without style information (no date format) are still read as `Number` and never misdetected as dates.

### Field types and conversions

Field types convert through `IntoCellValue` / `FromCellValue`, with these built-in implementations:

| Rust type | Write | Read |
|---|---|---|
| `String`, `&str` | String | Numbers/booleans are formatted to text; empty cell -> `""` |
| `i8`/`i16`/`i32`/`i64`/`isize`, `u8`/`u16`/`u32`/`u64`/`usize` | Number | Integers only; text is parsed as a fallback (works for CSV and text-formatted numbers) |
| `f32`/`f64` | Number | Number or parseable text |
| `bool` | Boolean | Boolean, `0/1` or `"true"/"false"` |
| `char` | String | No `FromCellValue` implementation (read back as `String`) |
| `NaiveDate` / `NaiveTime` / `NaiveDateTime` / `DateTime<Utc>` | Excel date serial + date format | Converted from date-styled cells; text dates are parsed with common formats |
| `rust_decimal::Decimal` | Number (via `f64`, same as `rust_xlsxwriter`) | Number (from its decimal text) or parseable string; bool -> `1`/`0` |
| `WriteCellData<T>` | Value + note / hyperlink / image / formula | Value (cached value for formulas) + `formula: Option<String>` |
| `Option<T>` | `None` -> empty cell | Empty cell -> `None`, otherwise `Some(T)` |
| `CellValue` | Written as-is | Keeps the original value |
| `ExcelRowMap` / `Vec<CellValue>` | Dynamic rows | Dynamic rows |

Integers beyond `2^53` lose precision because Excel numbers are `f64`; for very large integers use a string field (or prefix with `'`). `Decimal` values are written through `f64` as well (Excel's own numeric limit); read values come from the cached cell number or text and are exact for the decimal text Excel stored.

Formula cells read from a workbook are represented as `CellValue::Formula { formula, value }` where `formula` is normalized with a leading `=` and `value` is Excel's cached `<v>` result; `plain()` / all `FromCellValue` conversions use the cached value. `ExcelRowMap::formula(header)` / `formula_at(index)` and `CellValue::formula()` expose the text. Formulas are not recalculated by the library.

## Read matching rules

- **Struct row types**: columns with an explicit `index` are read by position; other columns match the file by **leaf header name** first (so reordered columns still map correctly) and fall back to the declared column position.
- **Dynamic rows `ExcelRowMap`**: the header row (for multi-row headers, the last leaf header row) provides column names; results keep all header columns with empty cells as `CellValue::Empty`.
- `head_row_number`: when not set explicitly, struct types use the header depth computed from annotations (2 for multi-level headers) and dynamic rows default to 1; 0 means no header and column names are `"0"`, `"1"`, ...
- A missing sheet or an unknown sheet name returns `ExcelError`.

## Supported formats

| Format | Write | Read | Notes |
|---|---|---|---|
| `.xlsx` | ✅ | ✅ | Write via `rust_xlsxwriter` (with streaming); read via the built-in streaming zip + XML parser row by row |
| `.xls` | ✅ | ⚙️ `xls` feature | Write BIFF8 via `easyexcel-xls` behind the optional `xls` feature (in-memory model; values, styles, widths, heights, merges, freeze; no streaming/template/sheet options/notes/images/hyperlinks; without the feature `.xls` output returns `ExcelError::Unsupported`). Read via `calamine` (loads the selected sheet into memory) |
| `.csv` | ✅ | ✅ | Write streams row by row (header + records; auto-detected from the `.csv` extension or `.excel_type(ExcelType::Csv)`, single sheet only) with optional `charset` / `CsvFormat`. Read streams record by record, treating non-empty cells as text and converting via `FromCellValue`; supports `charset` / `CsvFormat` |

Format auto-detection uses magic bytes (`PK\x03\x04` -> xlsx, OLE2 header -> xls, otherwise csv); you can force it with `.excel_type(ExcelType::...)`.

Read memory model per format:

| Format | Input | Memory |
|---|---|---|
| `.xlsx` | `.path` / `.file` / `.seekable` | ~ sharedStrings unique table + one row; `.reader` buffers the whole file first |
| `.xlsx` (streaming write, inline strings) | `.path` / `.file` / `.seekable` | ~ one row (sharedStrings is empty) |
| `.xls` | any | `calamine` loads the whole sheet; suitable for small/medium files |
| `.csv` | any | Streamed record by record, ~ one row |

## Performance and memory benchmarks

`tests/large_file.rs` is an ignored benchmark: it streams **1,000,000 rows x 3 columns** (`id: i64` / `name: String` / `amount: f64`, unique names per row) to a file, reads it back row by row with a `ReadListener`, verifies the values, tracks peak heap usage with a counting global allocator, and compares against a full `calamine` read of the same file:

```bash
cargo test -p next-web-excel-document --release --test large_file -- --ignored --nocapture
```

Local results (release; read stages alternate 5 rounds and report the best round; timings vary about ±10% by machine):

| Operation | Time | Throughput | Peak heap delta | Allocations | Notes |
|---|---|---|---|---|---|
| streaming write (17.5 MB file, default level 6) | 2.32 s | ~430K rows/s | **1.14 MB** | — | `write_data_owned` writes in batches; `String` fields are moved, not cloned |
| streaming read (struct mapping) | 1.68 s | ~590K rows/s | **0.04 MB** | **1.000/row** | `#[derive(ExcelRow)]` + listener; only the inline string allocation remains |
| streaming read (`ExcelRowMap` dynamic rows) | 1.68 s | ~600K rows/s | **0.04 MB** | **1.000/row** | Shared headers + recycled cell buffer; on par with structs |
| calamine full read of the same file | 1.68 s | ~600K rows/s | **262.9 MB** | — | Loads the whole sheet into `Range<Data>` |

Numbers come from a development machine and vary with hardware/compression. Conclusions:

- **Streaming read/write are in place**: memory does not grow with row count (1M rows peak < 2 MB above), so hundreds of thousands / millions of rows do not OOM from a one-shot load
- **Read speed**: ~590K rows/s, on par with calamine's pure full read, while memory differs by three orders of magnitude (0.04 MB vs 263 MB)
- **`ExcelRowMap` vs struct mapping**: both time and allocation counts are on par (dynamic rows only allocate the strings themselves; the cells buffer is recycled after the callback)
- For Excel-saved files with `sharedStrings.xml`, reading additionally keeps the unique string table in memory and clones strings, costing a bit of throughput; files written by this library's streaming mode use inline strings and avoid that

### Allocation reductions on the read hot path

- **Zero-allocation attribute values**: `<row r="..">` / `<c r=".." t="..">` attribute values borrow `&str` straight from the event buffer (copying only for entities or whitespace normalization), and quick-xml's duplicate-attribute check is disabled (it allocates a `Vec` on every `attributes()` call)
- **Single attribute scan per cell**: `r`, `t` and `s` are read in one pass over each `<c>` tag
- **Inline strings built in one step**: string cell text is built directly into the final `String` (one allocation, one copy) instead of staging through a reusable buffer
- **String ownership moves**: `from_excel_row_parts` generated by `#[derive(ExcelRow)]` uses `FromCellValue::from_cell_value_owned` to **move** the `CellValue::String` buffer into struct fields without cloning; the emptied cells buffer goes back to the reader for reuse. Dynamic rows (`ExcelRowMap` / `Vec<CellValue>`) return the cells buffer through `ExcelRow::recycle_cells` for the next row
- **Shared headers**: `ExcelRowData::headers` uses `Arc<Vec<String>>`, so dynamic-row headers are shared across every row of the sheet instead of cloned per row
- **Reused row buffers**: CSV/XML/xls raw rows, cell text buffer and target cells buffers are reused across rows; numeric columns allocate nothing
- **Write side**: column layout (position mapping, `Format`) is resolved once per row type; `write_data_owned` + `into_cell_value_owned` move `String` fields straight into cells; cell values move into `rust_xlsxwriter` by ownership; `compression_level(1..=9)` trades write speed against file size

### 20 columns x 10K / 100K rows (aligned with the Fesod JMH benchmark)

`tests/benchmark_20col.rs` reproduces the 20-column `BenchmarkData` shape of Apache Fesod's `fesod-benchmark` (9 strings, 7 numbers, 1 bool, 2 date strings, 1 two-decimal amount; fixed seed 42 and date anchor 2024-01-01). It reports average ms/op, allocated bytes per op (equivalent to JMH `-prof gc` `gc.alloc.rate.norm`) and peak heap delta:

```bash
cargo test -p next-web-excel-document --release --test benchmark_20col -- --ignored --nocapture
```

Local results (AMD Ryzen 9 7945HX / Windows / release; multiple runs vary about ±8%, representative values shown):

| Size | Operation | Avg time | Throughput | Allocation | Peak heap delta | File size |
|---|---|---|---|---|---|---|
| 10K x 20 | Write XLSX (default level 6) | 166 ms/op | 60K rows/s | **39.8 MB/op** | 0.16 MB | 2.2 MB |
| 10K x 20 | Write XLSX (`compression_level(1)`) | **97 ms/op** | 103K rows/s | 39.8 MB/op | 0.16 MB | 3.2 MB |
| 10K x 20 | Read XLSX | 121 ms/op (112-123) | 83-89K rows/s | **1.8 MB/op** | 0.04 MB | 2.2 MB |
| 100K x 20 | Write XLSX (default level 6) | 1677 ms/op | 60K rows/s | **396.6 MB/op** | 0.16 MB | 21.8 MB |
| 100K x 20 | Write XLSX (`compression_level(1)`) | **1001 ms/op** | 100K rows/s | 396.6 MB/op | 0.16 MB | 32.3 MB |
| 100K x 20 | Read XLSX | 1152-1196 ms/op | 84-87K rows/s | **17.7 MB/op** | 0.04 MB | 21.8 MB |

Comparison against public Fesod numbers (the only public data found is the 10K case: Apple M1 / Corretto JDK 23 / single fork, local JMH results from PR #1208 and #1209; official 100K numbers are not published):

| Metric (10K x 20 XLSX) | This library | Fesod (public) | Difference |
|---|---|---|---|
| Write time (default level 6) | 166 ms/op | 199.2 ms/op | ~17% faster |
| Write time (`compression_level(1)`) | 97 ms/op | 199.2 ms/op | ~51% faster (45% larger file) |
| Write allocation | 39.8 MB/op | 155.2 MB/op | ~**1/4** (74% less) |
| Read time | 121 ms/op (112-123) | 102.5 ms/op | ~10-18% slower |
| Read allocation | 1.8 MB/op | 105.5 MB/op | ~**1/59** (98% less) |

Read notes:

- **Allocation gap is the largest**: Fesod allocates `BenchmarkData` + 9 strings + `BigDecimal`/date objects per row (105 MB for 10K rows); this library moves strings into struct fields with no extra heap allocations for the row object — 1.8 MB for 10K rows (~180 bytes/row, exactly the content length of 11 strings) and 17.7 MB for 100K rows linearly, with a flat 0.04 MB heap peak (same as the 3-column case). The write path still allocates one cells buffer per row plus `rust_xlsxwriter`'s internal `Arc<str>` copy, so write allocation grows linearly to 397 MB, still ~1/4 of Fesod's.
- **Write time is bounded by `rust_xlsxwriter`**: on the same machine and data, calling `rust_xlsxwriter` directly for 10K x 20 takes ~110 ms / 35.5 MB, while this library's full write chain (object mapping, column layout) takes ~116 ms / 40 MB — about 5% time + 4.6 MB of own overhead (one cells `Vec` per row). Going faster means tuning compression level or replacing the writer backend. `compression_level(1)` cuts deflate time, taking 10K writes from 166 ms to 97 ms at the cost of 2.2 MB -> 3.2 MB; level 3 sits in between.
- **Read time**: on the 3-column file this library matches calamine's full read (1.68 s vs 1.68 s); on 20 columns it is ~10-18% slower than the public Fesod value, but machines and methodology differ (Fesod is a single-fork 10K result), so treat timing differences as indicative only.
- **Methodology differences**: Fesod's 20 columns include `BigDecimal`, `LocalDate` and `LocalDateTime` (numeric + date format). This benchmark intentionally keeps the earlier data shape (date columns as `"yyyy-MM-dd"` / `"yyyy-MM-dd HH:mm:ss"` strings, amounts as `f64`; the library now supports `chrono` date types and date-style round-trips, but benchmark data was left unchanged for comparability), so conversion is slightly lighter here and written date columns are text. CSV writing is supported, but this benchmark still runs XLSX only.
- All 100K numbers are measured locally; Fesod does not publish 100K values (its README states no baseline is published), so only 10K is compared.

## Web server integration

Three goals: **never load the whole file into memory**, **never block the async runtime**, and **keep bounds / backpressure / early stopping**. The examples below use axum (other frameworks are the same as long as you can adapt to a `Write + Send` target).

### 1. Upload + read: stream to disk, then stream-parse

Do not use `multipart.bytes()` or `extract::Bytes` to collect the upload in memory. Write the request stream straight to a temporary file, then let `excel-document` stream-parse it through `.path()`:

```rust
use axum::{
    extract::{Multipart, State},
    http::StatusCode,
    Router,
};
use excel_document::{ExcelDocument, ExcelError, ExcelReaderBuilder, ExcelRow};
use tokio::io::AsyncWriteExt;

#[derive(ExcelRow)]
struct User {
    #[excel_property("Name")]
    name: String,
    #[excel_property("Age")]
    age: i64,
}

async fn import(mut multipart: Multipart) -> Result<String, (StatusCode, String)> {
    // 1) receive the file: write chunk by chunk to a temp file, no big memory buffer
    let mut field = multipart
        .next_field()
        .await
        .map_err(|e| (StatusCode::BAD_REQUEST, e.to_string()))?
        .ok_or((StatusCode::BAD_REQUEST, "missing file".to_owned()))?;

    let path = std::env::temp_dir().join(format!("upload-{}.xlsx", std::process::id()));
    // Production: use tempfile::NamedTempFile or a RAII guard so cleanup runs on error/cancel too
    let mut file = tokio::fs::File::create(&path)
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;

    let mut total: u64 = 0;
    while let Some(chunk) = field
        .chunk()
        .await
        .map_err(|e| (StatusCode::BAD_REQUEST, e.to_string()))?
    {
        total += chunk.len() as u64;
        if total > 50 * 1024 * 1024 {
            // hard business limit (also pair with DefaultBodyLimit / gateway limits)
            let _ = tokio::fs::remove_file(&path).await;
            return Err((StatusCode::PAYLOAD_TOO_LARGE, "file too large".to_owned()));
        }
        file.write_all(&chunk)
            .await
            .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    }
    file.flush().await.ok();
    drop(file);

    // 2) parsing is blocking: run it in spawn_blocking so it cannot starve async workers
    let path_for_task = path.clone();
    let result = tokio::task::spawn_blocking(move || -> Result<usize, ExcelError> {
        let rows = ExcelReaderBuilder::<User>::new()
            .path(&path_for_task)   // streaming read, no full-sheet load
            .start_row(0)
            .num_rows(10_000)       // cap rows processed so huge files cannot take the service down
            .sheet()?
            .do_read()?;
        Ok(rows.len())
    })
    .await
    .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;

    // 3) clean up the temp file
    let _ = tokio::fs::remove_file(&path).await;

    match result {
        Ok(count) => Ok(format!("imported {count} rows")),
        Err(ExcelError::DataConvertError(msg)) | Err(ExcelError::CommonError(msg)) => {
            Err((StatusCode::BAD_REQUEST, msg))
        }
        Err(err) => Err((StatusCode::BAD_REQUEST, err.to_string())),
    }
}
```

Key points:

- **axum's `DefaultBodyLimit` is only 2 MB by default** — raise it per route (`Router::new().layer(DefaultBodyLimit::max(50 * 1024 * 1024))`) and also enforce the limit while streaming in the handler; configure `client_max_body_size` on Nginx/gateways too.
- The temp file must be removed on **every** branch; use `tempfile::NamedTempFile` or a `Drop` guard in production so client disconnects/errors leave nothing behind.
- Use random temp file names in a controlled directory; never trust the uploaded file name.
- Suggested status mapping: parse/conversion errors -> `400`, size exceeded -> `413`, unsupported format -> `415`, internal IO/disk errors -> `500`.

### 2. Avoiding OOM on reads

| Technique | How | Notes |
|---|---|---|
| Seekable streaming reads | `.path(p)` / `.file(f)` / `.seekable(r)` | `.xlsx` is parsed row by row with zip + SAX, keeping only `sharedStrings` + one row; **do not** use `.reader(non-seekable)` for large files, it buffers everything first |
| Project only needed columns | Define a smaller `ExcelRow` struct for reading | Static column mapping copies only used columns; other columns are dropped during parsing |
| Range reads | `.start_row(n).num_rows(m)` | Skip the first `n` data rows and read at most `m`; stops parsing zip/XML as soon as `m` rows are read |
| Row-by-row handling | Write/validate inside `ReadListener::invoke` instead of collecting with `do_read` | `do_read` keeps all rows in memory and is only for small result sets |
| Early stop | Return `Err` from listener `invoke` | Reading stops immediately (can implement quotas/cancellation); `on_error` decides whether to rethrow |
| Limit concurrency | `Semaphore` / `tower::limit::ConcurrencyLimitLayer` | Each parse holds one `spawn_blocking` thread; cap concurrent imports |

Additional notes:

- **Range boundaries**: `start_row` skips **data rows** (excluding headers, 0-based). `.xlsx` is compressed XML and cannot seek to row `n` directly, so the parser still decompresses earlier rows sequentially, but **allocates no mapped data for skipped rows**; after `start_row + num_rows` it stops immediately without decompressing later XML.
- **`sharedStrings` memory**: Excel-saved `.xlsx` files usually put all strings in `sharedStrings.xml`, which is loaded in full when parsing (size ≈ total unique string content, usually much smaller than all cell data, but files with a huge number of unique strings still need care). Files written by this library's `streaming(true)` mode use inline strings with an empty `sharedStrings`, so export-then-import memory stays flat.
- **`.xls`** is still loaded whole by `calamine` (legacy format limitation) and suits small/medium files only; convert to `.xlsx` upstream or reject very large files.
- **`.csv`** is streamed record by record without loading the whole file.

Range read example:

```rust
// Read only data rows 1000-1999 (0-based data row offset) and keep only the needed columns
#[derive(ExcelRow)]
struct UserBrief {
    #[excel_property("Name")]
    name: String,
    #[excel_property("Age")]
    age: i64,
}

let rows = ExcelReaderBuilder::<UserBrief>::new()
    .path("big.xlsx")
    .start_row(1000)
    .num_rows(1000)
    .sheet()?
    .do_read()?;
```

### 3. Streaming export to an HTTP response

Use `.streaming(true)` to generate xlsx row by row into a `Write + Send` channel; the HTTP response body consumes the byte stream. The channel is **bounded**, which gives natural backpressure:

```rust
use axum::{
    body::{Body, Bytes},
    http::{header, StatusCode},
    response::{IntoResponse, Response},
};
use excel_document::{ExcelDocument, ExcelDocumentFactory, WriteSheet};
use std::io::{self, Write};
use tokio::sync::mpsc;
use tokio_stream::wrappers::ReceiverStream;

struct ChannelWriter {
    tx: mpsc::Sender<Result<Bytes, io::Error>>,
    buf: Vec<u8>,
}

impl ChannelWriter {
    fn new(tx: mpsc::Sender<Result<Bytes, io::Error>>) -> Self {
        Self { tx, buf: Vec::with_capacity(64 * 1024) }
    }
}

impl Write for ChannelWriter {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        self.buf.extend_from_slice(data);
        if self.buf.len() >= 64 * 1024 {
            self.flush()?;
        }
        Ok(data.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        if self.buf.is_empty() {
            return Ok(());
        }
        let chunk = Bytes::from(std::mem::take(&mut self.buf));
        // Blocks when the bounded channel is full: a slow client slows the export (backpressure)
        self.tx.blocking_send(Ok(chunk)).map_err(|_| {
            // Send fails after the client disconnects; turn it into an IO error to stop xlsxwriter
            io::Error::new(io::ErrorKind::BrokenPipe, "client disconnected")
        })
    }
}

async fn export() -> Response {
    // Capacity 16 chunks (~64KB each): ~1MB upper bound, independent of data size
    let (tx, rx) = mpsc::channel::<Result<Bytes, io::Error>>(16);

    let task = tokio::task::spawn_blocking(move || -> Result<(), excel_document::ExcelError> {
        let mut writer = ExcelDocument::write_with_w(ChannelWriter::new(tx))
            .streaming(true) // row-by-row, no whole-workbook buffering
            .build()?;

        // For large datasets query by page and write_data per batch; do not collect one huge Vec first
        let mut page = 0;
        loop {
            let batch: Vec<User> = query_page(page); // your paged query
            if batch.is_empty() {
                break;
            }
            writer.write_data(&batch, WriteSheet::default())?;
            page += 1;
        }
        writer.finish()
    });

    // Note: the response returns before the body starts streaming, so task errors can only abort
    // the connection or be logged. If parameter/auth errors must return JSON, validate before spawn.
    tokio::spawn(async move {
        if let Err(error) = task.await {
            eprintln!("export task failed: {error:?}");
        }
    });

    Response::builder()
        .status(StatusCode::OK)
        .header(
            header::CONTENT_TYPE,
            "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
        )
        .header(header::CONTENT_DISPOSITION, "attachment; filename=\"export.xlsx\"")
        .body(Body::from_stream(ReceiverStream::new(rx)))
        .unwrap()
}
```

Key points:

- **Backpressure**: `mpsc::channel(16)` is bounded. A slow/disconnected client blocks `blocking_send` in the writer thread, pausing the paged query so memory cannot grow without bound; to drop tasks instead, check `try_send` or `is_closed()` between batches.
- **Client disconnect**: once the receiver `rx` is dropped, `blocking_send` fails -> `ChannelWriter` returns `BrokenPipe` -> `rust_xlsxwriter` returns `XlsxError::IoError` -> the batch loop exits via `?` without querying more data.
- **Concurrency cap**: each export holds a `spawn_blocking` thread until it finishes; cap concurrent exports with a `Semaphore` / `ConcurrencyLimitLayer` (e.g. 1-2x CPU cores) so the blocking pool is not exhausted.
- **Response headers**: streaming responses have no `Content-Length` (chunked). Encode non-ASCII file names in `Content-Disposition` with `filename*=UTF-8''...`.
- **Timeouts/proxies**: do not apply short request timeouts to long exports; disable response buffering on Nginx etc. (`X-Accel-Buffering: no`).
- **File size trade-off**: streaming mode uses inline strings, so files with many repeated strings are slightly larger than shared-string workbooks; that is the price of constant memory.

### 4. Blocking calls and the async runtime

All APIs are synchronous and blocking (file I/O plus CPU work for XML parsing and deflate compression). In async web handlers always wrap the whole operation in `spawn_blocking`:

```rust
let result = tokio::task::spawn_blocking(move || {
    ExcelReaderBuilder::<User>::new()
        .path(&path)
        .sheet()?
        .do_read()
})
.await??;
```

Do not call large synchronous reads/writes directly in an async handler or you will block other connections on the same tokio worker.

### 5. Cancellation and limits

- **Import cancellation**: check a cancellation token (`CancellationToken` / `AtomicBool`) or quota in `ReadListener::invoke`; return `Err(ExcelError::CommonError("cancelled".into()))` to stop parsing immediately.
- **Row cap**: `.num_rows(n)` is both a safety and performance boundary; parsing stops once reached.
- **File size cap**: limit bytes at the entry point (see the upload example + `DefaultBodyLimit` + gateway limits).
- **Error handling**: distinguish `400` (bad file/type mismatch: `Calamine`/`Csv`/`DataConvertError`/`CommonError`), `413` (too large), `415` (unsupported format), `500` (disk/internal IO); never expose internal error details to clients.
- **Temp files**: controlled directory + random names + RAII cleanup; enforce disk quotas; clean up after success, failure and timeout.
- **CSV encoding**: `.charset("GBK")` and `CsvFormat` are decoded/encoded in streaming mode with `encoding_rs`; unknown charsets return `ExcelError::GenerateError`.

## Error handling

A single error type `ExcelError`:

| Variant | Scenario |
|---|---|
| `Io` | File/stream I/O failure |
| `Xlsx` | `rust_xlsxwriter` write failure |
| `Calamine` | xls/xlsx parse failure |
| `Csv` | csv parse failure |
| `GenerateError` | Builder/writer misuse, duplicate or out-of-range column index |
| `CommonError` | General errors such as a missing sheet |
| `DataConvertError` | Cell value cannot be converted to the target field type |
| `Unsupported` | Unsupported feature (e.g. writing `.xls` when the `xls` feature is disabled) |

## Tests

```bash
# Integration tests (48 cases by default; 50 with `--features xls`):
# roundtrip 21 + features 8 + template 6 + requirements 13 (+1 xls) + xls_large 1
cargo test -p next-web-excel-document
cargo test -p next-web-excel-document --features xls

# 1M-row performance / memory benchmark (ignored by default)
cargo test -p next-web-excel-document --release --test large_file -- --ignored --nocapture

```

## Known limitations / roadmap

Remaining gaps vs. Fesod:

- **`.xls` output** (opt-in `xls` feature): no streaming mode, template fill, notes/images/hyperlinks (returns `ExcelError::Unsupported` for those attachments), sheet options, or style features BIFF8 does not represent (rotation, shrink-to-fit); column widths / row heights are written to BIFF8 records but the `easyexcel-xls` reader used in tests does not expose them.
- **Formula calculation**: formula cells carry cached `<v>` values and `<f>` text, but the library never recalculates; written formulas have no calculation engine either and recalc when opened in Excel. Shared-formula follower cells (`<f t="shared" si=".."/>` without text) have no formula text to expose.
- **Decimal precision**: `rust_decimal::Decimal` is built in, but Excel stores numbers as `f64` (the same conversion `rust_xlsxwriter` uses for its `rust_decimal` support), so values are rounded to `f64` on write; other decimal types need a custom converter or the `IntoCellValue`/`FromCellValue` traits.
- **CSV**: UTF-16LE/BE are read-only (no encoder); CSV output is a single sheet and only accepts `\n` / `\r\n` / `\r` record separators.
- **Template fill**: merged ranges, sheet option ranges and formula references pointing at moved rows are shifted, but formulas inside generated rows are copied verbatim (no per-row relative reference translation) and cross-sheet references are not rewritten.
- **Sheet options**: declarative common cases only (no icon sets / data bars / color scales / date or time validations — use `Custom` formulas for those); Fesod's `WriteHandler` escape hatch does not exist.
- **Styles in `.xls`**: BIFF8 model supports font, fill, borders (dash-dot variants map to dashed), alignment, wrap and number format; rotation and shrink-to-fit are xlsx-only.
- `.xls` reads still load the whole sheet via `calamine`; `.xlsx` reading keeps the `sharedStrings` table in memory (see above)
- Non-seekable input streams (`.reader(R)`) cannot be parsed in constant memory; for web uploads stream to a temp file first and use `.path`
- Streaming writes require sequential sheet order, increasing row numbers and layout configuration before data (which the library already follows), and use inline strings so files with many repeated strings are slightly larger

## License

Same as the repository root: MIT OR Apache-2.0.
