# excel-document

[English](README.md) | 简体中文

一个 Rust 的 Excel 读写工具箱，提供链式写法与注解式行映射：

- **写**：基于 [`rust_xlsxwriter`](https://crates.io/crates/rust_xlsxwriter) 输出 `.xlsx`，支持 streaming 逐行写出到任意 `Write + Send`（可直接接 HTTP 响应流）；`.xls`（BIFF8）通过可选 feature `xls` 启用 `easyexcel-xls` 写出；`.csv` 支持编码与格式配置
- **读**：`.xlsx` 使用自带的流式解析器（`zip` + `quick-xml`）逐行读取，不会整表载入内存；`.xls` 通过 [`calamine`](https://crates.io/crates/calamine) 读取；`.csv` 逐条流式读取
- **范围读取**：`start_row` / `num_rows` / `head_row_number` 控制读取区间与表头，超出范围的行不会分配内存
- **行映射**：`#[derive(ExcelRow)]` + Fesod 风格属性（`#[excel_property]`、`#[excel_ignore]`、`#[column_width]` ...），不依赖 serde
- **动态行**：不定义结构体时用 `ExcelRowMap` 按表头读写
- **样式与布局**：结构体级与字段级 `#[head_style]` / `#[content_style]`（字体、颜色、填充、边框、对齐、换行）、`#[freeze_pane]`、`#[once_absolute_merge]`、`#[content_loop_merge]`
- **Sheet 选项**：`WriteSheet::autofilter`、`conditional_format`、`data_validation`（在写数据前应用，streaming 模式同样可用）
- **富单元格与公式**：`WriteCellData<T>` 支持公式、超链接、批注、图片；读取时公式文本回填到 `CellValue::Formula` / `ExcelRowMap::formula` / `WriteCellData.formula`
- **日期时间**：`chrono` 的 `NaiveDate` / `NaiveTime` / `NaiveDateTime` / `DateTime<Utc>` 与 Excel 日期序列号互转（读取时解析 `styles.xml` 识别日期样式）
- **转换器**：`#[excel_property(converter = ...)]` 自定义 `ExcelConverter<T>`；内置 `rust_decimal::Decimal` 转换（与 `rust_xlsxwriter` 自身的 `rust_decimal` 支持一致）
- **CSV**：读写 `.csv`，支持 `charset(...)`（GBK、gb18030、UTF-16 读等）、BOM 与 `CsvFormat`（分隔符、引号、转义、记录分隔符、引号策略）
- **模板填充（fill）**：打开已有 `.xlsx` 模板，替换 `{变量}` 占位符并展开 `{.字段}` / `{前缀.字段}` 列表 placeholder，保留模板样式与其它部分；列表下移行时同步平移合并区域与公式引用

> 当前版本：`0.1.0`（开发中，接口仍可能调整）

## 目录结构

```
excel-document/
├── Cargo.toml
├── README.md
├── src/
│   ├── lib.rs        # ExcelDocument / ExcelDocumentFactory 入口与导出
│   ├── enums.rs      # ExcelType（Xls / Xlsx / Csv）
│   ├── error.rs      # ExcelError
│   ├── row.rs        # ExcelRow trait、注解元数据、CellValue、类型转换、ExcelRowMap
│   ├── date.rs       # chrono 日期类型 ↔ Excel 日期序列号、日期格式识别
│   ├── style.rs      # ExcelStyle / MergeRegion / BorderStyle / 对齐枚举
│   ├── cell_data.rs  # WriteCellData / HyperlinkData / ImageData（公式/超链接/批注/图片）
│   ├── csv_format.rs # CSV 编码转码 + CsvFormat / CsvQuoteStyle
│   ├── sheet_options.rs # 自动筛选 / 条件格式 / 数据验证配置
│   ├── template.rs   # 模板填充（fill）：读取模板、替换变量、展开列表、回写 xlsx
│   ├── write/        # 写路径：builder / writer（xlsx、xls、csv）/ sheet 配置
│   └── read/         # 读路径：builder / 流式 xlsx 解析器 / reader
└── tests/
    ├── roundtrip.rs     # 集成测试（常规功能）
    ├── features.rs      # 日期、样式、合并、冻结、富单元格、转换器、CSV 写入测试
    ├── template.rs      # 模板填充测试（变量、列表、方向、样式、重复填充）
    ├── requirements.rs  # 功能补齐测试：Decimal、CSV 编码/格式、字段级样式、公式读取、sheet 选项、模板平移、xls 写出
    ├── xls_large.rs     # 5 万行 .xls 写出 + 回读回归（SST CONTINUE 分片，仅 `xls` feature 编译）
    ├── large_file.rs    # 百万行性能/内存基准（#[ignore]，默认不跑）
    └── benchmark_20col.rs # 20 列 × 1 万/10 万行基准，对齐 Fesod 口径（#[ignore]）
```

宏定义在同级 crate `excel-document-macro`。

## 快速开始

在 `Cargo.toml` 引入：

```toml
[dependencies]
next-web-excel-document = "0.1.0"
# 或使用 Next Web 门面包（API 相同，库名同样是 `excel_document`）：
# next-web-document-excel = "0.1.0"
```

Cargo 包名为 `next-web-excel-document`，库（lib）名为 `excel_document`，所以代码里的 `use excel_document::...`
保持不变；`next-web-document-excel` 是薄门面包，以同样的库名重新导出同一套 API。

### Feature

默认构建不带任何可选依赖，目前只有一个可选 feature：

| Feature | 默认 | 作用 |
|---|---|---|
| `xls` | 关闭 | 通过 `easyexcel-xls` / `easyexcel-model` 支持 `.xls`（BIFF8）**写出**（会引入这套依赖树） |

```toml
next-web-excel-document = { version = "0.1.0", features = ["xls"] }
```

`.xls` 读取（经 `calamine`）始终可用，不需要该 feature。未启用 `xls` 时写 `.xls`（`.xls` 路径或
`ExcelType::Xls`）会返回 `ExcelError::Unsupported`，错误信息里会提示需要开启的 feature。

所有 API 都是同步阻塞的。在 async 运行时（tokio、async-std 等）中请把读写操作放进 `tokio::task::spawn_blocking`（或对应运行时的阻塞线程池），详见[与 Web 服务器适配](#与-web-服务器适配)。

## 写入

### 1. 结构体 + 注解

```rust
use excel_document::{ExcelDocument, ExcelDocumentFactory, ExcelRow};

#[derive(Debug, Clone, ExcelRow)]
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
    #[excel_ignore]
    internal: String,
}

let users = vec![
    User {
        id: 1,
        name: "张三".to_owned(),
        score: 88.5,
        active: true,
        note: Some("班长".to_owned()),
        internal: "x".to_owned(),
    },
];

ExcelDocument::write_with_path("users.xlsx")?
    .sheet_with_name("用户")?
    .do_write(&users)?;
```

`do_write` 会写入数据并完成保存（`finish`）。`Option::None` 写成空单元格；`#[excel_ignore]` 的字段不参与输出。

### 2. 多个 sheet / 多次追加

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

`WriteSheet` 也可以用 `sheet_no` 指定 0-based 的 sheet 序号；同名 sheet 的多次 `write_data` 会按表头对齐后追加到后续行（`WriteSheet::default()` 默认指向第一个 sheet，多次调用会向同一个 `Sheet1` 追加）。

### 3. 内存 buffer / 任意输出目标

```rust
let mut writer = ExcelDocument::write().build()?; // 默认写到内存
writer.write_data(&users, WriteSheet::default())?;
let bytes: Vec<u8> = writer.finish_to_bytes()?;
```

```rust
use std::io::Cursor;

// 任意 Write + Send 目标（Cursor、文件、通道等）
let cursor = Cursor::new(Vec::new());
let mut writer = ExcelDocument::write_with_w(cursor).build()?;
writer.write_data(&users, WriteSheet::default())?;
writer.finish()?;
```

### 4. 流式写出（大文件 / HTTP 响应）

开启 `.streaming(true)` 后使用 `rust_xlsxwriter` 的 streaming 模式：每一行数据直接写入目标流，不在内存里攒整本工作簿，也不使用临时文件：

```rust
let mut writer = ExcelDocument::write_with_path("big.xlsx")?
    .streaming(true)
    .build()?;

// 分批查询、分批写入，内存只保留当前批次
for batch in batches {
    writer.write_data(&batch, WriteSheet::default())?;
}

writer.finish()?; // 写出中央目录并 flush
```

`writer.write_data_owned(rows, WriteSheet::default())?` 接受任意 `IntoIterator<Item = T>`，消费每一行并把 `String` 字段直接移入单元格（不克隆），适合边查边写的导出场景；`#[excel_ignore]` 字段会被直接丢弃。

`.compression_level(1..=9)` 设置 xlsx 容器的 zip 压缩级别（默认 6）：级别越低写得越快、文件越大，例如 1 万行 × 20 列时级别 1 比默认快约 40%、文件大约 45%；非法值在 `build()` 时返回 `ExcelError::GenerateError`。

限制（由 streaming 模式本身决定，违反时返回 `ExcelError::GenerateError`）：

- **sheet 必须顺序写**：当前 sheet 写完后只能新建下一个 sheet，不能回头再写之前的 sheet（`streaming_write_sheets_are_sequential` 测试覆盖了这一点）
- 行必须按行号递增写入；表头/列宽/行高等布局配置要在写数据之前设置（库已按此顺序调用）
- 输出目标只需要 `Write + Send + 'static`，不需要 `Seek` —— 因此可以直接写入 HTTP 响应通道（见下文示例）
- 流式模式使用 inline string（不维护 sharedStrings 表），内存基本恒定在当前行；代价是重复文本较多时文件体积会比 sharedString 模式稍大

`writer.is_streaming()` 可查询当前 writer 是否处于流式模式。

### 5. 动态行（无结构体）

```rust
use excel_document::ExcelRowMap;

let mut rows: Vec<ExcelRowMap> = Vec::new();
for i in 0..3 {
    let mut row = ExcelRowMap::new();
    row.insert("编号", i);
    row.insert("姓名", format!("用户{i}"));
    rows.push(row);
}

ExcelDocument::write_with_path("dynamic.xlsx")?
    .sheet()?
    .do_write(&rows)?;
```

`ExcelRowMap` 第一行的 `headers` 决定表头行；也可以使用 `Vec<CellValue>` 按列位置直接写入（无表头）。

### 6. 模板填充（fill）

对应 Fesod 的 `withTemplate` + `fill`：先准备一个普通 `.xlsx` 模板（占位符就是普通文本），然后用模板写出结果。模板里的样式、列宽、合并、图片、批注、数据验证等其它内容会原样保留，只会改写目标 sheet 中被填充的行。

模板占位符语法（写在单元格文本里）：

| 写法 | 含义 |
|---|---|
| `{name}` | 变量占位符，由 `fill_variables` 用 `ExcelRowMap` 里的 `name` 替换；单元格里只有这一个占位符时保留值的原始类型（数字 / 布尔 / 日期），混有普通文字或一个单元格多个占位符时按文本拼接 |
| `{.name}` | 列表占位符（无前缀），由 `fill_list` 按行（默认）或按列（水平方向）展开 |
| `{list.name}` | 带前缀的列表占位符，由 `fill_list_prefixed("list", ...)` 填充，可和 `{.name}` 同时存在于一个模板 |
| `\{` / `\}` | 转义的字面花括号 |

```rust
// 模板内容（普通单元格文本即可）：
//   A1: {title}            订单标题
//   A2: 名称  B2: 数量
//   A3: {.name}  B3: {.qty}
//   A4: 合计  B4: 100

let mut writer = ExcelDocument::write_with_path("orders.xlsx")?
    .with_template("order_template.xlsx")   // 也可用 .with_template_bytes(bytes)
    .build()?;

// 1) 变量填充
let mut vars = ExcelRowMap::new();
vars.insert("title", "9 月订单");
writer.fill_variables(&vars)?;

// 2) 列表填充：
//    - 默认 Vertical：每个元素占一行，模板行被替换成 N 行，后面的模板行整体下移
//    - 多次调用会追加行（不是覆盖）
//    - 传结构体时字段名用 #[excel_property("...")] 的叶子表头名匹配；也可以传 ExcelRowMap
writer.fill_list(&lines, FillConfig::default())?;           // lines: Vec<Line>
writer.fill_list(&more_lines, FillConfig::default())?;      // 继续追加

// 3) 带前缀的列表 & 水平方向
writer.fill_list_prefixed("list", &items, FillConfig::default())?;
writer.fill_list_prefixed(
    "cols",
    &items,
    FillConfig::default().direction(FillDirection::Horizontal),
)?;

writer.finish()?; // 把修改后的模板写成 xlsx
```

`FillConfig`（对应 Fesod `FillConfig`）：

| 字段 | 默认 | 说明 |
|---|---|---|
| `direction` | `FillDirection::Vertical` | `Vertical` 向下展开为多行（列表标准用法）；`Horizontal` 向右展开为多列（同一个占位符单元格向右生成单元格） |
| `auto_style` | `true` | 生成的数据单元格继承模板占位符单元格的样式（`s` 属性）；设为 `false` 则去掉该单元格样式 |
| `force_new_row` | `false` | 保留用于和 Fesod 对齐；本库始终按正确行号插入/下移，该开关不改变输出 |

行为说明与限制：

- **多行模板块**：如果连续多行都包含同一列表的占位符，这一整块按“每个元素重复一遍整个块”处理（高度 H 的块填充 N 个元素，占 N×H 行，后续行下移 `(N-1)×H` 行）。
- **空列表**：和 Fesod 一样是 no-op（占位符原样保留）。
- **缺失变量**：变量在 `ExcelRowMap` 中不存在时，单元格写成空（`fill_variables` 单占位符单元格会清空值）。
- **类型**：数值、布尔、日期等 `CellValue` 会按原始类型写入；字符串使用 inline string 写入（不新增 `sharedStrings` 条目，模板原有的 `sharedStrings` 不变）。占位符单元格原来的公式 / 批注会被新值覆盖。
- **目标文件**：输出始终是 xlsx（模板必须是 xlsx；与 `.csv` / `.xls` 同时使用会报错）。支持写文件、`Write + Send`、内存 buffer（`finish_to_bytes`）。
- **引用平移**：行下移时，落在下移区间的 `<mergeCell>`、`conditionalFormatting` / `dataValidation` 的 `sqref`、`hyperlink` / `autoFilter` 的 `ref`，以及 `<f>` 公式中指向被下移行的 A1 引用会按相同偏移平移（保留 `$` 绝对引用；跳过字符串字面量、带引号的 sheet 名与函数名）。生成行里的公式按模板原样复制，需要逐行变化时请在模板公式中自行处理或填充为值。
- **只改写目标 sheet**：按 `WriteSheet`（默认第一个 sheet，可用 `write_sheet` 的 `sheet_no` / `sheet_name` 选择）；模板中其它 zip 部件按原字节复制。
- 模板必须使用标准默认命名空间（`<worksheet xmlns="...spreadsheetml...">`、`<sheetData>`），即 Excel / WPS / 本库 / POI 生成的常规 xlsx。

### 7. Sheet 选项（自动筛选、条件格式、数据验证）

`WriteSheet` 上提供声明式配置，对应 Fesod 的 `WriteHandler` 使用场景；配置在 sheet 开始写表头/数据之前应用，因此在 streaming 模式下也可用：

```rust
use excel_document::{
    ComparisonOperator, ConditionalFormatRule, ConditionalFormatSpec, DataValidationRuleSpec,
    DataValidationSpec, ExcelStyle, TextOperator,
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
        DataValidationSpec::new("D2:D100", DataValidationRuleSpec::list(["启用", "停用"]))
            .input_title("状态")
            .input_message("请选择启用或停用")
            .error_title("状态无效")
            .error_message("只能填写 启用/停用"),
    );

writer.write_data(&rows, sheet)?;
```

- **条件格式规则**：`CellValue`（`ComparisonOperator`，`Between` / `NotBetween` 需给 `second`）、`Formula("=LEN(C2)>3")`、`Text`（`Contains` / `NotContains` / `BeginsWith` / `EndsWith`）、`Duplicate { unique }`；可选 `.stop_if_true(true)`。
- **数据验证规则**：`list([...])`、`ListFormula("=$A$1:$A$5")`、`Whole` / `Decimal` / `TextLength`（配合比较操作符）、`Custom("=...")`、`Any`；可链式设置 `.error_style(DataValidationErrorStyle::Warning)`、`.error_title`、`.error_message`、`.input_title`、`.input_message`、`.ignore_blank`、`.show_dropdown`、`.show_error_message`。
- 范围写显式 A1 区域（`"A1"` 或 `"A1:D100"`，可带 `$`）；非法范围或缺少上下界返回 `ExcelError::GenerateError`。
- `.xls` 与 `.csv` 输出不支持这些选项，会返回 `ExcelError::Unsupported`。

### 8. CSV 编码与格式

`charset(...)` 与 `csv_format(CsvFormat)` 在 `ExcelReaderBuilder` 和 `ExcelWriterBuilder` 上都可用：

```rust
let format = CsvFormat::default()
    .delimiter(b';')
    .quote(b'"')
    .quote_style(CsvQuoteStyle::All)
    .record_separator("\r\n")
    .with_bom(true);

// 写出 GBK 编码、带 BOM、分号分隔的 CSV
let mut writer = ExcelDocument::write_with_path("out.csv")?
    .charset("GBK")
    .csv_format(format.clone())
    .build()?;
writer.write_data(&rows, WriteSheet::default())?;
writer.finish()?;

// 按同样的编码/格式读回
let rows: Vec<Row> = ExcelReaderBuilder::<Row>::new()
    .path("out.csv")
    .charset("GBK")
    .csv_format(format)
    .sheet()?
    .do_read()?;
```

- 编码名使用 `encoding_rs` 标签（`gbk`、`gb18030`、`big5`、`shift_jis`、`euc-kr`、`windows-1252`、`utf-8` 等）。读取额外支持 `utf-16le` / `utf-16be`；写入不支持的编码（UTF-16）会返回 `ExcelError::GenerateError`。
- 默认 UTF-8（不做转码）；`with_bom` 写出 UTF-8 BOM，读取时会自动跳过开头的 UTF-8 BOM。
- `CsvFormat` 字段：`delimiter`、`quote`、`escape`（会关闭双引号转义）、`record_separator`（写出默认 `"\n"`，支持 `"\r\n"`、`"\r"`）、`quote_style`（`CsvQuoteStyle::Necessary` / `All` / `NonNumeric` / `None`）、`with_bom`。
- 读取时默认自动识别 LF / CRLF / CR 换行，显式设置 `record_separator("\r")` 时只按 CR 切分；非法格式配置返回 `ExcelError::GenerateError`。

### 9. `.xls` 写出（BIFF8）

通过 `.xls` 扩展名或 `.excel_type(ExcelType::Xls)` 选择：

```rust
ExcelDocument::write_with_path("out.xls")?
    .sheet_with_name("数据")?
    .do_write(&rows)?;

let mut writer = ExcelDocument::write()
    .excel_type(ExcelType::Xls)
    .build()?;
writer.write_data(&rows, WriteSheet::default())?;
let bytes = writer.finish_to_bytes()?; // 标准 BIFF8/OLE2 字节
```

`.xls` 支持：各类单元格值（字符串、数字、布尔、日期、带缓存值的公式）、多 sheet、结构体与动态行、字体、填充、边框、对齐、换行、数字格式、列宽、行高、冻结窗格、绝对合并与循环合并。后端为 `easyexcel-model` + `easyexcel-xls`（BIFF8），整表模型保存在内存中，在 `finish` 时一次序列化。

写出 `.xls` 需要可选 feature `xls`（`features = ["xls"]`）；未启用时 `.xls` 输出返回 `ExcelError::Unsupported`。读取 `.xls` 不需要该 feature。

限制：不支持 streaming（`streaming(true)` 会报错）；不支持模板填充；批注/图片/超链接返回 `ExcelError::Unsupported`；自动筛选/条件格式/数据验证仅支持 xlsx；BIFF8 不具备的样式（旋转、缩小字体填充）会被忽略。

## 读取

### 1. 流式监听（listener）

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
    .sheet_by_name("用户")?
    .do_read_with_listener()?;
```

- `invoke`：每读出一行调用一次；返回 `Err` 会中止读取
- `do_after_all_analysed`：所有 sheet 读完后调用一次
- `on_error`：读取失败时调用，默认返回原错误；返回 `Ok(())` 视为已处理
- `AnalysisContext` 提供当前 `sheet_index()`、`sheet_name()`、`row_index()`（0-based 绝对行号）

### 2. 同步收集为 `Vec<T>`

```rust
use excel_document::ExcelReaderBuilder;

let users: Vec<User> = ExcelReaderBuilder::<User>::new()
    .path("users.xlsx")
    .sheet()
    .unwrap()
    .do_read()
    .unwrap();
```

也可以直接不加类型读取为动态行 `ExcelRowMap`：

```rust
let rows: Vec<ExcelRowMap> = ExcelDocument::read_with_path("users.xlsx")?
    .sheet()?
    .do_read()?;
```

### 3. 读取选项

```rust
let rows: Vec<User> = ExcelReaderBuilder::<User>::new()
    .path("users.xlsx")
    .head_row_number(2)      // 表头占几行（默认取类型注解的表头深度，没有则 1；0 表示无表头）
    .start_row(100)          // 跳过前 100 行数据（0-based 偏移）
    .num_rows(100)           // 从 start_row 开始最多读多少行数据
    .ignore_empty_row(true)  // 跳过全空行（默认 true）
    .sheet_by_number(0)      // 按序号选 sheet
    .do_read()?;
```

Builder 上还可以：

- `.sheet()`：第一个 sheet
- `.sheet_by_name("名字")` / `.sheet_by_number(0)` / `.sheet_with_details(Some(no), Some(name))`
- `.start_row(n)` / `.num_rows(m)`：行范围读取（数据行偏移 + 数量，也可以设在 sheet builder 上）
- `.excel_type(ExcelType::Xlsx)`：手动指定格式（默认按文件头魔数自动识别）
- `.path(P)` / `.file(File)` / `.seekable(R: Read + Seek)`：以可寻址方式流式读取，**不会把整个文件读入内存**
- `.bytes(Vec<u8>)` / `.reader(R: Read)`：从内存字节或普通流读取（普通流不可回退，会被整体缓冲进内存后再解析）
- `.register_read_listener(listener)`：注册 listener（由 `do_read_with_listener` 消费）
- `.do_read_all()`：读取全部 sheet 并收集为 `Vec<T>`；`.do_read_all_with_listener()`：对全部 sheet 逐行回调已注册的 listener
- `ExcelReader::read(&mut self, Vec<ReadSheet<T>>)` / `read_all()`：更底层的多 sheet 读取

> 大文件（尤其是 Web 上传）请优先使用 `.path(...)`、`.file(...)` 或 `.seekable(...)`；非 seek 的 `.reader(...)` 会先把整个输入流读进 `Vec<u8>`，大文件可能 OOM。

```rust
use excel_document::{ExcelReaderBuilder, ReadSheet};

// 一次读取多个 sheet
let sheets = vec![
    ReadSheet::with_sheet_no_and_sheet_name(0, "A"),
    ReadSheet::with_sheet_no_and_sheet_name(1, "B"),
];
let mut reader = ExcelReaderBuilder::<User>::new().path("multi.xlsx").build()?;
reader.collect_results(true);
reader.read(sheets)?;
let all = reader.take_results();
```

## 注解说明

属性设计对齐 Fesod 注解风格，不使用 `serde`：

| Java Fesod 注解 | excel-document 属性 |
|---|---|
| `@ExcelProperty("姓名")` | `#[excel_property("姓名")]` |
| `@ExcelProperty(value = {"基本信息", "姓名"}, index = 0, order = 1, format = "0.00")` | `#[excel_property(value = ["基本信息", "姓名"], index = 0, order = 1, format = "0.00")]` |
| `@ExcelProperty(index = 0)` | `#[excel_property(index = 0)]`（表头默认取字段名） |
| `@ExcelIgnore` | `#[excel_ignore]` |
| `@ColumnWidth(20)` | `#[column_width(20)]`（结构体默认宽度 / 字段覆盖） |
| `@HeadRowHeight(22)` | `#[head_row_height(22)]`（结构体） |
| `@ContentRowHeight(18)` | `#[content_row_height(18)]`（结构体） |
| `@DateTimeFormat("yyyy-MM-dd")` | `#[date_time_format("yyyy-MM-dd")]`（字段） |
| `@NumberFormat("0.00")` | `#[number_format("0.00")]`（字段） |
| `@ExcelProperty(converter = MyConverter)` | `#[excel_property("金额", converter = MoneyConverter)]` |
| `@HeadStyle` / `@HeadFontStyle` | `#[head_style(font = "Arial", font_size = 12, bold, font_color = "#FFFFFF", background = "#4472C4", border = "thin", border_color = "#000000", align = "center", vertical = "center", wrap)]`（结构体或字段）；`#[head_font_style(...)]` / `#[content_font_style(...)]` 为字体别名，合并进同一样式 |
| `@ContentStyle` / `@ContentFontStyle` | `#[content_style(font = "Calibri", italic, border_left = "thin", ...)]`（结构体或字段） |
| `@FreezePane(rowSplit = 1, colSplit = 0)` | `#[freeze_pane(row = 1, col = 0)]` |
| `@OnceAbsoluteMerge(firstRowIndex = 0, lastRowIndex = 0, firstColumnIndex = 0, lastColumnIndex = 1)` | `#[once_absolute_merge(first_row = 0, last_row = 0, first_col = 0, last_col = 1)]` |
| `@ContentLoopMerge(eachRow = 2, columnExtend = 0)` | `#[content_loop_merge(each_row = 2, column_extend = 0)]`（字段上） |

### `#[excel_property]`

```rust
#[derive(ExcelRow)]
struct Row {
    // 位置形式：单个表头名
    #[excel_property("姓名")]
    name: String,

    // 多级表头：写入时占两行表头（"基本信息" / "姓名"），读取时该类型表头深度自动为 2
    #[excel_property(value = ["基本信息", "年龄"])]
    age: i64,

    // 命名参数
    #[excel_property(value = "固定第 0 列", index = 0)]
    fixed: String,

    // order 越小越靠前；未指定 index 的列按 (order, 声明顺序) 从左到右填充空位
    #[excel_property("排最前", order = 0)]
    first: String,
}
```

- **默认导出所有字段**：没有 `#[excel_property]` 的字段也会导出，表头名取 Rust 字段名（如 `remark`）。
- **`index`**：显式列下标（0-based）。显式列先占位，其余列按 `order` 稳定排序后依次填入剩余位置；重复 `index` 会报错。
- **`order`**：排序权重，默认 `i32::MAX`，相同值保持字段声明顺序。
- **`value`**：表头名或表头链；为空时回退为字段名。
- **`format`**：等价于字段级 `format = "..."`，写入数字类型单元格时作为数字格式传给 `rust_xlsxwriter`（`#[number_format]` / `#[date_time_format]` 也会合并到这里）。
- **`#[excel_ignore]`**：字段不写出；读取时用 `Default::default()` 填充。
- **`#[column_width(20)]`**：写在结构体上作为所有列默认宽度，写在字段上覆盖该列宽度。
- **`#[head_row_height(..)]` / `#[content_row_height(..)]`**：表头行 / 数据行行高（磅）。
- **`#[head_style(...)]` / `#[content_style(...)]`**：表头 / 数据单元格样式，可写在结构体（作用于所有列）或字段上（覆盖该列；字段属性优先，未设置属性沿用结构体级样式）。`#[head_font_style(...)]` / `#[content_font_style(...)]` 为别名（例如 `#[content_font_style(italic)]`）。支持 `font`、`font_size`、`bold`、`italic`、`underline`、`font_color`、`background`、`border` / `border_left` / `border_right` / `border_top` / `border_bottom`、`border_color`、`align`（`left`/`center`/`right`/`fill`/`justify`/`distributed`）、`vertical`（`top`/`center`/`bottom`/`justify`/`distributed`）、`wrap`、`shrink`、`rotation`、`num_format`。颜色可写 `#RRGGBB`、`RRGGBB` 或 `black`/`white`/`red`/`green`/`blue`/`yellow`/`orange`/`gray`；边框写 `thin`/`medium`/`dashed`/`dotted`/`double`/`thick`/`hair`/`none` 等。
- **`#[freeze_pane(row = 1, col = 0)]`**：冻结窗格（冻结前 `row` 行、前 `col` 列）。
- **`#[once_absolute_merge(first_row = .., last_row = .., first_col = .., last_col = ..)]`**：整个 sheet 只合并一次的区域（在表头/数据写入前合并，表头与数据仍写入左上角单元格）。
- **`#[content_loop_merge(each_row = n, column_extend = m)]`**：字段级注解，每 `n` 行把该单元格纵向合并为一块，`column_extend` 还可向右扩展 `m` 列（合并区域只有左上角单元格保留值，被覆盖的单元格不再写出值）。

### 富单元格 `WriteCellData<T>`

对应 Fesod 的 `WriteCellData` / `CommentData` / `HyperlinkData` / `FormulaData` / `ImageData`，字段类型写成 `WriteCellData<T>` 后可以给单元格附加内容：

```rust
#[derive(ExcelRow)]
struct RichRow {
    #[excel_property("名称")]
    name: WriteCellData<String>,          // .set_note("批注") 批注
    #[excel_property("合计")]
    total: WriteCellData<f64>,            // .set_formula("=1+2") 公式
    #[excel_property("链接")]
    link: WriteCellData<String>,          // .set_hyperlink("https://example.com/") 超链接
    #[excel_property("图片")]
    picture: WriteCellData<String>,       // .set_image(ImageData::from_bytes(png)) 图片（也可 from_path）
}

WriteCellData::new("张三".to_owned()).set_note("班长")
WriteCellData::new(0.0).set_formula("=1+2")
WriteCellData::new("示例站点".to_owned()).set_hyperlink("https://example.com/")
WriteCellData::empty().set_image(ImageData::from_bytes(png_bytes))
```

- `WriteCellData<T>` 也可以读回：读取时 `value` 为单元格值（公式取缓存结果），`formula` 为公式文本（`Some("=1+2")`）；批注、图片、超链接只写不读。
- 超链接可以用 `HyperlinkData` 指定显示文本；图片支持 `ImageData::from_path` / `from_bytes`，可选 `set_width` / `set_height`。
- 公式写入的是公式文本（`=1+2` / `SUM(A1:A3)`），单元格缓存值写 `WriteCellData` 里携带的 `value`（没有则写 0）。

### 自定义转换器（`converter`）

字段类型不实现 `IntoCellValue`/`FromCellValue` 时，可以用 `#[excel_property("金额", converter = MoneyConverter)]` 指定转换器，转换器实现 `ExcelConverter<T>`：

```rust
struct Money(i64); // 分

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

如果某个类型全局只需要一种转换方式，直接为它实现 `IntoCellValue` + `FromCellValue` 更简单；`converter` 适合同一类型在不同列有不同表现的场景。

### 时间类型

内置了 `chrono` 类型到 Excel 日期序列号的互转（`1900` 日期系统，自动处理 1900-02-29 的闰年 bug）：

| Rust 类型 | 写出 | 默认格式 | 读回 |
|---|---|---|---|
| `NaiveDate` | 日期序列号（数值 + 日期格式） | `yyyy-mm-dd` | `styles.xml` 识别为日期格式后转回日期 |
| `NaiveTime` | 小数部分序列号 | `hh:mm:ss` | 时间格式转回时间 |
| `NaiveDateTime` | 日期 + 时间序列号 | `yyyy-mm-dd hh:mm:ss` | 日期时间格式转回 |
| `DateTime<Utc>` | 同 `NaiveDateTime`（按 UTC 墙钟写入） | `yyyy-mm-dd hh:mm:ss` | 转回 UTC `DateTime` |

- 字段上写了 `#[date_time_format("...")]` 或 `#[number_format("...")]` 时用指定格式写出，读取时按 `styles.xml` 的 `numFmtId` 判断是日期/时间/日期时间。
- 日期单元格读进 `String` 字段时，会按该单元格的日期格式格式化成文本（如 `"2024-01-15"`、`"09:30:15"`）。
- 日期单元格读进 `f64` 等数字字段时得到的是原始序列号；`.xls` 由 `calamine` 提供 `Data::DateTime`，同样转成日期单元格。
- 不带样式信息的普通数值（没有日期格式）仍读作 `Number`，不会误判成日期。

### 字段类型与转换

字段类型通过 `IntoCellValue` / `FromCellValue` 转换，内置实现：

| Rust 类型 | 写出 | 读回 |
|---|---|---|
| `String`、`&str` | 字符串 | 数字/布尔会自动格式化；空单元格 → `""` |
| `i8`/`i16`/`i32`/`i64`/`isize`、`u8`/`u16`/`u32`/`u64`/`usize` | 数字 | 只接受整数；文本会尝试 `parse`（CSV 和文本型数字可用） |
| `f32`/`f64` | 数字 | 数字或可解析的文本 |
| `bool` | 布尔 | 布尔、`0/1` 或 `"true"/"false"` |
| `char` | 字符串 | 未实现 `FromCellValue`（读回用 `String`） |
| `NaiveDate` / `NaiveTime` / `NaiveDateTime` / `DateTime<Utc>` | Excel 日期序列号 + 日期格式 | 从日期样式的单元格转换；文本日期尝试按常见格式解析 |
| `rust_decimal::Decimal` | 数字（经 `f64`，与 `rust_xlsxwriter` 一致） | 数字（按其十进制文本转换）或可解析文本；布尔 → `1`/`0` |
| `WriteCellData<T>` | 值 + 批注 / 超链接 / 图片 / 公式 | 值（公式为缓存值）+ `formula: Option<String>` |
| `Option<T>` | `None` → 空单元格 | 空单元格 → `None`，否则 `Some(T)` |
| `CellValue` | 直接写出 | 保持原始值 |
| `ExcelRowMap` / `Vec<CellValue>` | 动态行 | 动态行 |

超过 `2^53` 的整数会因 Excel 数字是 `f64` 而丢失精度；需要超大整数请前缀 `'` 或使用字符串字段。`Decimal` 写出同样经 `f64`（Excel 数值本身的限制，也是 `rust_xlsxwriter` 的处理方式）；读回的数值来自缓存数字或文本，文本形式保留 Excel 存储的十进制精度。

公式单元格读取后表示为 `CellValue::Formula { formula, value }`：`formula` 统一带前导 `=`，`value` 为 Excel 缓存的结果 `<v>`；`plain()` 与所有 `FromCellValue` 转换都使用缓存值。`ExcelRowMap::formula(header)` / `formula_at(index)` 与 `CellValue::formula()` 可取得公式文本。本库不做公式计算。

## 读取匹配规则

- **结构体行类型**：注解里显式写了 `index` 的列按列位置读；其他列优先按 **叶子表头名** 匹配文件中的列（文件列顺序被打乱也能对应），匹配不到再回退到注解声明的列位置。
- **动态行 `ExcelRowMap`**：使用表头行（多行表头时取最后一行叶子表头）作为列名；读取结果保留全部表头列，空单元格对应 `CellValue::Empty`。
- `head_row_number`：未显式设置时，结构体行类型使用注解算出的一条表头深度（多级表头自动为 2），动态行默认 1；设为 0 表示无表头，列名用 `"0"`、`"1"`… 占位。
- 所选 sheet 不存在或按名字找不到时返回 `ExcelError`。

## 支持的格式

| 格式 | 写 | 读 | 说明 |
|---|---|---|---|
| `.xlsx` | ✅ | ✅ | 写基于 `rust_xlsxwriter`（支持 streaming）；读使用自带的流式 zip + XML 解析器，逐行读取 |
| `.xls` | ✅ | ⚙️ `xls` feature | 写通过可选 feature `xls` 启用 `easyexcel-xls` 输出 BIFF8（内存模型；支持值、样式、列宽、行高、合并、冻结；不支持 streaming/模板/sheet 选项/批注/图片/超链接；未启用 feature 时返回 `ExcelError::Unsupported`）；读通过 `calamine`（会把所选 sheet 读入内存） |
| `.csv` | ✅ | ✅ | 写时逐行流式输出（表头 + 每行记录，支持 `.csv` 扩展名自动识别或 `.excel_type(ExcelType::Csv)`，只支持单个 sheet），支持 `charset` / `CsvFormat`；读时逐条记录流式解析，非空单元格作为文本再由 `FromCellValue` 转成目标类型，同样支持 `charset` / `CsvFormat` |

格式自动识别依据文件魔数（`PK\x03\x04` → xlsx，OLE2 头 → xls，其余按 csv），也可以用 `.excel_type(ExcelType::...)` 强制指定。

各格式读取内存模型：

| 格式 | 输入方式 | 内存占用 |
|---|---|---|
| `.xlsx` | `.path` / `.file` / `.seekable` | 约 = sharedStrings 唯一字符串表 + 单行数据；`.reader` 会额外缓冲整个文件 |
| `.xlsx`（streaming 写出、inline string） | `.path` / `.file` / `.seekable` | 约 = 单行数据（sharedStrings 为空） |
| `.xls` | 任意 | `calamine` 整表载入，仅适合中小文件 |
| `.csv` | 任意 | 流式逐条解析，约 = 单行 |

## 性能与内存实测

`tests/large_file.rs` 是一个默认忽略的基准测试：流式写出 **1,000,000 行 × 3 列**（`id: i64` / `name: String` / `amount: f64`，每行姓名都不同）到文件，再用 `ReadListener` 逐行读回并校验，同时用全局计数分配器统计堆内存峰值，最后与 `calamine` 全量读取同一文件对比：

```bash
cargo test -p next-web-excel-document --release --test large_file -- --ignored --nocapture
```

本机（release）实测结果（读取部分交替跑 5 轮、取最快一轮；耗时随机器波动约 ±10%）：

| 操作 | 耗时 | 吞吐 | 堆峰值增量 | 分配次数 | 说明 |
|---|---|---|---|---|---|
| streaming 写入（文件 17.5MB，默认压缩级别 6） | 2.32 s | 约 43 万行/s | **1.14 MB** | — | `write_data_owned` 分批写入，String 字段移动不克隆 |
| streaming 读取（结构体映射） | 1.68 s | 约 59 万行/s | **0.04 MB** | **1.000 次/行** | `#[derive(ExcelRow)]` 结构体 + listener；仅剩 inline string 本身那 1 次分配 |
| streaming 读取（`ExcelRowMap` 动态行） | 1.68 s | 约 60 万行/s | **0.04 MB** | **1.000 次/行** | 表头共享 + cells 缓冲回收复用，已与结构体路径持平 |
| calamine 全量读取同一文件 | 1.68 s | 约 60 万行/s | **262.9 MB** | — | 整表载入 `Range<Data>` |

实测数据来自开发机，具体数值随机器和压缩率变化。结论：

- **流式读写已具备**：内存不随行数增长（上表 100 万行堆峰值 < 2MB），处理数十万/百万行不会因一次性加载而 OOM
- **读取速度**：约 59 万行/秒，已与 `calamine` 纯全量读取持平，而内存占用相差三个数量级（0.04MB vs 263MB）
- **`ExcelRowMap` 与结构体映射对比**：耗时和分配次数都已持平（动态行每行只分配字符串本身，cells 缓冲在回调结束后被回收复用）
- 若输入是 Excel 保存的、带 `sharedStrings.xml` 的文件，读取时额外占用「唯一字符串表」内存，吞吐略受字符串克隆影响；用本库 streaming 模式写出的 inline string 文件不受此影响

### 读取热路径做了哪些减分配优化

- **属性值零分配借用**：`<row r="..">` / `<c r=".." t="..">` 的属性值直接从事件缓冲借 `&str` 解析（仅含实体或需空白规范化时才回退到拷贝），并关闭 quick-xml 的重复属性检查（它每次 `attributes()` 会分配一个 `Vec`）
- **单元格属性单次扫描**：`r` 和 `t` 两个属性在一次遍历里取出，每个 `<c>` 只解析一遍属性
- **inline 字符串一步成串**：字符串单元格的文本直接构建为目标 `String`（一次分配、一次拷贝），不再先写进复用缓冲再复制
- **字符串所有权移动**：`#[derive(ExcelRow)]` 生成的 `from_excel_row_parts` 用 `FromCellValue::from_cell_value_owned` 把 `CellValue::String` 的缓冲区**移进**结构体字段，不再 clone；被取空的 cells 缓冲还给读取器复用；动态行（`ExcelRowMap`/`Vec<CellValue>`）通过 `ExcelRow::recycle_cells` 把 cells 缓冲还回来，下一行复用
- **表头共享**：`ExcelRowData::headers` 用 `Arc<Vec<String>>`，动态行的表头在整张 sheet 的所有行之间共享，不再逐行克隆
- **行缓冲复用**：CSV/XML/xls 的原始行、单元格文本缓冲、目标行 cells 都跨行复用，数字列不产生任何分配
- **写入侧**：列布局（位置映射、`Format`）按行类型解析一次；`write_data_owned` + `into_cell_value_owned` 让 `String` 字段直接移入单元格；写出的单元格值同样按所有权移动进 `rust_xlsxwriter`；新增 `compression_level(1..=9)` 可在写速度与文件体积之间取舍（见下）

### 20 列 × 1 万 / 10 万行（对齐 Fesod JMH 基准口径）

`tests/benchmark_20col.rs` 复刻了 Apache Fesod `fesod-benchmark` 的 20 列 `BenchmarkData` 形状（9 个字符串、7 个数值、1 个布尔、2 个日期字符串、1 个保留两位小数的金额，固定 seed 42、日期锚点 2024-01-01），统计平均 ms/op、每次操作分配的字节数（对应 JMH `-prof gc` 的 `gc.alloc.rate.norm`）与堆峰值增量：

```bash
cargo test -p next-web-excel-document --release --test benchmark_20col -- --ignored --nocapture
```

本机（AMD Ryzen 9 7945HX / Windows / release）实测（同机多次运行耗时波动约 ±8%，取代表值）：

| 规模 | 操作 | 平均耗时 | 吞吐 | 分配量 | 堆峰值增量 | 文件大小 |
|---|---|---|---|---|---|---|
| 1 万行 × 20 列 | 写 XLSX（默认压缩级别 6） | 166 ms/op | 6.0 万行/s | **39.8 MB/op** | 0.16 MB | 2.2 MB |
| 1 万行 × 20 列 | 写 XLSX（`compression_level(1)`） | **97 ms/op** | 10.3 万行/s | 39.8 MB/op | 0.16 MB | 3.2 MB |
| 1 万行 × 20 列 | 读 XLSX | 121 ms/op（112–123） | 8.3–8.9 万行/s | **1.8 MB/op** | 0.04 MB | 2.2 MB |
| 10 万行 × 20 列 | 写 XLSX（默认压缩级别 6） | 1677 ms/op | 6.0 万行/s | **396.6 MB/op** | 0.16 MB | 21.8 MB |
| 10 万行 × 20 列 | 写 XLSX（`compression_level(1)`） | **1001 ms/op** | 10.0 万行/s | 396.6 MB/op | 0.16 MB | 32.3 MB |
| 10 万行 × 20 列 | 读 XLSX | 1152–1196 ms/op | 8.4–8.7 万行/s | **17.7 MB/op** | 0.04 MB | 21.8 MB |

与 Fesod 公开数据的对照（Fesod 公开值只找到 1 万行场景：Apple M1 / Corretto JDK 23 / 单 fork，来自 PR #1208、#1209 的本地 JMH 结果；100K 官方未公布实测值）：

| 指标（1 万行 × 20 列 XLSX） | 本库 | Fesod（公开值） | 差距 |
|---|---|---|---|
| 写耗时（默认压缩级别 6） | 166 ms/op | 199.2 ms/op | 约快 17% |
| 写耗时（`compression_level(1)`） | 97 ms/op | 199.2 ms/op | 约快 51%（文件大 45%） |
| 写分配量 | 39.8 MB/op | 155.2 MB/op | 约 **1/4**（少 74%） |
| 读耗时 | 121 ms/op（112–123） | 102.5 ms/op | 约慢 10–18% |
| 读分配量 | 1.8 MB/op | 105.5 MB/op | 约 **1/59**（少 98%） |

读说明：

- **分配量差距最悬殊**：Fesod 每行要新建 `BenchmarkData` + 9 个 String + `BigDecimal`/日期对象，1 万行就有 105 MB 分配；本库字符串直接移进结构体字段、行对象无额外堆分配，读 1 万行只分配 1.8 MB（约 180 字节/行，正好是 11 个字符串的内容长度），10 万行 17.7 MB 且线性增长，堆峰值恒定 0.04 MB（与 3 列场景一致，不随行数变化）。写路径每行仍有一次 cells 缓冲和 rust_xlsxwriter 内部的 `Arc<str>` 复制，所以写分配量随规模线性涨到 397 MB，但只有 Fesod 的约 1/4。
- **写入时间的天花板在 rust_xlsxwriter**：同机同数据对照，直接用 `rust_xlsxwriter` 写 1 万行 × 20 列需要约 110 ms / 35.5 MB，本库整条写入链路（含对象映射、列布局）约 116 ms / 40 MB，自身开销约 5% 时间 + 4.6 MB（每行一个 cells Vec）。也就是说想再快只能调压缩级别或换底层写入库。`compression_level(1)` 把 deflate 的耗时降下来后，1 万行写入从 166 ms 降到 97 ms，代价是文件从 2.2 MB 变 3.2 MB；`compression_level(3)` 介于两者之间。
- **读取时间**：本库与 calamine 全量读取同一 3 列文件的速度已持平（1.68 s vs 1.68 s），20 列读慢于 Fesod 公开值约 10–18%，两边机器、口径不同（Fesod 为 1 fork 10K 结果），时间差只作参考。
- **口径差异**：Fesod 的 20 列包含 `BigDecimal`、`LocalDate`、`LocalDateTime`（写为数值 + 日期格式）；本基准生成的数据仍按早期口径把日期列写成 `"yyyy-MM-dd"` / `"yyyy-MM-dd HH:mm:ss"` 字符串、金额用 `f64`（库现已支持 `chrono` 日期类型与日期样式往返，但基准数据未改以保持和已有数字可比），所以本库读的类型转换略轻、写出的日期列是文本。CSV 写出已支持，只是本基准仍只跑 XLSX。
- 10 万行的各项数据本库均为实测；Fesod 的 100K 数值官方未给出（README 已说明不发布基线数据），因此只对比 10K。

## 与 Web 服务器适配

核心目标有三个：**不把整个文件读入内存**、**不阻塞 async 运行时**、**有上限/背压/可提前停止**。
下面以 axum 为例（其它框架同理，只需要 `Write + Send` 的适配即可接入）。

### 1. 上传读取：边收边落盘，再流式解析

不要用 `multipart.bytes()` 或 `extract::Bytes` 一次性收集上传内容；把请求流直接写到临时文件，然后让
`excel-document` 用 `.path()` 流式解析：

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
    #[excel_property("姓名")]
    name: String,
    #[excel_property("年龄")]
    age: i64,
}

async fn import(mut multipart: Multipart) -> Result<String, (StatusCode, String)> {
    // 1) 接收文件：chunk 级别写入临时文件，不经过内存大缓冲
    let mut field = multipart
        .next_field()
        .await
        .map_err(|e| (StatusCode::BAD_REQUEST, e.to_string()))?
        .ok_or((StatusCode::BAD_REQUEST, "missing file".to_owned()))?;

    let path = std::env::temp_dir().join(format!("upload-{}.xlsx", std::process::id()));
    // 生产建议用 tempfile::NamedTempFile / 自建 RAII guard，保证失败或取消时也会清理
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
            // 业务层硬上限（同时配合 DefaultBodyLimit / 网关限制）
            let _ = tokio::fs::remove_file(&path).await;
            return Err((StatusCode::PAYLOAD_TOO_LARGE, "file too large".to_owned()));
        }
        file.write_all(&chunk)
            .await
            .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    }
    file.flush().await.ok();
    drop(file);

    // 2) 解析是同步阻塞操作，必须放到 spawn_blocking，避免卡住 async worker
    let path_for_task = path.clone();
    let result = tokio::task::spawn_blocking(move || -> Result<usize, ExcelError> {
        let rows = ExcelReaderBuilder::<User>::new()
            .path(&path_for_task)   // 流式读取，不加载整表
            .start_row(0)
            .num_rows(10_000)       // 限制最多处理的行数，避免超大文件拖垮服务
            .sheet()?
            .do_read()?;
        Ok(rows.len())
    })
    .await
    .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;

    // 3) 清理临时文件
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

要点：

- **axum 的 `DefaultBodyLimit` 默认只有 2MB**，需要按业务调大（`Router::new().layer(DefaultBodyLimit::max(50 * 1024 * 1024))`），同时在 handler 里流式统计字节数做业务上限；网关/Nginx 也要配 `client_max_body_size`。
- 解析结束后的临时文件**任何分支都要删除**；生产代码用 `tempfile::NamedTempFile` 或带 `Drop` 的 guard，避免客户端断开/出错时残留。
- 临时文件使用随机文件名并放到受控目录；不要直接信任上传文件名。
- 错误映射建议：解析/类型转换错误 → `400`，超过大小限制 → `413`，不支持的格式 → `415`，内部 IO/磁盘错误 → `500`。

### 2. 读取时避免内存溢出

| 措施 | 用法 | 说明 |
|---|---|---|
| 可寻址流式读取 | `.path(p)` / `.file(f)` / `.seekable(r)` | `.xlsx` 用 zip + SAX 逐行解析，只保留 `sharedStrings` + 单行；**不要**用 `.reader(非 seek 流)` 读大文件，它会先整体缓冲进内存 |
| 只映射需要的列 | 为读取单独定义一个字段更少的 `ExcelRow` 结构体 | 静态列映射只复制用到的列；其余列解析时直接丢弃 |
| 范围读取 | `.start_row(n).num_rows(m)` | 跳过前 `n` 行数据、最多读取 `m` 行；`m` 读够立即停止解析 zip/XML |
| 逐行处理 | `ReadListener::invoke` 里写库/校验，不要 `do_read` 收集 `Vec<T>` | `do_read` 会把所有行留在内存里，只适合结果集较小的场景 |
| 提前终止 | listener 的 `invoke` 返回 `Err` | 读取立即结束（可用于配额/取消检查）；`on_error` 可决定是否继续向外抛错 |
| 限制并发 | Semaphore / `tower::limit::ConcurrencyLimitLayer` | 每个解析任务占一个 `spawn_blocking` 线程，并发导入数要有上限 |

补充说明：

- **范围读取的边界**：`start_row` 跳过的是**数据行**（不含表头，0-based）。`.xlsx` 是压缩 XML，无法随机定位到第 `n` 行，所以解析器仍需顺序解压前面的行，但**不会为跳过的行分配映射数据**；到 `start_row + num_rows` 后会立刻停止，不再解压后续 XML。
- **sharedStrings 内存**：Excel 保存的 `.xlsx` 通常把字符串集中放在 `sharedStrings.xml`，解析时这张表会完整读入内存（大小 ≈ 去重后的字符串总量，通常远小于整表单元格数据，但文本唯一值极多的文件仍需注意）。用本库 `streaming(true)` 写出的文件使用 inline string，`sharedStrings` 为空，导出再导入的场景内存基本恒定。
- **`.xls`** 仍然由 `calamine` 整表载入（旧格式限制），只适合中小文件；超大文件建议在前置流程转换成 `.xlsx` 或直接拒绝。
- **`.csv`** 逐条记录流式解析，不会整体载入。

范围读取示例：

```rust
// 只取第 1000~1999 行数据（0-based 数据行偏移），并且只保留需要的列
#[derive(ExcelRow)]
struct UserBrief {
    #[excel_property("姓名")]
    name: String,
    #[excel_property("年龄")]
    age: i64,
}

let rows = ExcelReaderBuilder::<UserBrief>::new()
    .path("big.xlsx")
    .start_row(1000)
    .num_rows(1000)
    .sheet()?
    .do_read()?;
```

### 3. 流式导出到 HTTP 响应

用 `.streaming(true)` 逐行生成 xlsx，写入一个 `Write + Send` 的通道；HTTP 响应端从通道读取字节流。通道**有界**，天然形成背压：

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
        // 有界通道满时会阻塞：客户端读得慢 -> 导出任务自动慢下来（背压）
        self.tx.blocking_send(Ok(chunk)).map_err(|_| {
            // 客户端断开后发送失败，转成 IO 错误让 rust_xlsxwriter 提前结束
            io::Error::new(io::ErrorKind::BrokenPipe, "client disconnected")
        })
    }
}

