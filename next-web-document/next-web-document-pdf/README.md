# next-web-document-pdf

`next-web-document-pdf` 是 `next-web` 生态中的纯 Rust PDF 工具库，提供两大部分能力：

1. **PDF 处理**：合并、拆分、旋转、压缩、加解密（AES-128/AES-256 + 权限位）、页面装配（页面框/重排/叠加/N-up）、真删除脱敏、结构化文本/资源提取、水印、可视签章、增量保存、纯 Rust PKCS#7/PAdES 数字签名、PKCS#12、证书链/CRL/OCSP、PAdES-LTV、PDF→图片、OCR、PDF↔DOCX、AcroForm 填充/展平与 FDF/XFDF。
2. **HTML + CSS → PDF**（`html` feature，默认开启）：类似 `openhtmltopdf` / 浏览器打印的分页排版引擎，**不依赖 JVM、Node、Chromium 或 wkhtmltopdf 等外部运行时**，纯 Rust 完成解析、样式、布局、分页、字体子集化嵌入（含 CFF/OTF）与 PDF 输出。

## 目录结构

```
src/
├── lib.rs                  # 公开导出
├── error/pdf_error.rs      # PdfError
├── core/                   # 共享基础设施
│   ├── operation.rs        # PdfOperation / PdfQuery trait
│   ├── page.rs             # 页面字典、继承属性、MediaBox、内容流解码
│   ├── content.rs          # 资源注册、唯一资源名、ExtGState、内容流追加
│   ├── xobject.rs          # RGB/RGBA 图片、JPEG 直通 XObject
│   └── util.rs             # bytes/保存/单位换算
├── operations/
│   ├── merge.rs / split.rs / rotate.rs / compress.rs
│   ├── encrypt.rs          # AES-128/256、自定义权限
│   ├── decrypt.rs / extract_text.rs
│   ├── pages.rs            # 页面框、重排、overlay/N-up、redact_regions
│   ├── text_layout.rs      # 带坐标/字号/字体/颜色的文本提取（含 Form XObject 递归）
│   ├── resources.rs        # 图片/字体/附件提取与附件写入
│   ├── incremental.rs      # 增量更新（保留原始字节与既有签名）
│   ├── forms.rs            # AcroForm 字段/填充/展平 + FDF/XFDF
│   ├── watermark.rs
│   ├── signature/          # visible.rs / digital.rs / verify.rs
│   ├── pdf_to_images.rs / ocr.rs
│   ├── pdf_to_word.rs
│   ├── word_to_pdf/        # mod.rs + docx_html.rs（DOCX→HTML）；docx/layout/render 为无 html 时的栅格回退
│   └── html_to_pdf.rs
├── html/                   # HTML → PDF 引擎
│   ├── options.rs / geometry.rs
│   ├── css.rs / style.rs   # 级联、继承、@page/@media print、UA 默认样式
│   ├── fonts.rs            # 字体发现/回退 + rustybuzz shaping + unicode-bidi
│   ├── ttf.rs              # TTC 解包、TrueType 子集化、CFF/OTF 提取
│   ├── image_store.rs      # 本地/data URI 图片、JPEG 直通、SVG 光栅化
│   ├── layout.rs           # 块级/行内/inline-block/flex 行/表格 + 分页 + 链接/书签收集
│   └── paint.rs            # 绘制列表 → PDF（CID 字体、ToUnicode、链接注释、Outlines）
├── processor.rs            # PdfProcessor 高层入口
└── operation.rs / util/    # 向后兼容重导出
```

## 快速开始

```rust
use next_web_document_pdf::PdfProcessor;

let pdf = PdfProcessor::load("input.pdf")?
    .rotate_all(90)?
    .compress()?;
pdf.save("output.pdf")?;
```

### HTML → PDF

