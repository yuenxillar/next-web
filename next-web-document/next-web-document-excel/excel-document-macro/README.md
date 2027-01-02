# excel-document-macro

Derive macro for [`excel-document`](https://crates.io/crates/excel-document), providing
Fesod-style row mapping without `serde`.

This crate is an implementation detail: depend on `excel-document` (or
`document-excel`) and import the derive from `excel_document`:

```rust
use excel_document::ExcelRow;

#[derive(ExcelRow)]
struct User {
    #[excel_property("Name")]
    name: String,
    #[excel_property(value = ["Basic Info", "Age"], order = 1)]
    age: i64,
    #[excel_ignore]
    internal: String,
}
```

Supported attributes: `#[excel_property(value = [...], index = ..., order = ..., format = "...", converter = ...)]`,
`#[excel_ignore]`, `#[column_width]`, `#[head_row_height]`, `#[content_row_height]`,
`#[date_time_format]`, `#[number_format]`, `#[head_style]`, `#[content_style]`,
`#[freeze_pane]`, `#[once_absolute_merge]` and `#[content_loop_merge]`.

See the [`excel-document` README](https://crates.io/crates/excel-document) for full
documentation.
