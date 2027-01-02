//! Convert a DOCX file to PDF through the HTML pipeline.
//!
//! Run with:
//! `cargo run --example docx_to_pdf -- input.docx output.pdf`
//!
//! Requires the `word-convert` feature (and the default `html` feature for the
//! searchable HTML-based path).

#[cfg(not(feature = "word-convert"))]
fn main() {
    eprintln!("this example requires the `word-convert` feature");
}

#[cfg(feature = "word-convert")]
fn main() -> next_web_document_pdf::PdfResult<()> {
    use next_web_document_pdf::{PdfProcessor, WordToPdfOptions};

    let mut args = std::env::args().skip(1);
    let input = args.next().unwrap_or_else(|| "input.docx".to_string());
    let output = args.next().unwrap_or_else(|| "output.pdf".to_string());

    let pdf = PdfProcessor::from_word(&input, WordToPdfOptions::default())?;
    let pages = pdf.page_count();
    let text = pdf.extract_text()?;
    pdf.save(&output)?;

    println!(
        "wrote {output}: {pages} page(s), {} chars of searchable text",
        text.chars().count()
    );
    Ok(())
}