```rust
use next_web_document_pdf::{HeaderFooter, HtmlToPdfOptions, PdfProcessor};

let options = HtmlToPdfOptions::default()
    .with_footer(HeaderFooter::text("第 {page} 页 / 共 {pages} 页"));

let processor = PdfProcessor::from_html(
    r#"<h1>你好，PDF</h1>
       <p style="color:#1f4e8c">由 <b>HTML + CSS</b> 直接生成。</p>"#,
    options,
)?;
processor.save("hello.pdf")?;
```

示例：`cargo run --example html_to_pdf -- invoice.pdf`。

### DOCX → PDF（走 HTML 排版引擎）

启用 `word-convert`（默认同时启用 `html`）时，`.docx` 先被转换成语义 HTML，再交给内置 HTML/CSS 分页引擎渲染，
因此输出具备**可搜索/可复制的文字、矢量表格边框、嵌入图片、书签与链接**，不再是整页位图。
未启用 `html` feature 时回退到旧的 rusttype 光栅化路径（仅保证向后兼容）。

```rust
use next_web_document_pdf::{PdfProcessor, WordToPdfOptions};

let pdf = PdfProcessor::from_word("report.docx", WordToPdfOptions::default())?;
pdf.save("report.pdf")?;
```

示例：`cargo run --features word-convert --example docx_to_pdf -- report.docx report.pdf`。

DOCX 支持：`styles.xml` 段落/字符样式与继承（Title、Heading 1-6 自动生成书签）、对齐、段前/段后间距、
行距（auto/exact/atLeast）、缩进与悬挂缩进、底纹、`pageBreakBefore`；run 的粗体/斜体/下划线/删除线、
字号、颜色、高亮、字体名映射、上标/下标、制表符、换行/分页符、嵌入图片（`w:drawing` 与 VML `w:pict`）；
`numbering.xml` 的 bullet/decimal/letter/roman 列表；超链接（外部 URL 生成 `/Link` 注释，`#anchor` 外部链接）；
表格（边框/底纹/列宽/`colspan`/`w:tblHeader`→`<thead>` 跨页重复）；`sectPr` 页面尺寸与页边距；
页眉页脚纯文本（`PAGE`/`NUMPAGES` 域映射为 `{page}`/`{pages}`）。

DOCX 限制：`.doc` 不支持；`rowspan`（合并单元格的 `vMerge` 仅保留占位）、嵌套表格降级为单元格文本、
文本框/艺术字、脚注尾注、批注、修订痕迹（删除内容忽略、插入内容按普通文本）、复杂域（仅页码类）、
EMF/WMF/TIFF 图片不支持；页眉页脚按纯文本居中渲染（不做左右分栏）。

## P0 能力清单（已全部实现）

### 1. 图片优化：JPEG 直通 + SVG

- 本地/data URI 的 JPEG 直接以 `/Filter /DCTDecode` 原样写入，不重新编码（`core::xobject::add_jpeg_image`）。
- SVG 通过 `usvg` + `resvg` 光栅化为透明位图后嵌入（`svg` feature，默认开启），支持 data URI、本地 `.svg`、内联 `<svg>` 内容检测。

### 2. 页面框、页面装配与真删除

```rust
use next_web_document_pdf::operations::pages::{PageBoxKind, PdfRect};

let pdf = PdfProcessor::load("in.pdf")?
    .set_page_box(1, PageBoxKind::Crop, PdfRect::new(10.0, 10.0, 400.0, 600.0))?
    .reorder_pages(&[2, 1])?
    .redact_regions(1, &[PdfRect::new(100.0, 700.0, 120.0, 30.0)])?; // 真删除
let sheet = pdf.n_up(2, 2)?;                 // 多页拼版
let stamped = pdf.overlay(&other)?;          // Form XObject 叠加
```

