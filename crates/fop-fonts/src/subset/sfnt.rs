//! Writing a font file from tables

use super::ProgramKind;
use crate::embed::damaged;
use crate::EmbedError;

/// `head.checkSumAdjustment` makes the sum of the whole file this number.
const SUM_OF_FILE: u32 = 0xB1B0_AFBA;

/// A font file with these tables
pub(super) fn write(
    kind: ProgramKind,
    mut tables: Vec<(&[u8; 4], Vec<u8>)>,
) -> Result<Vec<u8>, EmbedError> {
    tables.sort_by_key(|&(tag, _)| *tag);
    let too_large = || damaged("its tables are too large for one file");
    let count = u16::try_from(tables.len())
        .ok()
        .filter(|count| (1..=4095).contains(count))
        .ok_or_else(|| damaged("it has no tables, or too many"))?;
    let selector = count.ilog2() as u16;
    let range = 16 << selector;
    let mut file = match kind {
        ProgramKind::TrueType => vec![0, 1, 0, 0],
        ProgramKind::CffCid => b"OTTO".to_vec(),
    };
    for value in [count, range, selector, count * 16 - range] {
        file.extend(value.to_be_bytes());
    }
    let start = file.len() + 16 * tables.len();
    let mut offset = start;
    let mut adjustment = None;
    for (tag, data) in &mut tables {
        if *tag == b"head" {
            if let Some(field) = data.get_mut(8..12) {
                field.fill(0);
                adjustment = Some(offset + 8);
            }
        }
        file.extend(*tag);
        file.extend(sum(data).to_be_bytes());
        for value in [offset, data.len()] {
            let value = u32::try_from(value).map_err(|_| too_large())?;
            file.extend(value.to_be_bytes());
        }
        offset += data.len().next_multiple_of(4);
    }
    file.reserve(offset - start);
    for (_, data) in tables {
        file.extend(data);
        file.resize(file.len().next_multiple_of(4), 0);
    }
    if let Some(at) = adjustment {
        let value = SUM_OF_FILE.wrapping_sub(sum(&file));
        file[at..at + 4].copy_from_slice(&value.to_be_bytes());
    }
    Ok(file)
}

/// The sum of the words of four bytes, with zeros at the end
fn sum(data: &[u8]) -> u32 {
    data.chunks(4).fold(0, |sum: u32, chunk| {
        let mut word = [0; 4];
        word[..chunk.len()].copy_from_slice(chunk);
        sum.wrapping_add(u32::from_be_bytes(word))
    })
}