async fn export() -> Response {
    // 容量 16 个 chunk（每个约 64KB），内存上限约 1MB，不随数据量增长
    let (tx, rx) = mpsc::channel::<Result<Bytes, io::Error>>(16);

    let task = tokio::task::spawn_blocking(move || -> Result<(), excel_document::ExcelError> {
        let mut writer = ExcelDocument::write_with_w(ChannelWriter::new(tx))
            .streaming(true) // 逐行写出，不攒整本工作簿
            .build()?;

        // 大批量数据请分页查询、分批 write_data，不要先 collect 成一个大 Vec
        let mut page = 0;
        loop {
            let batch: Vec<User> = query_page(page); // 你的分页查询
            if batch.is_empty() {
                break;
            }
            writer.write_data(&batch, WriteSheet::default())?;
            page += 1;
        }
        writer.finish()
    });

    // 注意：这里返回响应时还没开始写 body，task 里的错误只能中止连接/记录日志，
    // 需要"参数/权限错误返回 JSON"时请把校验放在 spawn_blocking 之前。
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

要点：

- **背压**：`mpsc::channel(16)` 是有界的。客户端慢/断网时，`blocking_send` 阻塞写出线程，分页查询随之暂停，内存不会无限堆积；如果希望丢弃任务，可以在每批之间用 `try_send` 或 `is_closed()` 检查客户端是否已断开。
- **客户端断开**：接收端 `rx` 被 drop 后，`blocking_send` 返回错误 → `ChannelWriter` 返回 `BrokenPipe` → `rust_xlsxwriter` 返回 `XlsxError::IoError` → 你的分批循环 `?` 直接退出，不会继续查库/生成。
- **并发上限**：每个导出任务会占用一个 `spawn_blocking` 线程直到流结束，请用 `Semaphore` / `ConcurrencyLimitLayer` 限制同时导出的数量（例如 CPU 核数的 1~2 倍），避免占满 tokio 阻塞线程池。
- **响应头**：流式响应没有 `Content-Length`（chunked）。`Content-Disposition` 里中文文件名请用 `filename*=UTF-8''...` 编码。
- **超时/代理**：不要给长耗时导出套很短的请求超时中间件；Nginx 等反向代理建议关闭响应缓冲（如 `X-Accel-Buffering: no`）。
- **文件体积取舍**：streaming 模式用 inline string，重复文本多时文件比 sharedString 模式略大；这是换取常量内存的代价。

### 4. 阻塞调用与 async 运行时

所有 API 都是同步阻塞的（文件 I/O，以及 XML 解析、deflate 压缩等 CPU 工作）。在 async Web handler 中请统一把整个操作放进 `spawn_blocking`：

```rust
let result = tokio::task::spawn_blocking(move || {
    ExcelReaderBuilder::<User>::new()
        .path(&path)
        .sheet()?
        .do_read()
})
.await??;
```

不要直接在 async handler 中同步调用大数据量读写，否则会阻塞同一个 tokio worker 上的其它连接。

### 5. 取消与限制建议

- **导入取消**：`ReadListener::invoke` 中检查取消令牌（如 `CancellationToken` / `AtomicBool`）或配额，超限/取消时返回 `Err(ExcelError::CommonError("cancelled".into()))`，解析立即停止。
- **行数上限**：`.num_rows(n)` 同时是安全边界和性能边界，读够就停止解析。
- **文件大小上限**：入口处限制字节数（见上传示例 + `DefaultBodyLimit` + 网关限制）。
- **错误处理**：区分 `400`（文件损坏/类型不匹配，`Calamine`/`Csv`/`DataConvertError`/`CommonError`）、`413`（过大）、`415`（格式不支持）、`500`（磁盘/内部 IO）；不要把内部错误详情直接暴露给客户端。
- **临时文件**：使用受控目录 + 随机文件名 + RAII 清理；限制磁盘配额；读取完成/失败/超时都需清理。
- **CSV 编码**：`.charset("GBK")` 与 `CsvFormat` 已通过 `encoding_rs` 在流式读取/写出中生效；未知字符集返回 `ExcelError::GenerateError`。

## 错误处理

统一错误类型 `ExcelError`：

| 变体 | 场景 |
|---|---|
| `Io` | 文件/流读写失败 |
| `Xlsx` | `rust_xlsxwriter` 写入失败 |
| `Calamine` | xls/xlsx 解析失败 |
| `Csv` | csv 解析失败 |
| `GenerateError` | builder/writer 用法错误、列下标重复或越界 |
| `CommonError` | sheet 不存在等通用错误 |
| `DataConvertError` | 单元格值无法转换为目标字段类型 |
| `Unsupported` | 不支持的特性（如未启用 `xls` feature 时写 `.xls`） |

## 开发的测试

```bash
# 运行集成测试（默认 48 个用例，启用 `--features xls` 为 50 个）：
# roundtrip 21 + features 8 + template 6 + requirements 13（启用 xls 时 14）+ xls_large 1
cargo test -p next-web-excel-document
cargo test -p next-web-excel-document --features xls

# 百万行性能/内存基准（默认 #[ignore]）
cargo test -p next-web-excel-document --release --test large_file -- --ignored --nocapture

```

## 已知限制 / 后续计划

与 Fesod 之间仍存在的差距：

- **`.xls` 写出**（可选 feature `xls`）：不支持 streaming、模板填充、批注/图片/超链接（带这些附件会返回 `ExcelError::Unsupported`）、sheet 选项，以及 BIFF8 无法表达的样式（旋转、缩小字体填充）；列宽/行高会写入 BIFF8 记录，但测试使用的 `easyexcel-xls` 读取模型不还原这两项。
- **公式计算**：公式单元格读取 `<f>` 文本与缓存值 `<v>`，库内不做重算；写出的公式同样由 Excel 打开后计算。共享公式从属单元格（`<f t="shared" si=".."/>` 且无文本）没有可提供的公式文本。
- **Decimal 精度**：内置 `rust_decimal::Decimal` 转换，但 Excel 数值为 `f64`（与 `rust_xlsxwriter` 的 `rust_decimal` 支持一致），写出会经 `f64` 转换；其它十进制类型需自定义转换器或实现 `IntoCellValue`/`FromCellValue`。
- **CSV**：UTF-16LE/BE 只支持读取、不支持写出；CSV 输出仅支持单个 sheet，记录分隔符只接受 `\n` / `\r\n` / `\r`。
- **模板填充**：合并区域、sheet 选项范围与指向被下移行的公式引用会平移，但生成行内的公式按模板原样复制（不做逐行相对引用转换），跨 sheet 引用也不改写。
- **Sheet 选项**：只覆盖常用声明式能力（不含图标集/数据条/色阶/日期与时间验证，可用 `Custom` 公式代替）；没有 Fesod 那样的 `WriteHandler` 扩展点。
- **`.xls` 样式**：BIFF8 模型支持字体、填充、边框（点划线等映射为虚线）、对齐、换行与数字格式；旋转与缩小字体填充仅 xlsx 支持。
- `.xls` 读取仍由 `calamine` 整表载入；`.xlsx` 解析的 sharedStrings 表需要常驻内存（见上文说明）
- 非 seek 输入流（`.reader(R)`) 不支持常量内存解析；Web 上传请先流式落盘到临时文件再用 `.path`
- streaming 写出限制了 sheet 顺序写入、行号递增与"布局配置先于数据"（库已按此调用），且使用 inline string，重复文本多时文件略大

## 许可协议

与仓库根目录保持一致：MIT OR Apache-2.0。
