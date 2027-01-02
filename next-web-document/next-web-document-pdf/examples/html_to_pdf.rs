//! Render a small invoice/report from HTML + CSS into a PDF.
//!
//! Run with: `cargo run --example html_to_pdf -- html_demo.pdf`

use next_web_document_pdf::{
    HeaderFooter, HtmlPageSize, HtmlToPdfOptions, Margins, PageOrientation, PdfProcessor,
};

const HTML: &str = r#"
<!doctype html>
<html lang="zh-CN">
<head>
<title>月度对账单</title>
<style>
  @page { size: A4; margin: 20mm 16mm; }
  * { box-sizing: border-box; }
  body { font-family: "Microsoft YaHei", "SimSun", sans-serif; font-size: 10pt; color: #222; line-height: 1.6; }
  .header { display: flex; }
  h1 { font-size: 22pt; color: #1f4e8c; margin: 0 0 4px 0; }
  .muted { color: #666; }
  .meta { display: inline-block; width: 48%; vertical-align: top; }
  .meta p { margin: 2px 0; }
  .badge { display: inline-block; padding: 2px 8px; border-radius: 3px;
           background: #e8f1ff; border: 1px solid #9fc0ee; color: #1f4e8c; font-size: 9pt; }
  table { width: 100%; border-collapse: collapse; margin-top: 14px; }
  th, td { border: 1px solid #c9d3e0; padding: 5px 7px; font-size: 9.5pt; }
  thead th { background: #1f4e8c; color: #fff; text-align: left; }
  tr.total td { font-weight: bold; background: #f4f8ff; }
  .right { text-align: right; }
  .notes { margin-top: 16px; padding: 8px 10px; border-left: 3px solid #1f4e8c; background: #f7f9fc; }
  .signature { margin-top: 40px; }
  .signature .box { display: inline-block; width: 45%; padding-top: 26px; border-top: 1px solid #999; }
</style>
</head>
<body>
  <div class="header">
    <div style="width: 60%">
      <h1>月度对账单</h1>
      <div class="muted">ACME 科技有限公司</div>
    </div>
    <div style="width: 40%; text-align: right">
      <span class="badge">已确认</span>
      <p class="muted">编号：INV-2026-0102</p>
    </div>
  </div>

  <div style="margin-top: 12px">
    <div class="meta">
      <p><b>客户：</b>星辰贸易有限公司</p>
      <p><b>联系人：</b>张先生</p>
      <p><b>地址：</b>上海市浦东新区世纪大道 100 号</p>
    </div>
    <div class="meta">
      <p><b>开票日期：</b>2026-01-02</p>
      <p><b>到期日期：</b>2026-01-31</p>
      <p><b>币种：</b>人民币 CNY</p>
    </div>
  </div>

  <table>
    <thead>
      <tr>
        <th style="width: 58px">序号</th>
        <th>服务项目</th>
        <th style="width: 90px" class="right">数量</th>
        <th style="width: 110px" class="right">单价</th>
        <th style="width: 120px" class="right">金额</th>
      </tr>
    </thead>
    <tbody>
      <tr><td>1</td><td>云服务托管（2025 年 12 月）</td><td class="right">1</td><td class="right">¥8,600.00</td><td class="right">¥8,600.00</td></tr>
      <tr><td>2</td><td>CDN 流量包 2TB</td><td class="right">2</td><td class="right">¥1,200.00</td><td class="right">¥2,400.00</td></tr>
      <tr><td>3</td><td>技术支持（高级）20 小时</td><td class="right">20</td><td class="right">¥450.00</td><td class="right">¥9,000.00</td></tr>
      <tr><td>4</td><td>等保测评咨询</td><td class="right">1</td><td class="right">¥6,800.00</td><td class="right">¥6,800.00</td></tr>
      <tr><td>5</td><td>专线带宽增值服务</td><td class="right">1</td><td class="right">¥3,200.00</td><td class="right">¥3,200.00</td></tr>
      <tr class="total"><td colspan="4" class="right">合计（含税 6%）</td><td class="right">¥30,000.00</td></tr>
    </tbody>
  </table>

  <div class="notes">
    <p style="margin:0"><b>备注：</b>请于到期日前完成付款。付款时请注明对账单编号，谢谢配合。</p>
  </div>

  <div class="signature">
    <span class="box">客户签章</span>
    <span class="box" style="margin-left: 6%">开具方签章</span>
  </div>
</body>
</html>
"#;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let output = std::env::args()
        .nth(1)
        .unwrap_or_else(|| "html_demo.pdf".to_string());

    let options = HtmlToPdfOptions {
        page_size: HtmlPageSize::A4,
        orientation: PageOrientation::Portrait,
        margins: Margins::new(56.7, 45.4, 56.7, 45.4),
        header: Some({
            let mut header = HeaderFooter::text("ACME 科技 · {title}");
            header.color = (110, 110, 110);
            header
        }),
        footer: Some(HeaderFooter::text("第 {page} 页 / 共 {pages} 页")),
        ..HtmlToPdfOptions::default()
    };

    let processor = PdfProcessor::from_html(HTML, options)?;
    println!("pages: {}", processor.page_count());
    processor.save(&output)?;
    println!("saved: {output}");
    Ok(())
}
