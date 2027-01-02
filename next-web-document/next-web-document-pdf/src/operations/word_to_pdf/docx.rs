use std::io::{Cursor, Read};

use quick_xml::{
    Reader,
    events::{BytesStart, Event},
};
use zip::ZipArchive;

use crate::{PdfResult, error::pdf_error::PdfError};

#[derive(Debug, Clone)]
pub(crate) enum WordBlock {
    Paragraph(Vec<WordRun>),
    PageBreak,
}

#[derive(Debug, Clone)]
pub(crate) struct WordRun {
    pub(crate) text: String,
    pub(crate) style: RunStyle,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct RunStyle {
    pub(crate) bold: bool,
    pub(crate) italic: bool,
    pub(crate) underline: bool,
    pub(crate) font_size_pt: f32,
}

impl RunStyle {
    fn with_default_size(font_size_pt: f32) -> Self {
        Self {
            bold: false,
            italic: false,
            underline: false,
            font_size_pt,
        }
    }
}

#[derive(Debug, Clone)]
pub(crate) struct ParsedWordDocument {
    pub(crate) blocks: Vec<WordBlock>,
}

pub(crate) fn parse_docx(bytes: &[u8], default_font_size_pt: f32) -> PdfResult<ParsedWordDocument> {
    let cursor = Cursor::new(bytes.to_vec());
    let mut archive =
        ZipArchive::new(cursor).map_err(|error| PdfError::WordParseFailed(error.to_string()))?;
    let mut file = archive
        .by_name("word/document.xml")
        .map_err(|error| PdfError::WordParseFailed(error.to_string()))?;
    let mut xml = String::new();
    file.read_to_string(&mut xml)
        .map_err(|error| PdfError::WordParseFailed(error.to_string()))?;

    parse_document_xml(&xml, default_font_size_pt)
}

fn parse_document_xml(xml: &str, default_font_size_pt: f32) -> PdfResult<ParsedWordDocument> {
    let mut reader = Reader::from_str(xml);
    reader.config_mut().trim_text(false);

    let mut buf = Vec::new();
    let mut blocks = Vec::new();
    let mut current_paragraph: Option<Vec<WordRun>> = None;
    let mut current_run: Option<WordRun> = None;
    let mut current_style = RunStyle::with_default_size(default_font_size_pt);
    let mut in_text = false;
    let mut in_run_properties = false;

    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(event)) => {
                handle_start_event(
                    &event,
                    reader.decoder(),
                    default_font_size_pt,
                    &mut blocks,
                    &mut current_paragraph,
                    &mut current_run,
                    &mut current_style,
                    &mut in_text,
                    &mut in_run_properties,
                )?;
            }
            Ok(Event::Empty(event)) => {
                handle_start_event(
                    &event,
                    reader.decoder(),
                    default_font_size_pt,
                    &mut blocks,
                    &mut current_paragraph,
                    &mut current_run,
                    &mut current_style,
                    &mut in_text,
                    &mut in_run_properties,
                )?;

                match local_name(&event).as_str() {
                    "r" => finalize_run(&mut current_paragraph, &mut current_run),
                    "rPr" => in_run_properties = false,
                    "t" => in_text = false,
                    _ => {}
                }
            }
            Ok(Event::Text(text)) => {
                if in_text {
                    let run = ensure_run(
                        &mut current_paragraph,
                        &mut current_run,
                        default_font_size_pt,
                        current_style,
                    );
                    run.text.push_str(
                        &text
                            .unescape()
                            .map_err(|error| PdfError::WordParseFailed(error.to_string()))?,
                    );
                }
            }
            Ok(Event::End(event)) => match local_name_end(&event).as_str() {
                "t" => in_text = false,
                "r" => finalize_run(&mut current_paragraph, &mut current_run),
                "rPr" => in_run_properties = false,
                "p" => finalize_paragraph(&mut blocks, &mut current_paragraph, &mut current_run),
                _ => {}
            },
            Ok(Event::Eof) => break,
            Ok(_) => {}
            Err(error) => {
                return Err(PdfError::WordParseFailed(error.to_string()));
            }
        }

        buf.clear();
    }

    finalize_paragraph(&mut blocks, &mut current_paragraph, &mut current_run);

    if blocks.is_empty() {
        return Err(PdfError::WordElementUnsupported(
            "document contains no supported paragraphs or runs".to_string(),
        ));
    }

    Ok(ParsedWordDocument { blocks })
}