- `page_box` / `set_page_box`：`MediaBox`、`CropBox`、`BleedBox`、`TrimBox`、`ArtBox`（缺省回退 MediaBox）。
- `reorder_pages`、`overlay_page`/`overlay_pages`、`n_up(rows, cols)`（跨文档对象图复制、Form XObject 封装）。
- `redact_regions` / `redact_regions_with_color`：解析内容流并按 CTM/文本矩阵重写，**物理删除**与区域相交的文本、图片/Form 与矢量路径，再绘制不透明遮罩。限制：相交的 Form XObject 整体移除（保守安全）；注释/元数据不处理。

### 3. 链接与书签/大纲

- `<a href="https://...">` / `<a href="#anchor">` 生成 `/Subtype /Link` 注释（URI 或内部 `/Dest`，目标来自元素 `id`）。
- `h1`~`h6`、`data-outline`、`data-outline-level="1..6"` 自动生成嵌套 `/Outlines` 书签（非 ASCII 标题使用 UTF-16BE BOM，Catalog 设置 `/PageMode /UseOutlines`）。

### 4. 结构化文本与资源提取

```rust
let layout = processor.extract_text_layout()?;
for span in layout.spans() {
    println!("{} @({:.1},{:.1}) {:.1}pt {:?} {:?}", span.text, span.x, span.y, span.font_size, span.font_name, span.color);
}
let resources = processor.extract_resources()?; // images / fonts / attachments
```

- 自研内容流解释器：跟踪 `cm/q/Q`、`Tm/Td/TD/T*/TL`、`Tc/Tw/Tz`、`rgb/g/k`，解析 `ToUnicode`（含 bfrange）与 `/W`/`/Widths` 字宽，支持递归 Form XObject。
- `extract_resources()` 返回图片（含 `to_image()` 解码）、字体（`subtype`/`embedded`/子集前缀）、附件；`add_attachment()` 写入 `/Names /EmbeddedFiles`。

### 5. AcroForm 填充/展平与 FDF/XFDF

```rust
let filled = PdfProcessor::load("form.pdf")?
    .fill_form_text(&[("name", "张三"), ("agree", "true"), ("gender", "Female"), ("country", "USA")])?
    .flatten_form()?; // 外观流绘制进页面并移除 AcroForm/Widget

let xfdf = filled.export_xfdf()?;
let fdf = filled.export_fdf()?;
let restored = PdfProcessor::load("form.pdf")?.import_xfdf(&xfdf)?;
```

- 支持文本框、复选框、单选组、下拉/列表；中文文本自动嵌入系统字体子集生成外观流；复选框/单选缺失外观时自动绘制矢量外观。
- `list_fields()` / `form_fields()` 枚举字段名、类型、当前值、选项；FDF/FDF 文本/UTF-16 与 XFDF 双向导入导出。

### 6. 增量保存、纯 Rust 签名体系/PAdES 与加密权限

```rust
use next_web_document_pdf::{
    DssData, PdfProcessor, SignatureVerifyOptions, verify_signatures_with_options,
};
use next_web_document_pdf::operations::signature::{
    DigitalSignOptions, SignatureCredential, SignatureFormat,
};

let pdf = PdfProcessor::load("in.pdf")?
    .add_attachment("a.txt", "a.txt", b"note", None)?;
let updated = pdf.incremental_bytes()?;      // 原始字节逐字节保留，仅追加修订

let encrypted = PdfProcessor::load("in.pdf")?
    .encrypt_with_options(
        PdfEncryptOptions::new("owner", "user")
            .with_algorithm(EncryptionAlgorithm::Aes128)
            .with_permissions(Permissions::PRINTABLE | Permissions::COPYABLE_FOR_ACCESSIBILITY),
    )?;
let opened = PdfProcessor::from_bytes_with_password(&encrypted.to_bytes()?, "user")?;

let signed = PdfProcessor::from_bytes(&std::fs::read("in.pdf")?)?
    .digital_sign(DigitalSignOptions {
        // PEM（证书链 + PKCS#8/PKCS#1/SEC1/加密 PKCS#8）或 PKCS#12
        credential: SignatureCredential::Pem { cert_path, key_path, key_password: None },
        format: SignatureFormat::PadesBaselineLT, // B-B / B-T / B-LT
        tsa_url: Some("https://tsa.example.com".into()), // B-T/LT 时间戳（也支持纯 HTTP 本地 TSA）
        dss: Some(DssData::new().with_crl(crl_der).with_ocsp(ocsp_der)),
        ..Default::default()
    })?
    .into_bytes();

// PAdES-LTA：在 B-LT 基础上追加 RFC 3161 文档时间戳（增量更新）
let stamped = PdfProcessor::from_bytes(&signed)?
    .add_document_timestamp("https://tsa.example.com")?
    .into_bytes();

// 签名验证：默认校验证书签名与 messageDigest；可选信任锚点、CRL/OCSP、在线拉取
let options = SignatureVerifyOptions::default()
    .with_trusted_certs(vec![ca_der])
    .with_revocation();
let reports = verify_signatures_with_options(&stamped, &options)?;
```

