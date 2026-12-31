# easy-excel

一个 Rust 的 Excel 读写工具箱，API 风格参考 [Alibaba EasyExcel](https://github.com/alibaba/easyexcel)（链式写法 + 注解式行映射）：

- **写**：基于 [`rust_xlsxwriter`](https://crates.io/crates/rust_xlsxwriter) 输出 `.xlsx`，支持 streaming 逐行写出到任意 `Write + Send`（可直接接 HTTP 响应流）
- **读**：`.xlsx` 使用自带的流式解析器（`zip` + `quick-xml`）逐行读取，不会整表载入内存；`.xls` 通过 [`calamine`](https://crates.io/crates/calamine) 读取；`.csv` 逐条流式读取
- **范围读取**：`start_row` / `num_rows` / `head_row_number` 控制读取区间与表头，超出范围的行不会分配内存
- **行映射**：`#[derive(ExcelRow)]` + EasyExcel 风格属性（`#[excel_property]`、`#[excel_ignore]`、`#[column_width]` ...），不依赖 serde
- **动态行**：不定义结构体时用 `ExcelRowMap` 按表头读写

> 当前版本：`0.1.0`（开发中，接口仍可能调整）

## 目录结构

```
easy-excel/
├── Cargo.toml
├── README.md
├── src/
│   ├── lib.rs        # EasyExcel / EasyExcelFactory 入口与导出
│   ├── enums.rs      # ExcelType（Xls / Xlsx / Csv）
│   ├── error.rs      # ExcelError
│   ├── row.rs        # ExcelRow trait、注解元数据、CellValue、类型转换、ExcelRowMap
│   ├── write/        # 写路径：builder / writer（含 streaming 模式）/ sheet 配置
│   └── read/         # 读路径：builder / 流式 xlsx 解析器 / reader
└── tests/
    ├── roundtrip.rs     # 集成测试（常规功能）
    ├── large_file.rs    # 百万行性能/内存基准（#[ignore]，默认不跑）
    └── benchmark_20col.rs # 20 列 × 1 万/10 万行基准，对齐 Fesod 口径（#[ignore]）
```

宏定义在同级 crate `easy-excel-macro`。

## 快速开始

在 `Cargo.toml` 引入：

```toml
[dependencies]
easy-excel = { path = "../easy-excel", version = "0.1.0" }
```

默认开启 `async` feature：`EasyExcel::write_with_path` / `read_with_path*` 是 `async fn`。
如果不需要 async 版本，关闭默认 feature 即得到同名的同步方法：

```toml
easy-excel = { path = "../easy-excel", version = "0.1.0", default-features = false }
```

> 注意：启用 `async` 只是提供了 `async` 形式的入口，底层读写本身是同步阻塞的（写文件、读文件、解析都在调用线程完成）。在 Web 服务器里请放到 `tokio::task::spawn_blocking` 中执行，详见[与 Web 服务器适配](#与-web-服务器适配)。

## 写入

### 1. 结构体 + 注解

```rust
use easy_excel::{EasyExcel, EasyExcelFactory, ExcelRow};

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

// async 版本（默认 feature）
EasyExcel::write_with_path("users.xlsx")
    .await?
    .sheet_with_name("用户")?
    .do_write(&users)?;
```

同步版本（`default-features = false`）：

```rust
EasyExcel::write_with_path("users.xlsx")?
    .sheet_with_name("用户")?
    .do_write(&users)?;
```

`do_write` 会写入数据并完成保存（`finish`）。`Option::None` 写成空单元格；`#[excel_ignore]` 的字段不参与输出。

### 2. 多个 sheet / 多次追加

```rust
let mut writer = EasyExcel::write_with_path("multi.xlsx").await?.build()?;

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
let mut writer = EasyExcel::write().build()?; // 默认写到内存
writer.write_data(&users, WriteSheet::default())?;
let bytes: Vec<u8> = writer.finish_to_bytes()?;
```

```rust
use std::io::Cursor;

// 任意 Write + Send 目标（Cursor、文件、通道等）
let cursor = Cursor::new(Vec::new());
let mut writer = EasyExcel::write_with_w(cursor).build()?;
writer.write_data(&users, WriteSheet::default())?;
writer.finish()?;
```

### 4. 流式写出（大文件 / HTTP 响应）

开启 `.streaming(true)` 后使用 `rust_xlsxwriter` 的 streaming 模式：每一行数据直接写入目标流，不在内存里攒整本工作簿，也不使用临时文件：

```rust
let mut writer = EasyExcel::write_with_path("big.xlsx")
    .await?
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
use easy_excel::ExcelRowMap;

let mut rows: Vec<ExcelRowMap> = Vec::new();
for i in 0..3 {
    let mut row = ExcelRowMap::new();
    row.insert("编号", i);
    row.insert("姓名", format!("用户{i}"));
    rows.push(row);
}

EasyExcel::write_with_path("dynamic.xlsx").await?
    .sheet()?
    .do_write(&rows)?;
```

`ExcelRowMap` 第一行的 `headers` 决定表头行；也可以使用 `Vec<CellValue>` 按列位置直接写入（无表头）。

## 读取

### 1. 流式监听（listener）

```rust
use easy_excel::{
    AnalysisContext, EasyExcel, EasyExcelFactory, ExcelError, ReadListener,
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

EasyExcel::read_with_path_head_and_listener::<User, _, _>("users.xlsx", UserListener::default())
    .await?
    .sheet_by_name("用户")?
    .do_read()?;
```

- `invoke`：每读出一行调用一次；返回 `Err` 会中止读取
- `do_after_all_analysed`：所有 sheet 读完后调用一次
- `on_error`：读取失败时调用，默认返回原错误；返回 `Ok(())` 视为已处理
- `AnalysisContext` 提供当前 `sheet_index()`、`sheet_name()`、`row_index()`（0-based 绝对行号）

### 2. 同步收集为 `Vec<T>`

```rust
use easy_excel::ExcelReaderBuilder;

let users: Vec<User> = ExcelReaderBuilder::<User>::new()
    .path("users.xlsx")
    .sheet()
    .unwrap()
    .do_read_sync()
    .unwrap();
```

也可以直接不加类型读取为动态行 `ExcelRowMap`：

```rust
let rows: Vec<ExcelRowMap> = EasyExcel::read_with_path("users.xlsx")
    .await?
    .sheet()?
    .do_read_sync()?;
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
    .do_read_sync()?;
```

Builder 上还可以：

- `.sheet()`：第一个 sheet
- `.sheet_by_name("名字")` / `.sheet_by_number(0)` / `.sheet_with_details(Some(no), Some(name))`
- `.start_row(n)` / `.num_rows(m)`：行范围读取（数据行偏移 + 数量，也可以设在 sheet builder 上）
- `.excel_type(ExcelType::Xlsx)`：手动指定格式（默认按文件头魔数自动识别）
- `.path(P)` / `.file(File)` / `.seekable(R: Read + Seek)`：以可寻址方式流式读取，**不会把整个文件读入内存**
- `.bytes(Vec<u8>)` / `.reader(R: Read)`：从内存字节或普通流读取（普通流不可回退，会被整体缓冲进内存后再解析）
- `.register_read_listener(listener)`：注册 listener
- `.do_read_all()` / `.do_read_all_sync()`：读取所有 sheet
- `ExcelReader::read(&mut self, Vec<ReadSheet<T>>)` / `read_all()`：更底层的多 sheet 读取

> 大文件（尤其是 Web 上传）请优先使用 `.path(...)`、`.file(...)` 或 `.seekable(...)`；非 seek 的 `.reader(...)` 会先把整个输入流读进 `Vec<u8>`，大文件可能 OOM。

```rust
use easy_excel::{ExcelReaderBuilder, ReadSheet};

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

属性设计对齐 Java EasyExcel 注解，不使用 `serde`：

| Java EasyExcel | easy-excel |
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

### 字段类型与转换

字段类型通过 `IntoCellValue` / `FromCellValue` 转换，内置实现：

| Rust 类型 | 写出 | 读回 |
|---|---|---|
| `String`、`&str` | 字符串 | 数字/布尔会自动格式化；空单元格 → `""` |
| `i8`/`i16`/`i32`/`i64`/`isize`、`u8`/`u16`/`u32`/`u64`/`usize` | 数字 | 只接受整数；文本会尝试 `parse`（CSV 和文本型数字可用） |
| `f32`/`f64` | 数字 | 数字或可解析的文本 |
| `bool` | 布尔 | 布尔、`0/1` 或 `"true"/"false"` |
| `char` | 字符串 | 未实现 `FromCellValue`（读回用 `String`） |
| `Option<T>` | `None` → 空单元格 | 空单元格 → `None`，否则 `Some(T)` |
| `CellValue` | 直接写出 | 保持原始值 |
| `ExcelRowMap` / `Vec<CellValue>` | 动态行 | 动态行 |

超过 `2^53` 的整数会因 Excel 数字是 `f64` 而丢失精度；需要超大整数请前缀 `'` 或使用字符串字段。

## 读取匹配规则

- **结构体行类型**：注解里显式写了 `index` 的列按列位置读；其他列优先按 **叶子表头名** 匹配文件中的列（文件列顺序被打乱也能对应），匹配不到再回退到注解声明的列位置。
- **动态行 `ExcelRowMap`**：使用表头行（多行表头时取最后一行叶子表头）作为列名；读取结果保留全部表头列，空单元格对应 `CellValue::Empty`。
- `head_row_number`：未显式设置时，结构体行类型使用注解算出的一条表头深度（多级表头自动为 2），动态行默认 1；设为 0 表示无表头，列名用 `"0"`、`"1"`… 占位。
- 所选 sheet 不存在或按名字找不到时返回 `ExcelError`。

## 支持的格式

| 格式 | 写 | 读 | 说明 |
|---|---|---|---|
| `.xlsx` | ✅ | ✅ | 写基于 `rust_xlsxwriter`（支持 streaming）；读使用自带的流式 zip + XML 解析器，逐行读取 |
| `.xls` | ❌ | ✅ | 写入返回 `ExcelError::Unsupported`；读取通过 `calamine`（会把所选 sheet 读入内存） |
| `.csv` | ❌ | ✅ | 读时逐条记录流式解析，非空单元格作为文本再由 `FromCellValue` 转成目标类型 |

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
cargo test -p easy-excel --release --test large_file -- --ignored --nocapture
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
cargo test -p easy-excel --release --test benchmark_20col -- --ignored --nocapture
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
- **口径差异**：Fesod 的 20 列包含 `BigDecimal`、`LocalDate`、`LocalDateTime`（写为数值 + 日期格式）；本库暂不支持日期/十进制类型，对应列用 `f64` 和 `"yyyy-MM-dd"` / `"yyyy-MM-dd HH:mm:ss"` 字符串代替，所以本库读的类型转换略轻、写出的日期列是文本。另外本库不支持写 CSV，Fesod 的 CSV 数据没有对应项。
- 10 万行的各项数据本库均为实测；Fesod 的 100K 数值官方未给出（README 已说明不发布基线数据），因此只对比 10K。

## 与 Web 服务器适配

核心目标有三个：**不把整个文件读入内存**、**不阻塞 async 运行时**、**有上限/背压/可提前停止**。
下面以 axum 为例（其它框架同理，只需要 `Write + Send` 的适配即可接入）。

### 1. 上传读取：边收边落盘，再流式解析

不要用 `multipart.bytes()` 或 `extract::Bytes` 一次性收集上传内容；把请求流直接写到临时文件，然后让
`easy-excel` 用 `.path()` 流式解析：

```rust
use axum::{
    extract::{Multipart, State},
    http::StatusCode,
    Router,
};
use easy_excel::{EasyExcel, ExcelError, ExcelReaderBuilder, ExcelRow};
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
            .do_read_sync()?;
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
| 逐行处理 | `ReadListener::invoke` 里写库/校验，不要 `do_read_sync` 收集 `Vec<T>` | `do_read_sync` 会把所有行留在内存里，只适合结果集较小的场景 |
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
    .do_read_sync()?;
```

### 3. 流式导出到 HTTP 响应

用 `.streaming(true)` 逐行生成 xlsx，写入一个 `Write + Send` 的通道；HTTP 响应端从通道读取字节流。通道**有界**，天然形成背压：

```rust
use axum::{
    body::{Body, Bytes},
    http::{header, StatusCode},
    response::{IntoResponse, Response},
};
use easy_excel::{EasyExcel, EasyExcelFactory, WriteSheet};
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

    let task = tokio::task::spawn_blocking(move || -> Result<(), easy_excel::ExcelError> {
        let mut writer = EasyExcel::write_with_w(ChannelWriter::new(tx))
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

### 4. 同步 API 与 async 运行时

`async` feature 下的 `write_with_path(...).await` / `read_with_path(...).await` 只是入口形式，内部仍是同步阻塞实现（包括写入目标时的 `std::io` 调用）。在 Web handler 中请统一：

```rust
let result = tokio::task::spawn_blocking(move || {
    ExcelReaderBuilder::<User>::new()
        .path(&path)
        .sheet()?
        .do_read_sync()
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
- **CSV 编码**：目前按 UTF-8 读取；其它编码请在上传后转码（`.charset()` 目前仅保留接口，尚未参与解码）。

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
| `Unsupported` | 不支持的特性（如写 xls） |

## 开发的测试

```bash
# 运行集成测试（21 个用例：写→读回、listener、多 sheet、动态行、注解、CSV、流式写出、owned 写入、范围读取等）
cargo test -p easy-excel

# 百万行性能/内存基准（默认 #[ignore]）
cargo test -p easy-excel --release --test large_file -- --ignored --nocapture

# 同步版本（关闭 async feature）编译检查
cargo check -p easy-excel --no-default-features --lib
```

## 已知限制 / 后续计划

尚未实现（后续按需要补）：

- 样式体系：`@HeadStyle` / `@ContentStyle` / `@HeadFontStyle` / `@ContentFontStyle`（字体、边框、填充、对齐等）尚未提供对应属性
- `@ExcelProperty(converter = ...)` 自定义转换器（目前通过实现 `IntoCellValue` / `FromCellValue` 自定义类型）
- 日期时间类型字段（`chrono` 的 `NaiveDate` / `NaiveDateTime` 等）与 Excel 日期序列号互转；目前日期格式会作为数字格式写入，日期字段建议用 `String` 或自行实现转换 trait
- 模板填充（`fill`）、公式、批注、图片、合并单元格、条件格式等
- `.xls` 读取仍由 `calamine` 整表载入；`.xlsx` 解析的 sharedStrings 表需要常驻内存（见上文说明）
- 非 seek 输入流（`.reader(R)`) 不支持常量内存解析；Web 上传请先流式落盘到临时文件再用 `.path`
- 目前 `async` feature 只改变入口函数的形态，读写与解析仍是同步阻塞调用；Web 场景请配合 `spawn_blocking`
- streaming 写出限制了 sheet 顺序写入、行号递增与"布局配置先于数据"（库已按此调用），且使用 inline string，重复文本多时文件略大

## 许可协议

与仓库根目录保持一致：MIT OR Apache-2.0。
