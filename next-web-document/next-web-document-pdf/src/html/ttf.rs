//! Minimal TrueType utilities: extract one face from a collection (`.ttc`),
//! subset a face to the used glyphs and rebuild an `sfnt` font program for PDF embedding.

use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};

use crate::{PdfResult, error::pdf_error::PdfError};

/// Result of subsetting a TrueType font.
pub struct SubsetFont {
    /// Standalone TrueType font bytes.
    pub data: Vec<u8>,
    /// Mapping from the original glyph id to the glyph id in the subset font.
    pub old_to_new: HashMap<u16, u16>,
}

struct TableRecord {
    tag: [u8; 4],
    offset: usize,
    length: usize,
}

fn read_u16(data: &[u8], offset: usize) -> Option<u16> {
    Some(u16::from_be_bytes([
        *data.get(offset)?,
        *data.get(offset + 1)?,
    ]))
}

fn read_i16(data: &[u8], offset: usize) -> Option<i16> {
    Some(i16::from_be_bytes([
        *data.get(offset)?,
        *data.get(offset + 1)?,
    ]))
}

fn read_u32(data: &[u8], offset: usize) -> Option<u32> {
    Some(u32::from_be_bytes([
        *data.get(offset)?,
        *data.get(offset + 1)?,
        *data.get(offset + 2)?,
        *data.get(offset + 3)?,
    ]))
}

fn write_u16(buffer: &mut Vec<u8>, value: u16) {
    buffer.extend_from_slice(&value.to_be_bytes());
}

fn write_u32(buffer: &mut Vec<u8>, value: u32) {
    buffer.extend_from_slice(&value.to_be_bytes());
}

fn face_offset(data: &[u8], index: u32) -> PdfResult<usize> {
    if data.starts_with(b"ttcf") {
        let num_fonts = read_u32(data, 8).unwrap_or(0);
        if index >= num_fonts {
            return Err(PdfError::font(format!(
                "font collection only contains {num_fonts} faces, requested index {index}"
            )));
        }
        let offset = read_u32(data, 12 + index as usize * 4)
            .ok_or_else(|| PdfError::font("truncated font collection header"))?
            as usize;
        return Ok(offset);
    }
    if index != 0 {
        return Err(PdfError::font(format!(
            "font is not a collection, cannot select face index {index}"
        )));
    }
    Ok(0)
}

fn read_tables(data: &[u8], offset: usize) -> PdfResult<Vec<TableRecord>> {
    let num_tables = read_u16(data, offset + 4)
        .ok_or_else(|| PdfError::font("truncated sfnt header"))? as usize;
    let mut records = Vec::with_capacity(num_tables);
    for i in 0..num_tables {
        let record = offset + 12 + i * 16;
        let tag_bytes = data
            .get(record..record + 4)
            .ok_or_else(|| PdfError::font("truncated table directory"))?;
        let tag = [tag_bytes[0], tag_bytes[1], tag_bytes[2], tag_bytes[3]];
        let table_offset = read_u32(data, record + 8)
            .ok_or_else(|| PdfError::font("truncated table directory"))? as usize;
        let length = read_u32(data, record + 12)
            .ok_or_else(|| PdfError::font("truncated table directory"))? as usize;
        records.push(TableRecord {
            tag,
            offset: table_offset,
            length,
        });
    }
    Ok(records)
}

fn table_slice<'a>(data: &'a [u8], record: &TableRecord) -> PdfResult<&'a [u8]> {
    data.get(record.offset..record.offset + record.length)
        .ok_or_else(|| PdfError::font("font table extends past end of file"))
}

fn table_checksum(bytes: &[u8]) -> u32 {
    let mut sum = 0u32;
    let mut chunks = bytes.chunks_exact(4);
    for chunk in &mut chunks {
        sum = sum.wrapping_add(u32::from_be_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]));
    }
    let remainder = chunks.remainder();
    if !remainder.is_empty() {
        let mut padded = [0u8; 4];
        padded[..remainder.len()].copy_from_slice(remainder);
        sum = sum.wrapping_add(u32::from_be_bytes(padded));
    }
    sum
}

