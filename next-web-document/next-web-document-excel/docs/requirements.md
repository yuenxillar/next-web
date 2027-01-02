# excel-document 功能补齐需求清单（对齐 Fesod）

对照 Apache Fesod 源码与官方文档，列出 `next-web-excel-document` 仍缺少的功能项，
按**实现难度从低到高**排序，逐项实现并补充集成测试。

| 顺序 | 编号 | 需求 | Fesod 对应能力 | 难度 | 状态 |
|---|---|---|---|---|---|
| 1 | R1 | `Decimal` 内置转换 | 内置 `BigDecimalStringConverter` / `BigDecimalNumberConverter` / `BigDecimalBooleanConverter` | 低 | ✅ 已完成（使用 `rust_decimal::Decimal`） |
| 2 | R2 | CSV 编码与格式配置 | `charset(Charset)`、`withBom`、`CSVFormat`（delimiter / quote / escape / recordSeparator / quoteMode） | 低-中 | ✅ 已完成 |
| 3 | R3 | 字段级样式覆盖 | `@HeadStyle` / `@ContentStyle` / `@HeadFontStyle` / `@ContentFontStyle` 可标注在字段上 | 中 | ✅ 已完成 |
| 4 | R4 | 读取公式文本 | `CellFormulaTagHandler` 把 `<f>` 存入 `ReadCellData.formulaData`；不计算公式 | 中 | ✅ 已完成 |
| 5 | R5 | 自动筛选 / 条件格式 / 数据验证 | 无内置注解，通过 `WriteHandler` 操作 POI `Sheet` 实现；本库提供精简的声明式配置 | 中-高 | ✅ 已完成 |
| 6 | R6 | 模板填充移动公式引用与合并区域 | `fill` 下移行时通过 POI `Sheet.shiftRows` 迁移合并单元格、更新公式引用 | 高 | ✅ 已完成 |
| 7 | R7 | `.xls` 写出 | `WorkBookUtil` 使用 `HSSFWorkbook` 写 BIFF8 `.xls` | 高 | ✅ 已完成（可选 feature `xls`，默认关闭） |

测试：`tests/requirements.rs`（R1–R7；默认 feature 下 13 个用例，`--features xls` 下 14 个）覆盖以上各项，`tests/xls_large.rs` 另有 1 个 5 万行 `.xls` 回读用例（仅 `--features xls` 编译）。默认集成测试 48 个全部通过，启用 `--features xls` 后 50 个全部通过。

## 逐项说明与验收标准

### R1 Decimal 内置转换

- 使用 `rust_decimal::Decimal`（与 `rust_xlsxwriter` 的 `rust_decimal` feature 一致，不新增额外十进制依赖）。
- `IntoCellValue for Decimal`：写入为数值单元格（经 `f64`，超出 `f64` 精度时与 Excel 本身限制一致）。
- `FromCellValue for Decimal`：数值转 `Decimal`；字符串直接 `parse`；布尔按 `1/0` 处理；空单元格传给 `Option<T>` 时为 `None`。
- 验收：结构体字段写入/读回数值一致（含小数、负数、千分位字符串）；`Option<Decimal>` 空值读回 `None`。

### R2 CSV 编码与格式配置

- 读取：`ExcelReaderBuilder::charset("GBK")` 真正生效（`encoding_rs` 增量解码），支持跳过 UTF-8/UTF-16 BOM；CSV 分隔符、引号、转义符可通过 `CsvFormat` 配置。
- 写入：`ExcelWriterBuilder::charset(...)` + `csv_format(CsvFormat)`；支持 `with_bom`、自定义分隔符/引号/转义/记录分隔符/引号策略。
- 未知字符集返回明确的 `ExcelError::GenerateError`；编码失败的字符按 `encoding_rs` 的 HTML 数字字符引用替换策略处理（与 `encode` 一致）。
- 验收：GBK 写出的 CSV 用 GBK 读回一致；UTF-8 BOM 文件可读写；分号分隔 + 全量加引号可读回。

### R3 字段级样式覆盖

- 字段可标注 `#[head_style(...)]`、`#[content_style(...)]`、`#[head_font_style(...)]`、`#[content_font_style(...)]`（后两者为字体子集别名，合并进对应样式）。
- 字段样式覆盖结构体级同类样式字段（按属性合并，`Some` 覆盖，未设置的沿用结构体级）。
- 写入时表头单元格按列应用各自的表头样式，数据单元格按列应用各自的内容样式与 `format` / `#[number_format]` / `#[date_time_format]`。
- 验收：字段样式覆盖表头颜色/字体，未覆盖字段沿用结构体级样式；内容数字格式与列样式在生成的 `styles.xml` 中生效。