#[allow(clippy::too_many_arguments)]
fn handle_start_event(
    event: &BytesStart<'_>,
    decoder: quick_xml::encoding::Decoder,
    default_font_size_pt: f32,
    blocks: &mut Vec<WordBlock>,
    current_paragraph: &mut Option<Vec<WordRun>>,
    current_run: &mut Option<WordRun>,
    current_style: &mut RunStyle,
    in_text: &mut bool,
    in_run_properties: &mut bool,
) -> PdfResult<()> {
    match local_name(event).as_str() {
        "p" => {
            finalize_paragraph(blocks, current_paragraph, current_run);
            *current_paragraph = Some(Vec::new());
        }
        "r" => {
            finalize_run(current_paragraph, current_run);
            if current_paragraph.is_none() {
                *current_paragraph = Some(Vec::new());
            }
            *current_style = RunStyle::with_default_size(default_font_size_pt);
            *current_run = Some(WordRun {
                text: String::new(),
                style: *current_style,
            });
        }
        "rPr" => {
            *in_run_properties = true;
        }
        "t" => {
            *in_text = true;
            ensure_run(
                current_paragraph,
                current_run,
                default_font_size_pt,
                *current_style,
            );
        }
        "br" => {
            let break_type = attribute_value(event, decoder, b"type");
            if matches!(break_type.as_deref(), Some("page")) {
                finalize_paragraph(blocks, current_paragraph, current_run);
                blocks.push(WordBlock::PageBreak);
            } else {
                let run = ensure_run(
                    current_paragraph,
                    current_run,
                    default_font_size_pt,
                    *current_style,
                );
                run.text.push('\n');
            }
        }
        "tab" => {
            let run = ensure_run(
                current_paragraph,
                current_run,
                default_font_size_pt,
                *current_style,
            );
            run.text.push('\t');
        }
        "b" if *in_run_properties => {
            current_style.bold = true;
            if let Some(run) = current_run.as_mut() {
                run.style.bold = true;
            }
        }
        "i" if *in_run_properties => {
            current_style.italic = true;
            if let Some(run) = current_run.as_mut() {
                run.style.italic = true;
            }
        }
        "u" if *in_run_properties => {
            let enabled = attribute_value(event, decoder, b"val")
                .map(|value| !value.eq_ignore_ascii_case("none"))
                .unwrap_or(true);
            current_style.underline = enabled;
            if let Some(run) = current_run.as_mut() {
                run.style.underline = enabled;
            }
        }
        "sz" if *in_run_properties => {
            if let Some(size) =
                attribute_value(event, decoder, b"val").and_then(|value| value.parse::<f32>().ok())
            {
                current_style.font_size_pt = (size / 2.0).max(1.0);
                if let Some(run) = current_run.as_mut() {
                    run.style.font_size_pt = current_style.font_size_pt;
                }
            }
        }
        _ => {}
    }

    Ok(())
}

fn local_name(event: &BytesStart<'_>) -> String {
    std::str::from_utf8(event.local_name().as_ref())
        .unwrap_or_default()
        .to_string()
}

fn local_name_end(event: &quick_xml::events::BytesEnd<'_>) -> String {
    std::str::from_utf8(event.local_name().as_ref())
        .unwrap_or_default()
        .to_string()
}

fn attribute_value(
    event: &BytesStart<'_>,
    decoder: quick_xml::encoding::Decoder,
    key_suffix: &[u8],
) -> Option<String> {
    event
        .attributes()
        .flatten()
        .find(|attribute| attribute.key.as_ref().ends_with(key_suffix))
        .and_then(|attribute| attribute.decode_and_unescape_value(decoder).ok())
        .map(|value| value.into_owned())
}

fn ensure_run<'a>(
    current_paragraph: &'a mut Option<Vec<WordRun>>,
    current_run: &'a mut Option<WordRun>,
    default_font_size_pt: f32,
    current_style: RunStyle,
) -> &'a mut WordRun {
    if current_paragraph.is_none() {
        *current_paragraph = Some(Vec::new());
    }

    current_run.get_or_insert_with(|| WordRun {
        text: String::new(),
        style: if current_style.font_size_pt > 0.0 {
            current_style
        } else {
            RunStyle::with_default_size(default_font_size_pt)
        },
    })
}

fn finalize_run(current_paragraph: &mut Option<Vec<WordRun>>, current_run: &mut Option<WordRun>) {
    let Some(run) = current_run.take() else {
        return;
    };

    if current_paragraph.is_none() {
        *current_paragraph = Some(Vec::new());
    }

    if let Some(paragraph) = current_paragraph.as_mut() {
        if !run.text.is_empty() {
            paragraph.push(run);
        }
    }
}

fn finalize_paragraph(
    blocks: &mut Vec<WordBlock>,
    current_paragraph: &mut Option<Vec<WordRun>>,
    current_run: &mut Option<WordRun>,
) {
    finalize_run(current_paragraph, current_run);
    let Some(paragraph) = current_paragraph.take() else {
        return;
    };

    blocks.push(WordBlock::Paragraph(paragraph));
}