/// Serialize tables into a standalone sfnt font program.
fn write_sfnt(sfnt_version: u32, tables: &BTreeMap<[u8; 4], Vec<u8>>) -> Vec<u8> {
    let mut tables = tables.clone();
    // Zero checkSumAdjustment in head before computing checksums.
    if let Some(head) = tables.get_mut(b"head") {
        if head.len() >= 12 {
            head[8..12].fill(0);
        }
    }

    let num_tables = tables.len() as u16;
    let mut header = Vec::with_capacity(12);
    write_u32(&mut header, sfnt_version);
    write_u16(&mut header, num_tables);
    let entry_selector = if num_tables > 0 {
        (31 - u32::from(num_tables).leading_zeros()) as u16
    } else {
        0
    };
    let search_range = if num_tables > 0 {
        16u16.saturating_mul(1u16 << entry_selector)
    } else {
        0
    };
    write_u16(&mut header, search_range);
    write_u16(&mut header, entry_selector);
    write_u16(&mut header, num_tables.wrapping_mul(16).wrapping_sub(search_range));

    let record_start = 12usize;
    let data_start = record_start + tables.len() * 16;
    let mut offset = data_start;
    let mut records: Vec<u8> = Vec::with_capacity(tables.len() * 16);
    let mut payload: Vec<u8> = Vec::new();

    for (tag, bytes) in &tables {
        let checksum = table_checksum(bytes);
        records.extend_from_slice(tag);
        write_u32(&mut records, checksum);
        write_u32(&mut records, offset as u32);
        write_u32(&mut records, bytes.len() as u32);
        payload.extend_from_slice(bytes);
        let padding = (4 - (bytes.len() % 4)) % 4;
        payload.extend(std::iter::repeat_n(0u8, padding));
        offset += bytes.len() + padding;
    }

    let mut font = Vec::with_capacity(offset);
    font.extend_from_slice(&header);
    font.extend_from_slice(&records);
    font.extend_from_slice(&payload);

    // Patch checkSumAdjustment in head.
    if let Some(head_record_index) = tables.keys().position(|tag| tag == b"head") {
        let head_offset = read_u32(&font, record_start + head_record_index * 16 + 8).unwrap_or(0)
            as usize;
        let file_sum = table_checksum(&font);
        let adjustment = 0xB1B0_AFBAu32.wrapping_sub(file_sum);
        if head_offset + 12 <= font.len() {
            font[head_offset + 8..head_offset + 12].copy_from_slice(&adjustment.to_be_bytes());
        }
    }

    font
}

/// Whether the font face selected by `index` uses CFF outlines (`OTTO` sfnt version).
pub fn is_cff_font(data: &[u8], index: u32) -> bool {
    let Ok(offset) = face_offset(data, index) else {
        return false;
    };
    read_u32(data, offset) == Some(u32::from_be_bytes(*b"OTTO"))
}

/// Extract one face from a TTF/TTC/OTF file into a standalone sfnt font.
pub fn extract_face(data: &[u8], index: u32) -> PdfResult<Vec<u8>> {
    let offset = face_offset(data, index)?;
    let sfnt_version =
        read_u32(data, offset).ok_or_else(|| PdfError::font("truncated sfnt header"))?;
    let records = read_tables(data, offset)?;
    let mut tables: BTreeMap<[u8; 4], Vec<u8>> = BTreeMap::new();
    for record in &records {
        tables.insert(record.tag, table_slice(data, record)?.to_vec());
    }
    Ok(write_sfnt(sfnt_version, &tables))
}

