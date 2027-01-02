# next-web-document-excel

[English](README.md) | 简体中文

Next Web 工作空间的 Excel 读写模块，是对
[`next-web-excel-document`](https://crates.io/crates/next-web-excel-document) 的薄门面包，完整重新导出其 API。

库（lib）名同样是 `excel_document`，因此无论依赖哪个包，业务代码都保持一致：

```toml
[dependencies]
next-web-document-excel = "0.1.0"
# 等价写法：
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

功能（完整文档见
[`next-web-excel-document` README](https://crates.io/crates/next-web-excel-document)）：

- 流式 `.xlsx` 读取（`zip` + `quick-xml`，单行常量内存）与流式写出（`rust_xlsxwriter`，可直接写任意
  `Write + Send` 目标 / HTTP 响应）
- 范围读取（`start_row` / `num_rows`）、`.xls` 通过 `calamine` 读取并支持 BIFF8 写出、`.csv` 读写及
  `charset` 与 `CsvFormat`（分隔符 / 引号 / 转义 / 记录分隔符 / BOM）
- `#[derive(ExcelRow)]` + Fesod 风格注解（不依赖 `serde`）、动态行 `ExcelRowMap`
- 样式（结构体级与字段级）、冻结窗格、合并单元格、富单元格（`WriteCellData`：公式 / 超链接 / 批注 /
  图片）、自定义转换器、`chrono` 日期时间类型、内置 `rust_decimal::Decimal`
- 公式文本读取（`CellValue::Formula`、`ExcelRowMap::formula`、`WriteCellData.formula`）
- `WriteSheet` 声明式选项：`autofilter`、`conditional_format`、`data_validation`
- 模板填充（`with_template` + `fill_variables` / `fill_list`）；行下移时同步平移合并区域与公式引用

## 许可协议

MIT OR Apache-2.0
