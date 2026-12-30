//! Orientation and resolution in EXIF data, which JPEG and PNG files can have

use super::{be16, be32, le16, le32};
use crate::image::{Density, Orientation};

/// What matters of the EXIF data of a picture
#[derive(Debug, Default, PartialEq)]
pub(super) struct Exif {
    pub(super) orientation: Orientation,
    pub(super) density: Option<Density>,
}

impl Exif {
    /// Reads data that begins with the header of TIFF. Damaged data has no
    /// effect: it says nothing about whether the picture can be shown.
    pub(super) fn parse(data: &[u8]) -> Self {
        Self::first_directory(data).unwrap_or_default()
    }

    fn first_directory(data: &[u8]) -> Option<Self> {
        type Read<T> = fn(&[u8], usize) -> Option<T>;
        let (short, long): (Read<u16>, Read<u32>) = match data.get(..4)? {
            b"II*\0" => (le16, le32),
            b"MM\0*" => (be16, be32),
            _ => return None,
        };
        let offset = |at| usize::try_from(long(data, at)?).ok();
        let rational = |at| {
            let at = offset(at)?;
            Some(f64::from(long(data, at)?) / f64::from(long(data, at.checked_add(4)?)?))
        };

        let directory = offset(4)?;
        let count = usize::from(short(data, directory)?);
        let (mut orientation, mut x, mut y, mut unit) = (Orientation::Normal, None, None, 2);
        for index in 0..count {
            let entry = directory.checked_add(2 + index * 12)?;
            let Some(tag) = short(data, entry) else {
                break;
            };
            let value = entry.checked_add(8)?;
            match (tag, short(data, entry + 2)?) {
                (0x0112, 3) => orientation = Orientation::from_number(short(data, value)?),
                (0x011a, 5) => x = rational(value),
                (0x011b, 5) => y = rational(value),
                (0x0128, 3) => unit = short(data, value)?,
                _ => {}
            }
        }
        let factor = match unit {
            2 => 1.0,
            3 => Density::CENTIMETRES_PER_INCH,
            _ => 0.0,
        };
        Some(Self {
            orientation,
            density: x
                .zip(y)
                .and_then(|(x, y)| Density::per_inch(x * factor, y * factor)),
        })
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;

    /// EXIF data with an orientation and a resolution
    pub(in crate::image::decode) fn exif(orientation: u16, dots: u32, unit: u16) -> Vec<u8> {
        let mut data = b"MM\0*\0\0\0\x08\0\x04".to_vec();
        let mut entry = |tag: u16, kind: u16, value: [u8; 4]| {
            data.extend(tag.to_be_bytes());
            data.extend(kind.to_be_bytes());
            data.extend(1u32.to_be_bytes());
            data.extend(value);
        };
        let short = |value: u16| [(value >> 8) as u8, value as u8, 0, 0];
        entry(0x0112, 3, short(orientation));
        entry(0x011a, 5, 62u32.to_be_bytes());
        entry(0x011b, 5, 62u32.to_be_bytes());
        entry(0x0128, 3, short(unit));
        data.extend([0; 4]);
        assert_eq!(data.len(), 62);
        data.extend((dots * 2).to_be_bytes());
        data.extend(2u32.to_be_bytes());
        data
    }

    #[test]
    fn both_byte_orders() {
        let parsed = Exif::parse(&exif(6, 300, 2));
        assert_eq!(parsed.orientation, Orientation::Rotate90);
        assert_eq!(parsed.density, Density::per_inch(300.0, 300.0));

        let little = b"II*\0\x08\0\0\0\x01\0\x12\x01\x03\0\x01\0\0\0\x03\0\0\0";
        let expected = Exif {
            orientation: Orientation::Rotate180,
            density: None,
        };
        assert_eq!(Exif::parse(little), expected);
    }

    #[test]
    fn units() {
        let density = |unit| Exif::parse(&exif(1, 100, unit)).density;
        assert_eq!(density(3), Density::per_inch(254.0, 254.0));
        assert_eq!(density(1), None, "only the ratio of the sides is known");
        assert_eq!(Exif::parse(&exif(1, 0, 2)).density, None);
    }

    #[test]
    fn damaged_data_has_no_effect() {
        let whole = exif(8, 300, 2);
        for end in 0..whole.len() {
            let parsed = Exif::parse(&whole[..end]);
            assert_eq!(parsed.density, None, "{end} bytes");
        }
        assert_eq!(Exif::parse(b"MM\0*\xff\xff\xff\xff"), Exif::default());
    }
}