/// Subset a standalone TrueType font to `used_gids`.
///
/// `unicode_to_gid` maps code points to the original glyph ids and is used to
/// rebuild a valid `cmap` for the subset.
pub fn subset_ttf(
    data: &[u8],
    used_gids: &BTreeSet<u16>,
    unicode_to_gid: &BTreeMap<char, u16>,
) -> PdfResult<SubsetFont> {
    let sfnt_version =
        read_u32(data, 0).ok_or_else(|| PdfError::font("truncated sfnt header"))?;
    if sfnt_version == u32::from_be_bytes(*b"OTTO") {
        return Err(PdfError::font(
            "CFF flavoured OpenType fonts are not supported for embedding",
        ));
    }
    let records = read_tables(data, 0)?;
    let mut tables: HashMap<[u8; 4], Vec<u8>> = HashMap::new();
    for record in &records {
        tables.insert(record.tag, table_slice(data, record)?.to_vec());
    }

    let require = |tag: &[u8; 4]| -> PdfResult<&[u8]> {
        tables
            .get(tag)
            .map(|bytes| bytes.as_slice())
            .ok_or_else(|| PdfError::font(format!("font is missing required table {:?}", String::from_utf8_lossy(tag))))
    };
    let head = require(b"head")?;
    let maxp = require(b"maxp")?;
    let hhea = require(b"hhea")?;
    let hmtx = require(b"hmtx")?;
    let loca = require(b"loca")?;
    let glyf = require(b"glyf")?;

    if head.len() < 54 || maxp.len() < 6 || hhea.len() < 36 {
        return Err(PdfError::font("font table is too short"));
    }

    let num_glyphs = read_u16(maxp, 4).unwrap_or(0);
    let long_loca = read_i16(head, 50).unwrap_or(0) != 0;
    let num_h_metrics = read_u16(hhea, 34).unwrap_or(0);

    let glyph_bounds = |gid: u16| -> (usize, usize) {
        let index = gid as usize;
        let start = if long_loca {
            read_u32(loca, index * 4).unwrap_or(0) as usize
        } else {
            read_u16(loca, index * 2).unwrap_or(0) as usize * 2
        };
        let end = if long_loca {
            read_u32(loca, (index + 1) * 4).unwrap_or(0) as usize
        } else {
            read_u16(loca, (index + 1) * 2).unwrap_or(0) as usize * 2
        };
        (start.min(glyf.len()), end.min(glyf.len()))
    };

    let glyph_bytes = |gid: u16| -> &[u8] {
        let (start, end) = glyph_bounds(gid);
        if end > start {
            &glyf[start..end]
        } else {
            &[]
        }
    };

    // 1. Compute glyph closure (composite glyphs reference component glyphs).
    let mut needed: BTreeSet<u16> = BTreeSet::new();
    needed.insert(0);
    let mut queue: VecDeque<u16> = VecDeque::new();
    for &gid in used_gids {
        if gid < num_glyphs && needed.insert(gid) {
            queue.push_back(gid);
        }
    }
    while let Some(gid) = queue.pop_front() {
        let glyph = glyph_bytes(gid);
        if glyph.len() < 10 {
            continue;
        }
        let contours = read_i16(glyph, 0).unwrap_or(0);
        if contours >= 0 {
            continue;
        }
        let mut offset = 10usize;
        loop {
            let Some(flags) = read_u16(glyph, offset) else {
                break;
            };
            let Some(component) = read_u16(glyph, offset + 2) else {
                break;
            };
            offset += 4;
            if flags & 0x0001 != 0 {
                offset += 4;
            } else {
                offset += 2;
            }
            if flags & 0x0008 != 0 {
                offset += 2;
            } else if flags & 0x0040 != 0 {
                offset += 4;
            } else if flags & 0x0080 != 0 {
                offset += 8;
            }
            if component < num_glyphs && needed.insert(component) {
                queue.push_back(component);
            }
            if flags & 0x0020 == 0 {
                break;
            }
        }
    }

    // 2. Build old -> new glyph mapping.
    let ordered: Vec<u16> = needed.into_iter().collect();
    let mut old_to_new: HashMap<u16, u16> = HashMap::new();
    for (new_gid, old_gid) in ordered.iter().enumerate() {
        old_to_new.insert(*old_gid, new_gid as u16);
    }
    let new_num_glyphs = ordered.len() as u16;

    // 3. Rebuild glyf and loca.
    let mut new_glyf: Vec<u8> = Vec::new();
    let mut new_loca: Vec<u8> = Vec::new();
    for old_gid in &ordered {
        let mut glyph = glyph_bytes(*old_gid).to_vec();
        if glyph.len() >= 10 && read_i16(&glyph, 0).unwrap_or(0) < 0 {
            let mut offset = 10usize;
            loop {
                let Some(flags) = read_u16(&glyph, offset) else {
                    break;
                };
                if offset + 4 > glyph.len() {
                    break;
                }
                let component = read_u16(&glyph, offset + 2).unwrap_or(0);
                let new_component = old_to_new.get(&component).copied().unwrap_or(0);
                glyph[offset + 2..offset + 4].copy_from_slice(&new_component.to_be_bytes());
                offset += 4;
                if flags & 0x0001 != 0 {
                    offset += 4;
                } else {
                    offset += 2;
                }
                if flags & 0x0008 != 0 {
                    offset += 2;
                } else if flags & 0x0040 != 0 {
                    offset += 4;
                } else if flags & 0x0080 != 0 {
                    offset += 8;
                }
                if flags & 0x0020 == 0 {
                    break;
                }
            }
        }
        write_u32(&mut new_loca, new_glyf.len() as u32);
        new_glyf.extend_from_slice(&glyph);
        let padding = (4 - (new_glyf.len() % 4)) % 4;
        new_glyf.extend(std::iter::repeat_n(0u8, padding));
    }
    write_u32(&mut new_loca, new_glyf.len() as u32);

    // 4. Rebuild hmtx / hhea / maxp / head.
    let mut new_hmtx: Vec<u8> = Vec::with_capacity(ordered.len() * 4);
    let last_advance_offset = num_h_metrics.saturating_sub(1) as usize * 4;
    let last_advance = read_u16(hmtx, last_advance_offset).unwrap_or(0);
    for old_gid in &ordered {
        let gid = *old_gid as usize;
        let advance = if (gid as u32) < u32::from(num_h_metrics) {
            read_u16(hmtx, gid * 4).unwrap_or(last_advance)
        } else {
            last_advance
        };
        let lsb = if (gid as u32) < u32::from(num_h_metrics) {
            read_i16(hmtx, gid * 4 + 2).unwrap_or(0)
        } else {
            let tail = num_h_metrics as usize * 4 + (gid - num_h_metrics as usize) * 2;
            read_i16(hmtx, tail).unwrap_or(0)
        };
        write_u16(&mut new_hmtx, advance);
        new_hmtx.extend_from_slice(&lsb.to_be_bytes());
    }

    let mut new_hhea = hhea.to_vec();
    if new_hhea.len() >= 36 {
        new_hhea[34..36].copy_from_slice(&new_num_glyphs.to_be_bytes());
    }
    let mut new_maxp = maxp.to_vec();
    new_maxp[4..6].copy_from_slice(&new_num_glyphs.to_be_bytes());
    let mut new_head = head.to_vec();
    new_head[8..12].fill(0); // checkSumAdjustment
    if new_head.len() >= 52 {
        new_head[50..52].copy_from_slice(&1i16.to_be_bytes()); // long loca
    }

    // 5. Build a format 12 cmap from the unicode mapping.
    let mut new_tables: BTreeMap<[u8; 4], Vec<u8>> = BTreeMap::new();
    new_tables.insert(*b"head", new_head);
    new_tables.insert(*b"hhea", new_hhea);
    new_tables.insert(*b"maxp", new_maxp);
    new_tables.insert(*b"hmtx", new_hmtx);
    new_tables.insert(*b"loca", new_loca);
    new_tables.insert(*b"glyf", new_glyf);

    if let Some(cmap) = build_cmap_format12(unicode_to_gid, &old_to_new) {
        new_tables.insert(*b"cmap", cmap);
    }

    for tag in [b"OS/2", b"name", b"post", b"cvt ", b"fpgm", b"prep", b"gasp"] {
        if let Some(bytes) = tables.get(tag) {
            new_tables.insert(*tag, bytes.clone());
        }
    }

    let data = write_sfnt(sfnt_version, &new_tables);
    Ok(SubsetFont { data, old_to_new })
}

