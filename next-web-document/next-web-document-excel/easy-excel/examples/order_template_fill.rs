//! Order template fill demo: builds a styled multi-level-header order template, fills it with
//! an order's line items + a computed total, then reads the result back.
//!
//! Run from the workspace root:
//!   cargo run -p easy-excel --example order_template_fill
//!
//! Output files are written to `target/tmp/order-demo/`.

use std::path::PathBuf;

use easy_excel::{
    EasyExcel, EasyExcelFactory, ExcelReaderBuilder, ExcelRow, ExcelRowMap, FillConfig, WriteSheet,
};

/// Template row layout: two-level headers (order info / product details), styled header and content.
#[derive(Debug, Clone, ExcelRow)]
#[head_style(
    font = "Microsoft YaHei",
    font_size = 11,
    bold,
    font_color = "#FFFFFF",
    background = "#4472C4",
    border = "thin",
    border_color = "#FFFFFF",
    align = "center",
    vertical = "center"
)]
#[content_style(
    font = "Microsoft YaHei",
    font_size = 10,
    border_left = "thin",
    border_right = "thin",
    border_top = "thin",
    border_bottom = "thin",
    border_color = "#BFBFBF",
    vertical = "center"
)]
#[head_row_height(24)]
#[content_row_height(20)]
#[freeze_pane(row = 2, col = 0)]
struct OrderTemplate {
    #[excel_property(value = ["订单信息", "订单号"])]
    #[column_width(16)]
    order_no: String,
    #[excel_property(value = ["订单信息", "客户"])]
    #[column_width(16)]
    customer: String,
    #[excel_property(value = ["商品明细", "商品名称"])]
    #[column_width(24)]
    product: String,
    #[excel_property(value = ["商品明细", "数量"])]
    #[column_width(10)]
    qty: String,
    #[excel_property(value = ["商品明细", "单价"], format = "#,##0.00")]
    #[column_width(12)]
    price: String,
    #[excel_property(value = ["商品明细", "金额"], format = "#,##0.00")]
    #[column_width(14)]
    amount: String,
}

#[derive(Debug, Clone, ExcelRow)]
struct OrderLine {
    #[excel_property("order_no")]
    order_no: String,
    #[excel_property("customer")]
    customer: String,
    #[excel_property("product")]
    product: String,
    #[excel_property("qty")]
    qty: i64,
    #[excel_property("price")]
    price: f64,
    #[excel_property("amount")]
    amount: f64,
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let out_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../target/tmp/order-demo");
    std::fs::create_dir_all(&out_dir)?;
    let template_path = out_dir.join("order_template.xlsx");
    let filled_path = out_dir.join("order_filled.xlsx");
    let _ = std::fs::remove_file(&template_path);
    let _ = std::fs::remove_file(&filled_path);

    // 1) Build the template: header rows + one list-placeholder row + one summary row.
    let template_rows = vec![
        OrderTemplate {
            order_no: "{.order_no}".into(),
            customer: "{.customer}".into(),
            product: "{.product}".into(),
            qty: "{.qty}".into(),
            price: "{.price}".into(),
            amount: "{.amount}".into(),
        },
        OrderTemplate {
            order_no: "合计".into(),
            customer: String::new(),
            product: String::new(),
            qty: String::new(),
            price: String::new(),
            amount: "{total}".into(),
        },
    ];
    let mut writer = EasyExcel::write_with_path(&template_path)
        .await?
        .build()?;
    writer.write_data(&template_rows, WriteSheet::default())?;
    writer.finish()?;
    println!("template -> {}", template_path.display());

    // 2) Order data.
    let order_no = "SO20261231001";
    let customer = "杭州星辰科技有限公司";
    let raw_lines: Vec<(&str, i64, f64)> = vec![
        ("ThinkPad X1 Carbon 笔记本", 2, 12999.00),
        ("Dell U2723QE 27寸显示器", 4, 2999.00),
        ("罗技 MX Master 3S 鼠标", 5, 699.00),
        ("机械键盘 75% 配列", 3, 459.00),
        ("USB-C 扩展坞 11 合 1", 4, 329.00),
        ("27寸显示器支架", 2, 199.00),
    ];
    let lines: Vec<OrderLine> = raw_lines
        .iter()
        .map(|(product, qty, price)| OrderLine {
            order_no: order_no.to_owned(),
            customer: customer.to_owned(),
            product: (*product).to_owned(),
            qty: *qty,
            price: *price,
            amount: *qty as f64 * *price,
        })
        .collect();
    let total: f64 = lines.iter().map(|line| line.amount).sum();

    // 3) Fill the template: list rows first (summary row shifts down), then the total variable.
    let mut writer = EasyExcel::write_with_path(&filled_path)
        .await?
        .with_template(&template_path)
        .build()?;
    writer.fill_list(&lines, FillConfig::default())?;
    let mut vars = ExcelRowMap::new();
    vars.insert("total", total);
    writer.fill_variables(&vars)?;
    writer.finish()?;
    println!("filled   -> {}", filled_path.display());
    println!("lines: {}   total: {:.2}", lines.len(), total);

    // 4) Read the result back and print it as a table.
    let rows: Vec<ExcelRowMap> = ExcelReaderBuilder::<ExcelRowMap>::new()
        .path(&filled_path)
        .head_row_number(2) // two header rows (order info / product details)
        .sheet()?
        .do_read_sync()?;

    println!("\n{:<16} {:<20} {:<26} {:>4} {:>10} {:>12}", "订单号", "客户", "商品", "数量", "单价", "金额");
    println!("{}", "-".repeat(96));
    for row in &rows {
        let order_no = row.value::<String>("订单号")?.unwrap_or_default();
        let customer = row.value::<String>("客户")?.unwrap_or_default();
        let product = row.value::<String>("商品名称")?.unwrap_or_default();
        let qty = row.value::<i64>("数量")?;
        let price = row.value::<f64>("单价")?;
        let amount = row.value::<f64>("金额")?;
        match (qty, price, amount) {
            (Some(qty), Some(price), Some(amount)) => println!(
                "{:<16} {:<20} {:<26} {:>4} {:>10.2} {:>12.2}",
                order_no, customer, product, qty, price, amount
            ),
            _ => println!(
                "{:<16} {:<20} {:<26} {:>4} {:>10} {:>12}",
                order_no,
                customer,
                product,
                "",
                "",
                amount.map(|value| format!("{value:.2}")).unwrap_or_default()
            ),
        }
    }

    println!("\nrow count = {}", rows.len());
    Ok(())
}