### R4 读取公式文本

- 流式 XLSX 解析器捕获 `<f>` 文本，单元格值变为“公式 + 缓存值”；缓存值仍参与正常类型转换（结构体字段读到缓存值）。
- `CellValue::Formula { formula, value }`，`plain()` 解包到缓存值；`Display` 输出缓存值。
- `ExcelRowMap::formula(header)` / `formula_at(index)` 返回公式文本（含 `=` 前缀统一为不带 `=` 的 OOXML 原文？统一带 `=`，与 `WriteCellData::formula` 一致）。
- `WriteCellData<T>` 读取时回填 `formula`；再次写出时写公式（`rust_xlsxwriter::write_formula`）。
- 验收：读取本库写出的公式单元格，`ExcelRowMap::formula("合计")` 得到公式文本，`value::<f64>()` 得到缓存值；结构体 `WriteCellData<f64>` 字段 `formula` 非空。

### R5 自动筛选 / 条件格式 / 数据验证

- 在 `WriteSheet` 上提供声明式配置（对应 Fesod 的 `WriteHandler` 使用场景）：
  - `autofilter(range)`（显式 A1 区域）
  - `conditional_format(ConditionalFormatSpec)`：单元格值比较、公式、文本包含、重复值（带 `ExcelStyle`）
  - `data_validation(DataValidationSpec)`：列表（字符串数组或公式）、整数/小数/文本长度/日期/时间/自定义公式，支持错误/提示信息、忽略空值、显示下拉
- 配置在 sheet 开始写数据前应用，兼容 streaming 模式。
- 验收：生成的 sheet XML 包含 `<autoFilter>`、`<conditionalFormatting>`、`<dataValidations>`，并可被本库正常回读。

### R6 模板填充移动公式引用与合并区域

- 垂直列表填充导致行下移时：
  - `<mergeCells><mergeCell ref=".."/></mergeCells>` 中落在下移区间的行整体平移（含跨区间边界时只平移被移动的部分）。
  - 公式 `<f>` 中的 A1 引用（含 `$` 绝对引用、范围、跨 sheet 引用）指向被下移行的行号同步加偏移；字符串字面量、带引号的 sheet 名、函数名不误改。
  - `conditionalFormatting` / `dataValidation` 的 `sqref`、`hyperlink` 的 `ref`、`autoFilter` 的 `ref` 同步平移。
- 连续多次 `fill_list` 追加时同样处理。
- 验收：模板列表行下方存在合并单元格与引用下移行的公式，填充 N 条后合并区域与公式行号正确平移，回读公式文本校验。

### R7 `.xls` 写出

- 通过 `.xls` 扩展名或 `ExcelType::Xls` 写出 BIFF8 `.xls`（单元格值、表头、多 sheet、列宽、行高、绝对合并与循环合并、冻结、数字格式与基础样式）。
- 后端基于 `easyexcel-model` + `easyexcel-xls`（可选 feature `xls`，默认关闭），整表模型在内存中构建后一次性序列化；支持文件路径、任意 `Write + Send` 目标与内存 buffer。未启用 feature 时写 `.xls` 返回 `ExcelError::Unsupported`。
- 限制：不支持 streaming；不支持模板填充；批注/图片/超链接不写入；自动筛选/条件格式/数据验证仅 xlsx 支持（传入返回 `ExcelError::Unsupported`）。
- 验收：写出 `.xls` 后可用本库 `.xls` 读取路径读回值、sheet 名与表头；列宽/行高/合并/冻结可在 BIFF8 模型读回中验证（列宽、行高由 writer 写入 `COLINFO`/`ROW` 记录）。
- 大文件回归：`tests/xls_large.rs` 写入 50,000 行（名称列唯一，共享字符串表远超 8224 字节，必须跨 `CONTINUE` 记录分片）再通过本库读取器逐行比对，`easyexcel-xls` 的 SST 分片实现满足 BIFF8 续接规则，calamine 可正常读取。

## 明确不做（不属于 Fesod 内置能力或超出本轮范围）

- 公式计算引擎：Fesod/POI 同样不自动重算，读取提供 `<f>` 文本与缓存值，写出公式由 Excel 打开后计算。
- 密码加密读写、富文本片段级写入、模板 VBA/图表保留：属于后续独立需求。
