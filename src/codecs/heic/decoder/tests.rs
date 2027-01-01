use std::fs;

use heifer::{Exif, MetadataAction, MetadataPatch};

use super::*;

const RED: [u8; 4] = [255, 0, 0, 255];
const GREEN: [u8; 4] = [0, 255, 0, 255];
const BLUE: [u8; 4] = [0, 0, 255, 255];
const WHITE: [u8; 4] = [255, 255, 255, 255];

fn read(name: &str) -> Vec<u8> {
    fs::read(format!("tests/files/heic/{name}.heic")).unwrap()
}

fn decode(data: &[u8]) -> Result<Image, ImageErrors> {
    Image::from_decoder(HeicDecoder::try_new(data)?)
}

/// Compares the middle of the four quarters: top left, top right, bottom left, bottom right.
fn assert_quarters(image: &Image, expected: [[u8; 4]; 4]) {
    let (width, height) = image.dimensions();
    let components = image.colorspace().num_components();
    let pixels = &image.flatten_to_u8()[0];

    for (quarter, expected) in expected.iter().enumerate() {
        let x = width / 4 + (quarter % 2) * width / 2;
        let y = height / 4 + (quarter / 2) * height / 2;
        let pixel = &pixels[(y * width + x) * components..][..components];

        assert!(
            pixel.iter().zip(expected).all(|(a, b)| a.abs_diff(*b) <= 6),
            "quarter {quarter}: expected {expected:?}, got {pixel:?}"
        );
    }
}

#[test]
fn applies_the_rotation_of_the_container() {
    let image = decode(&read("rotated")).unwrap();

    assert_eq!(image.dimensions(), (64, 96));
    assert_eq!(image.colorspace(), ColorSpace::RGB);
    assert_quarters(&image, [BLUE, RED, WHITE, GREEN]);
}

#[test]
fn applies_the_mirroring_of_the_container() {
    let image = decode(&read("mirrored")).unwrap();

    assert_eq!(image.dimensions(), (64, 96));
    assert_quarters(&image, [RED, BLUE, GREEN, WHITE]);
}

#[test]
fn keeps_transparency() {
    let image = decode(&read("alpha")).unwrap();
    let half = |[r, g, b, _]: [u8; 4]| [r, g, b, 128];

    assert_eq!(image.dimensions(), (96, 64));
    assert_eq!(image.colorspace(), ColorSpace::RGBA);
    assert_quarters(&image, [half(RED), GREEN, half(BLUE), WHITE]);
}

#[test]
fn converts_10_bit_to_8_bit() {
    let data = read("10bit");
    assert_eq!(heifer::read_info(&data).unwrap().bit_depth, 10);

    let image = decode(&data).unwrap();

    assert_eq!(image.dimensions(), (96, 64));
    assert_eq!(image.depth(), zune_core::bit_depth::BitDepth::Eight);
    assert_quarters(&image, [RED, GREEN, BLUE, WHITE]);
}

#[test]
fn keeps_the_icc_profile() {
    let profile = fs::read("tests/files/icc/tinysrgb.icc").unwrap();
    let image = decode(&read("rotated")).unwrap();

    assert_eq!(image.metadata().icc_chunk(), Some(&profile));
}

#[test]
fn exif_loses_its_orientation_only() {
    let data = read("rotated");
    let before = heifer::read_metadata(&data).unwrap();
    assert_eq!(before.exif_fields().unwrap().orientation(), Some(6));

    let after = read_exif(&data).unwrap().unwrap();
    let after = Exif::parse(&after).unwrap();

    assert_eq!(after.orientation(), None);
    assert_eq!(after.make(), Some("rimage"));
}

/// Broken metadata must cost the metadata, not the picture.
#[test]
fn unreadable_exif_does_not_prevent_decoding() {
    let patch = MetadataPatch::new().with_exif(MetadataAction::Replace(b"II*\0\xFF\xFF\xFF\xFF"));
    let data = heifer::remux_metadata(&read("rotated"), &patch).unwrap();

    assert!(read_exif(&data).is_err());
    assert_eq!(decode(&data).unwrap().dimensions(), (64, 96));
}

/// The release profile aborts on panic, so a damaged file must return an error
/// or a picture, whatever is damaged. A cut file never returns half a picture.
#[test]
fn damaged_files_do_not_panic() {
    for name in ["rotated", "mirrored", "alpha", "10bit"] {
        let data = read(name);
        let whole = decode(&data).unwrap().flatten_to_u8();

        for len in 0..data.len() {
            let _ = read_exif(&data[..len]);
            if let Ok(image) = decode(&data[..len]) {
                assert!(image.flatten_to_u8() == whole, "{name}: cut at {len}");
            }
        }

        for at in 0..data.len() {
            let mut damaged = data.clone();
            damaged[at] ^= 0xFF;
            let _ = read_exif(&damaged);
            let _ = decode(&damaged);
        }
    }
}

#[test]
fn only_heic_files_are_recognised() {
    assert!(is_heic(&read("rotated")));
    assert!(is_heic(b"\0\0\0\x14ftypmif1\0\0\0\0heic"));

    assert!(!is_heic(&fs::read("tests/files/avif/f1t.avif").unwrap()));
    assert!(!is_heic(b"\0\0\0\x14ftypmif1\0\0\0\0avif"));
    assert!(!is_heic(b"\0\0\0\x14ftypisom\0\0\0\0mp42"));
    assert!(!is_heic(&fs::read("tests/files/jpg/f1t.jpg").unwrap()));
    assert!(!is_heic(b"not an image"));
    assert!(!is_heic(b""));
}
