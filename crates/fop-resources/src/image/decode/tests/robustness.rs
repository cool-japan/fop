use super::*;

/// What a file may lack at its end while all pixels are there: in a PNG file the
/// two checksums and the last chunk, in others less
const SPARE: usize = 20;

#[test]
fn a_file_without_its_end_is_an_error() {
    for (name, file) in samples() {
        let whole = load(&file).expect(name);
        for end in 0..file.len() {
            match load(&file[..end]) {
                Err(ImageError::Stopped(_) | ImageError::TooLarge { .. }) => {
                    panic!("{name}, {end} bytes: the wrong error")
                }
                Err(_) => {}
                Ok(raster) => {
                    let missing = file.len() - end;
                    assert!(missing <= SPARE, "{name}: {missing} bytes are missing");
                    assert_eq!(raster, whole, "{name}: {missing} bytes are missing");
                }
            }
        }
    }
}

/// Random changes give a picture or an error, and neither a panic nor a buffer
/// whose length does not fit the size.
#[test]
fn damaged_files_do_no_harm() {
    let samples = samples();
    let mut state = 0x9e37_79b9_7f4a_7c15_u64;
    let mut random = |below: usize| {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        (state % below as u64) as usize
    };
    let mut decoded = 0;
    for _ in 0..4000 {
        let mut file = samples[random(samples.len())].1.clone();
        for _ in 0..=random(6) {
            let at = random(file.len());
            file[at] = match random(4) {
                0 => 0,
                1 => 255,
                2 => file[at] ^ 1 << random(8),
                _ => random(256) as u8,
            };
        }
        let Ok(info) = probe(&file) else { continue };
        if info.pixels() > 1_000_000 {
            continue;
        }
        if let Ok(raster) = load(&file) {
            decoded += 1;
            check_lengths(&raster);
        }
    }
    assert!(decoded > 100, "the changes leave some files intact");

    for length in 0..500 {
        let noise: Vec<u8> = (0..length).map(|_| random(256) as u8).collect();
        assert!(load(&noise).is_err());
        for (name, file) in &samples {
            // The signature is right, the rest is noise.
            let file = [&file[..file.len().min(18)], &noise].concat();
            if probe(&file).is_ok_and(|info| info.pixels() < 1_000_000) {
                let _ = load(&file).map(|raster| check_lengths(&raster));
            }
            assert!(!name.is_empty());
        }
    }
}

fn check_lengths(raster: &Raster) {
    let (width, height) = (raster.width as usize, raster.height as usize);
    let samples = width * height * raster.color.components();
    match &raster.samples {
        Samples::Bits1(data) => assert_eq!(data.len(), width.div_ceil(8) * height),
        Samples::U8(data) => assert_eq!(data.len(), samples),
        Samples::U16(data) => assert_eq!(data.len(), samples),
    }
    if let Some(alpha) = &raster.alpha {
        assert_eq!(alpha.len(), width * height);
    }
    if let (RasterColor::Indexed(table), Samples::U8(data)) = (&raster.color, &raster.samples) {
        assert!(data.iter().all(|&index| usize::from(index) < table.len()));
    }
}

/// Without a limit for the pixels, the length of the file still says that they
/// cannot be there. 60000 x 60000 pixels would take more than 3 GB.
#[test]
fn a_header_that_claims_too_much() {
    for (name, file) in claiming_60000() {
        let info = probe(&file).expect(name);
        assert_eq!((info.width, info.height), (60_000, 60_000), "{name}");
        // A JPEG file can say with a few bits that many blocks are empty.
        if info.format != ImageFormat::Jpeg {
            assert!(is_damaged(load(&file)), "{name}");
        }
    }
}

/// Small files whose headers claim 60000 x 60000 pixels
pub(in crate::image) fn claiming_60000() -> Vec<(&'static str, Vec<u8>)> {
    // Where the size is, by the format
    let mut files = vec![("PNG", png::claiming(60_000))];
    #[cfg(feature = "tiff")]
    files.push(("TIFF", tiff::claiming(60_000)));
    for (name, mut file) in samples() {
        let format = ImageFormat::detect(&file);
        let side = 60_000u32;
        let (at, bytes): (usize, Vec<u8>) = match format {
            ImageFormat::Bmp if name == "BMP" => (18, [side.to_le_bytes(); 2].concat()),
            ImageFormat::Jpeg => {
                let is_frame =
                    |bytes: &[u8]| bytes[0] == 0xff && matches!(bytes[1], 0xc0..=0xc2 | 0xc9);
                let frame = file.windows(2).position(is_frame).expect("test: frame");
                (frame + 5, [(side as u16).to_be_bytes(); 2].concat())
            }
            ImageFormat::Gif if name == "GIF" => (6, [(side as u16).to_le_bytes(); 2].concat()),
            _ => continue,
        };
        file[at..at + bytes.len()].copy_from_slice(&bytes);
        if format == ImageFormat::Gif {
            // The picture has to be as large as the canvas; it is in front of the
            // last ten bytes of the descriptor.
            let start = file.iter().rposition(|&byte| byte == 0x2c);
            let start = start.expect("test: descriptor");
            file[start + 1..start + 5].fill(0);
            file[start + 5..start + 9].copy_from_slice(&bytes);
        }
        files.push((name, file));
    }
    files
}