- `digital-signature` 完全纯 Rust 实现（`rsa`、`p256`、`x509-parser`、`sha2`/`sha1`/`hmac`/`aes`、`rustls`），**不依赖 openssl CLI**；签名 CMS SignedData 由内置 DER 编码器生成（`signedAttrs` 规范化排序、ESS `signingCertificateV2`）。
- 凭据：`SignatureCredential::Pem`（`CERTIFICATE` 链 + `PRIVATE KEY`(PKCS#8) / `ENCRYPTED PRIVATE KEY`(PBES2) / `RSA PRIVATE KEY`(PKCS#1) / `EC PRIVATE KEY`(SEC1 P-256)，按公钥匹配重排签名证书）、`SignatureCredential::Pkcs12`（纯 Rust 解析 PFX：PBES2 AES-128/192/256-CBC + PBKDF2 + PKCS#12 KDF + HMAC-SHA1/256/384/512 MAC 校验，支持 certBag/keyBag/pkcs8ShroudedKeyBag）。
- 签名算法：RSA PKCS#1 v1.5（SHA-256）与 ECDSA P-256（RFC 6979）；验证同时支持 RSA SHA-1/256/384/512 与 ECDSA P-256/384 签名 OID（P-256 密钥）。
- PAdES：`Pkcs7Detached`（`adbe.pkcs7.detached`）、`PadesBaselineB`（`ETSI.CAdES.detached` + ESS）、`PadesBaselineT`（RFC 3161 签名时间戳，写入 `unsignedAttrs`）、`PadesBaselineLT`（自动/自定义嵌入 `/DSS`：`Certs`/`CRLs`/`OCSPs` + `/VRI`，VRI 键为签名 DER 的 SHA-1 十六进制）；`PdfProcessor::add_dss(DssData)` 可对已有签名增量补齐 LT 数据；`PdfProcessor::add_document_timestamp(url)` 追加 `/Type /DocTimeStamp` + `/SubFilter /ETSI.RFC3161` 实现 LTA（需可用 TSA）。
- 验证：`verify_signatures()` / `verify_signatures_with_options()` 返回 `SignatureInfo`：CMS 签名是否有效、`messageDigest` 是否匹配、签名者主题/颁发者/序列号、摘要与签名算法、证书链（`certificate_chain`）、`chain_trusted`、`chain_error`、`revocation`（`NotChecked/Good/Revoked{date,reason}/Unknown`）、`timestamp`（`TimestampInfo`：时间、TSA 主题、imprint 校验）、`pades_level`（`none`/`B-B`/`B-T`/`B-LT`/`B-LTA`/`DocTimeStamp/LTA`）与 `has_dss`。
- 证书链：基于 `x509-parser` 校验证书签名/有效期/basicConstraints，按颁发者 DN+签名构建链并可锚定到 `trusted_certs`；CRL 验证签名、更新周期与吊销序列号/原因；OCSP 支持 BasicOCSPResponse 验签（响应者证书或颁发者）、CertID（哈希算法/issuerNameHash/issuerKeyHash/serial）匹配与 `good/revoked/unknown` 状态解析；可读取文档 `/DSS` 内嵌的证书/CRL/OCSP 作为离线验证材料；`online=true` 时按 CRLDP/AIA URL 通过 HTTP(S) 拉取 CRL/OCSP（OCSP 请求由内置 DER 生成）。
- 已知边界：PKCS#12 旧式 PBES1（3DES/RC2）与 scrypt KDF 返回明确错误（请用 AES/PBES2 重新导出）；ECDSA 仅 P-256（P-384 密钥/签名不支持）；在线拉取未做代理/重定向/OCSP 响应缓存；OCSP 吊销原因未解析；不校验证书 KeyUsage/策略链。
- `PdfEncryptOptions`：AES-128(V4)/AES-256(V5)、自定义 `Permissions`、元数据加密开关、自动补齐 trailer `/ID`；`load_with_password` / `from_bytes_with_password` 支持口令打开。

### 7. 字体 shaping 与 CFF/OTF 支持

- `rustybuzz` 整形：GPOS kerning、GSUB 连字与复杂脚本；`unicode-bidi` 对 RTL/双向文本做视觉分块重排；字形保留 cluster 原文，ToUnicode 支持多字符映射（如 `fi` 连字仍可检索）。
- CFF/OTF（`OTTO`）字体以完整 OpenType 程序嵌入 `FontFile3 /Subtype /OpenType` + `CIDFontType0`（当前不做 CFF 子集化，按完整 face 嵌入）；TrueType/TTC 仍走子集化嵌入。

## openhtmltopdf 对比与 HTML 支持范围

| 阶段 | openhtmltopdf | 本实现 |
| --- | --- | --- |
| HTML 解析 | jsoup | `html5ever`（`scraper`） |
| CSS | CSSParser | 自研层叠 + `cssparser` 选择器匹配 |
| 盒子/分页 | 自研盒模型 | 自研块级 / 行内 / inline-block / flex（换行/对齐/间距）/ 表格（colspan+rowspan+colgroup）/ 分页与 `break-inside` |
| PDF 输出 | PDFBox | `lopdf` |
| 字体 | PDFBox 子集 + 复杂脚本 | TrueType 子集 / CFF 完整嵌入 + rustybuzz shaping + bidi |

- **页面**：`@page { size; margin }`、`@page :first/:left/:right` 选择器、**margin boxes**（`@top-left/center/right`、`@bottom-left/center/right`，`content` 支持字符串拼接、`counter(page)`、`counter(pages)`、`font-size`/`color`/`text-align`）、A3/A4/A5/Letter/Legal/自定义、横竖方向、页眉页脚 `{page}/{pages}/{title}`。
- **盒模型**：`display: block/inline/inline-block/list-item/table*/flex/none`；`width/height/max-width/margin/padding/border`（实线/虚线/点线）、`box-sizing`、百分比/px/pt/em/rem/cm/mm/in、自动 margin 居中。
- **分页控制**：`page-break-before/after: always`、**`break-inside: avoid`**（不可拆块整体移页；空白测量+回滚）、**`orphans`/`widows`**（段落孤行/寡行控制，默认 2）、表格行整行不拆、`thead` 跨页重复。
- **生成内容与变量**：`::before` / `::after`（`content` 字符串拼接、转义、`open-quote`/`close-quote`，可设颜色/字号/字重等任意属性并与正文同行）、CSS 自定义属性 `--name` + `var(--name, fallback)`（级联/继承，可用于普通属性与伪元素 `content`）、`calc()`（`+ -` 与括号，支持 `%` 与 px/pt/em/rem 等混合，用于 width/height/margin/padding/inset/font-size）。
- **排版**：`font` 简写、`line-height`、`color`、`background`（颜色 + `url()` 背景图 + `repeat/-x/-y/no-repeat` + `size: cover/contain/auto/长度/百分比` + `position`）、`text-align`（含 justify 空格拉伸）、`text-indent`、`text-decoration`、`text-transform`、`white-space`（normal/nowrap/pre/pre-wrap/pre-line）。
- **Flex**：`display: flex` 行布局、`flex-wrap: wrap` 换行、`justify-content`（flex-start/center/flex-end/space-between/space-around/space-evenly）、`align-items`（stretch/flex-start/center/flex-end）、`gap`/`row-gap`/`column-gap`。
- **表格**：`thead/tbody/tfoot/tr/td/th`、`colspan`、**`rowspan`**、**`colgroup/col`**（列宽声明）、边框/背景/内边距/垂直对齐、跨页重复 `thead`、行与跨行组不拆分、按行组自动分页。
- **图片**：PNG/JPEG/GIF/WebP/SVG，本地路径/`file://`/data URI，`width/height/max-width`，带 alpha 生成 SMask；`background-image` 以 `ClippedImage`（PDF 裁剪路径 `W n`）平铺绘制。
- **字体**：Windows/macOS/Linux 常用字体自动发现与中文别名、`default_font`/`font_paths`、缺字回退、CJK 换行、仅嵌入用到的 TrueType 字形子集、**`@font-face`**（本地字体文件按 CSS family 注册别名）。
- **定位与视觉渲染**：`border-radius`（四角圆角贝塞尔路径，块级背景与统一四边边框、表格单元格背景）、`opacity`（生成组 ExtGState `ca/CA`，rgba 颜色透明同理）、`transform`（`translate/translateX/Y`、`scale/scaleX/Y`、`rotate`、`skew/skewX/Y`、`matrix`，按 `transform-origin` 组合并在 PDF 中用 `cm` 矩阵输出）、`linear-gradient()`（角度/`to <side>`，轴向 Shading Type 2）、`radial-gradient()`（圆心/百分比，径向 Shading Type 3）、`box-shadow`（偏移/扩展/多层透明度近似模糊）、`text-shadow`（阴影先行绘制，支持偏移与模糊近似）、内联 `<svg>`（经 `usvg` 解析为原生 PDF 矢量路径 `m/l/c/h + f/S`，不栅格化为图片）。
- **浮动**：`float: left/right`（块级元素与 `<img>`，`width: auto` 时 shrink-to-fit，同侧多个 float 并排堆叠）、`clear: left/right/both`（单侧或两侧下移）、后续块与行内内容按剩余横向跨度避让（块/段落级避让，非逐行文字绕排）。
- **定位**：`position: relative`（`top/right/bottom/left` 视觉偏移，不改变文档流占位、同时平移背景/文字/图片/链接注释）、`position: absolute`（脱离文档流，相对最近的 positioned 祖先或页面内容区，支持 `top/left/right/bottom` 单边或双边拉伸宽度/高度、`width/height` 指定、否则 shrink-to-fit/测量内容高度）、`position: fixed`（按页面内容区定位，不跨页重复）。

**仍不支持（安全忽略）**：`position: sticky`、`z-index`（层叠顺序即文档顺序）、`grid`、页眉页脚 HTML 片段、Tagged PDF/PDF-UA。
补充限制：伪元素只在块级流中生效（表格单元格内不显示），`content` 不支持 `attr()`/`counter()`；`calc()` 不支持 `*` `/`；变量替换不参与 `@page`/`@font-face` 内部值。
`position` 的 `top/left/...` 百分比按包含块宽度近似（含纵向）；`float` 不自动清除（父块结束后仍影响后续直到 `clear` 或换页）；`<img>` 仅支持 `float` 不支持 `position:absolute`。
渲染效果边界：`opacity`/`transform` 作用于块级盒子（行内/表格单元格不包裹）；`box-shadow: inset` 忽略，模糊用多层半透明近似；渐变不渲染 stop 透明度、`repeating-*` 按普通渐变处理；`border-radius` 百分比按 `min(width,height)` 近似；内联 SVG 仅渲染纯色填充/描边路径（渐变、pattern、`<text>`、`<image>` 跳过），且需要默认 `svg` feature；`transform` 不附带平移链接注释。

## Feature 一览

| feature | 默认 | 说明 |
| --- | --- | --- |
| `html` | ✅ | HTML→PDF 引擎（`scraper`、`ttf-parser`、`base64`、`ego-tree`、`rustybuzz`、`unicode-bidi`） |
| `svg` | ✅ | SVG 图片光栅化 + 内联 `<svg>` 矢量解析（`usvg`、`resvg`、`tiny-skia-path`） |
| `render` | | PDF→图片（需要 Pdfium 动态库） |
| `ocr` | | OCR（`render` + `tesseract` CLI） |
| `digital-signature` | | 纯 Rust PKCS#7/CMS、PAdES B/T/LT/LTA、PKCS#12、证书链/CRL/OCSP、TSA/在线校验（`rsa`、`p256`、`x509-parser`、`aes`、`hmac`、`rustls`） |
| `word-convert` | | PDF↔DOCX（`quick-xml`、`zip`） |

> 说明：原 `async = ["lopdf/async"]` feature 与 `pdf-extract` 不兼容，已移除；lopdf 升级至 0.47（支持带口令加载加密 PDF）。

## 测试

```bash
cd next-web-document/next-web-document-pdf

cargo test                                           # 76 个测试（含 HTML/高级布局/浮动定位/伪元素变量/渲染效果/提取/页面/表单/shaping）
cargo test --features word-convert,digital-signature # 91 个测试（含纯 Rust 签名/PKCS#12/ECDSA/PAdES-LTV/CRL/OCSP、签名/增量/加密、DOCX→HTML、HTML 渲染端到端）
cargo check --all-targets --features word-convert,digital-signature,render,ocr
cargo run --example html_to_pdf -- demo.pdf
```

测试覆盖：既有 PDF 操作回归、HTML 渲染与文本可检索、字体子集与 CFF OTF 嵌入、链接/书签、JPEG 直通/SVG、页面框/重排/N-up/overlay、文本与矢量真删除、结构化提取与 Form XObject 递归、附件/FDF/XFDF、AcroForm 填充与展平、AES-128/256 权限与口令加载、增量更新、签名/增量多签/验证（纯 Rust CMS、PKCS#12、ECDSA、PAdES B-T/LT/LTA + 本地 TSA、DSS、证书链/CRL/OCSP、篡改检测）、DOCX→HTML→PDF（可检索文本/书签/链接/矢量表格/图片/页眉页脚页码）、@page margin box 页码计数、break-inside: avoid、background-image 裁剪平铺、flex（换行/justify/align/gap）、colgroup/rowspan、@font-face、float/clear 避让与并排、position relative/absolute 坐标、::before/::after 内容与样式、CSS 变量与 var() 继承、calc() 宽高/边距、orphans/widows 分页控制、border-radius 贝塞尔圆角与统一圆角边框、rgba/opacity ExtGState 透明度、linear/radial 渐变 Shading、transform cm 矩阵、box-shadow 偏移/模糊分层、text-shadow 阴影通道、内联 SVG 矢量路径（无 XObject 图片）。

## 既有 API 兼容性

- `PdfProcessor` 原有方法全部保留，新增上述 P0 能力方法。
- `operations::*`、`error::pdf_error::PdfError`、`operation::{PdfOperation, PdfQuery}`、`util::*` 路径保持可用。
- 重构修复：水印/签章重复调用资源名冲突、`pdf_to_images` 路径拼接、`PdfProcessor` 缺 `Debug`、`.docx` 测试缺 `io::Write`、签名 `Contents` 缺少尖括号导致对象丢失等问题。
