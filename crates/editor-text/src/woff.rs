//! WOFF 1.0 (the W3C recommendation): its tables inflated where they were compressed and laid out again as an OpenType
//! file, the form `harfrust` and `skrifa` read. The catalogue's fonts (`@fontsource`) ship as WOFF and WOFF2; v2 reads
//! the WOFF files.

fn u16_at(b: &[u8], at: usize) -> Result<u16, String> {
    b.get(at..at + 2)
        .map(|s| u16::from_be_bytes([s[0], s[1]]))
        .ok_or_else(|| "a WOFF file cut short".to_owned())
}

fn u32_at(b: &[u8], at: usize) -> Result<u32, String> {
    b.get(at..at + 4)
        .map(|s| u32::from_be_bytes([s[0], s[1], s[2], s[3]]))
        .ok_or_else(|| "a WOFF file cut short".to_owned())
}

/// The OpenType data of a WOFF file.
pub fn decode(woff: &[u8]) -> Result<Vec<u8>, String> {
    if woff.get(0..4) != Some(b"wOFF") {
        return Err("not a WOFF 1.0 file".into());
    }
    let flavor = u32_at(woff, 4)?;
    let count = usize::from(u16_at(woff, 12)?);
    let mut tables = Vec::with_capacity(count);
    for k in 0..count {
        let at = 44 + 20 * k;
        let tag = u32_at(woff, at)?;
        let offset = u32_at(woff, at + 4)? as usize;
        let compressed = u32_at(woff, at + 8)? as usize;
        let length = u32_at(woff, at + 12)? as usize;
        let checksum = u32_at(woff, at + 16)?;
        let stored = woff
            .get(offset..offset + compressed)
            .ok_or("a WOFF table outside the file")?;
        let data = if compressed < length {
            miniz_oxide::inflate::decompress_to_vec_zlib(stored)
                .map_err(|e| format!("a WOFF table that does not inflate: {e:?}"))?
        } else {
            stored.to_vec()
        };
        if data.len() != length {
            return Err("a WOFF table of the wrong length".into());
        }
        tables.push((tag, checksum, data));
    }
    tables.sort_by_key(|t| t.0);
    // the offset table: its search fields from the largest power of two not above the table count
    let pow = if count == 0 {
        0
    } else {
        1usize << (usize::BITS - 1 - count.leading_zeros())
    };
    let mut out = Vec::new();
    out.extend_from_slice(&flavor.to_be_bytes());
    out.extend_from_slice(&(count as u16).to_be_bytes());
    out.extend_from_slice(&((pow * 16) as u16).to_be_bytes());
    out.extend_from_slice(&(pow.max(1).trailing_zeros() as u16).to_be_bytes());
    out.extend_from_slice(&((count * 16).saturating_sub(pow * 16) as u16).to_be_bytes());
    let mut offset = 12 + 16 * count;
    for (tag, checksum, data) in &tables {
        out.extend_from_slice(&tag.to_be_bytes());
        out.extend_from_slice(&checksum.to_be_bytes());
        out.extend_from_slice(&(offset as u32).to_be_bytes());
        out.extend_from_slice(&(data.len() as u32).to_be_bytes());
        offset += data.len().next_multiple_of(4);
    }
    for (_, _, data) in &tables {
        out.extend_from_slice(data);
        out.resize(out.len().next_multiple_of(4), 0);
    }
    Ok(out)
}