fn build_cmap_format12(
    unicode_to_gid: &BTreeMap<char, u16>,
    old_to_new: &HashMap<u16, u16>,
) -> Option<Vec<u8>> {
    let mut pairs: Vec<(u32, u32)> = unicode_to_gid
        .iter()
        .filter_map(|(ch, old_gid)| {
            let new_gid = *old_to_new.get(old_gid)?;
            if new_gid == 0 {
                return None;
            }
            Some((*ch as u32, u32::from(new_gid)))
        })
        .collect();
    pairs.sort_unstable_by_key(|(code, _)| *code);
    pairs.dedup_by_key(|(code, _)| *code);
    if pairs.is_empty() {
        return None;
    }

    let mut groups: Vec<(u32, u32, u32)> = Vec::new();
    for (code, gid) in pairs {
        if let Some(last) = groups.last_mut() {
            if code == last.1 + 1 && gid == last.2 + (code - last.0) {
                last.1 = code;
                continue;
            }
        }
        groups.push((code, code, gid));
    }

    let subtable_len = 16 + 12 * groups.len();
    let mut cmap: Vec<u8> = Vec::new();
    write_u16(&mut cmap, 0); // version
    write_u16(&mut cmap, 1); // numTables
    // encoding record: platform 3 (Windows), encoding 10 (UCS-4)
    write_u16(&mut cmap, 3);
    write_u16(&mut cmap, 10);
    write_u32(&mut cmap, 12);
    // format 12 subtable
    write_u16(&mut cmap, 12);
    write_u16(&mut cmap, 0);
    write_u32(&mut cmap, subtable_len as u32);
    write_u32(&mut cmap, 0); // language
    write_u32(&mut cmap, groups.len() as u32);
    for (start, end, start_gid) in groups {
        write_u32(&mut cmap, start);
        write_u32(&mut cmap, end);
        write_u32(&mut cmap, start_gid);
    }
    Some(cmap)
}
