# next-web-easy-excel-macro

Derive macro for [`next-web-easy-excel`](https://crates.io/crates/next-web-easy-excel), providing
EasyExcel / Fesod-style row mapping without `serde`.

This crate is an implementation detail: depend on `next-web-easy-excel` (or
`next-web-document-excel`) and import the derive from `easy_excel`:

```rust
use easy_excel::ExcelRow;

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

See the [`next-web-easy-excel` README](https://crates.io/crates/next-web-easy-excel) for full
documentation.
