//! End-to-end tests for HEIC input.
//!
//! These only compile when the binary is built (`--features build-binary`),
//! because `CARGO_BIN_EXE_rimage` is only defined then.

#![cfg(all(feature = "build-binary", feature = "heic"))]

use std::{
    fs,
    path::PathBuf,
    process::{Command, Output},
};

use heifer::{Exif, MetadataAction, MetadataPatch};
use little_exif::{exif_tag::ExifTag, metadata::Metadata};
use zune_image::image::Image;

/// An empty directory for one test.
fn scratch(test: &str) -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(format!("target/tmp-heic-{test}"));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(dir.join("out")).unwrap();
    dir
}

fn fixture(name: &str) -> Vec<u8> {
    fs::read(format!(
        "{}/tests/files/heic/{name}.heic",
        env!("CARGO_MANIFEST_DIR")
    ))
    .unwrap()
}

fn with_exif(tiff: &[u8]) -> Vec<u8> {
    let patch = MetadataPatch::new().with_exif(MetadataAction::Replace(tiff));
    heifer::remux_metadata(&fixture("rotated"), &patch).unwrap()
}

/// Little-endian EXIF with an orientation and a `SceneType` of the given TIFF type.
fn exif(orientation: u16, scene_type: u16, padding: usize) -> Vec<u8> {
    let entry = |tag: u16, kind: u16, value: u32| {
        let mut entry = Vec::new();
        entry.extend(tag.to_le_bytes());
        entry.extend(kind.to_le_bytes());
        entry.extend(1u32.to_le_bytes());
        entry.extend(value.to_le_bytes());
        entry
    };

    let mut tiff = b"II*\0\x08\0\0\0".to_vec();
    tiff.extend(2u16.to_le_bytes());
    tiff.extend(entry(0x0112, 3, orientation.into()));
    tiff.extend(entry(0x8769, 4, 38)); // offset of the Exif IFD, right below
    tiff.extend(0u32.to_le_bytes());
    tiff.extend(1u16.to_le_bytes());
    tiff.extend(entry(0xA301, scene_type, 1));
    tiff.extend(0u32.to_le_bytes());
    tiff.resize(tiff.len() + padding, 0);
    tiff
}

fn rimage(dir: &std::path::Path, codec: &str, name: &str, data: &[u8]) -> Output {
    let input = dir.join(name);
    fs::write(&input, data).unwrap();

    Command::new(env!("CARGO_BIN_EXE_rimage"))
        .arg(codec)
        .arg(&input)
        .arg("-d")
        .arg(dir.join("out"))
        .arg("--quiet")
        .output()
        .unwrap()
}

fn assert_success(output: &Output) {
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{}: {stderr}", output.status);
}

/// The EXIF segment of a JPEG file, as a TIFF structure.
fn jpeg_exif(jpeg: &[u8]) -> Option<&[u8]> {
    let (header, rest) = jpeg.split_at_checked(6)?;
    let len = u16::from_be_bytes([header[4], header[5]]) as usize;
    (header[2..4] == [0xFF, 0xE1])
        .then(|| rest[..len - 2].strip_prefix(b"Exif\0\0"))
        .flatten()
}

/// Whatever EXIF says about the orientation, the container decides, once, and the
/// output must not ask viewers to turn the picture again.
#[test]
fn the_picture_is_turned_once() {
    let dir = scratch("turned-once");

    for (case, data) in [
        ("agrees", with_exif(&exif(6, 7, 0))),
        ("disagrees", with_exif(&exif(3, 7, 0))),
        ("upright", with_exif(&exif(1, 7, 0))),
    ] {
        // JPEG gets the raw EXIF, PNG goes through little_exif, PPM carries none.
        for (codec, extension) in [("jpeg", "jpg"), ("png", "png"), ("ppm", "ppm")] {
            assert_success(&rimage(&dir, codec, &format!("{case}.heic"), &data));

            let output = dir.join(format!("out/{case}.{extension}"));
            let image = Image::open(&output).unwrap();
            assert_eq!(image.dimensions(), (64, 96), "{case} to {codec}");

            // The top left quarter is blue once the picture is upright.
            let components = image.colorspace().num_components();
            let pixel = image.flatten_to_u8()[0][(24 * 64 + 16) * components..][..3].to_vec();
            assert!(
                pixel[0] < 40 && pixel[1] < 40 && pixel[2] > 215,
                "{case} to {codec}: {pixel:?}"
            );
        }

        let jpeg = fs::read(dir.join(format!("out/{case}.jpg"))).unwrap();
        let exif = Exif::parse(jpeg_exif(&jpeg).unwrap()).unwrap();
        assert_eq!(exif.orientation(), None, "{case}");

        let png = Metadata::new_from_path(&dir.join(format!("out/{case}.png"))).unwrap();
        assert!(
            png.get_tag(&ExifTag::Orientation(vec![])).next().is_none(),
            "{case}"
        );
        assert!(
            png.get_tag(&ExifTag::SceneType(vec![])).next().is_some(),
            "{case}: the other tags must be kept"
        );
    }

    let _ = fs::remove_dir_all(&dir);
}

/// Some Xiaomi phones write `SceneType` as BYTE instead of UNDEFINED, which
/// `little_exif` refuses.
#[test]
fn exif_that_little_exif_rejects_is_copied_to_jpeg() {
    let dir = scratch("rejected-exif");
    let original = exif(1, 1, 0);
    let input = dir.join("phone.heic");

    assert_success(&rimage(&dir, "jpeg", "phone.heic", &with_exif(&original)));
    assert!(Metadata::new_from_path(&input).is_err());

    let jpeg = fs::read(dir.join("out/phone.jpg")).unwrap();
    let expected = heifer::strip_exif_tags(&original, &[0x0112]).unwrap();
    assert_eq!(jpeg_exif(&jpeg), Some(expected.as_slice()));

    let _ = fs::remove_dir_all(&dir);
}

/// A JPEG segment holds 64 KiB, an EXIF item in HEIC has no such limit.
#[test]
fn exif_too_large_for_jpeg_is_dropped_with_a_warning() {
    let dir = scratch("large-exif");

    let output = rimage(&dir, "jpeg", "large.heic", &with_exif(&exif(1, 7, 70_000)));

    assert_success(&output);
    assert!(String::from_utf8_lossy(&output.stderr).contains("too large for a JPEG"));
    let jpeg = fs::read(dir.join("out/large.jpg")).unwrap();
    assert_eq!(jpeg_exif(&jpeg), None);

    let _ = fs::remove_dir_all(&dir);
}

/// HEIC files are often named `.jpg`.
#[test]
fn a_heic_file_named_jpg_is_converted() {
    let dir = scratch("named-jpg");

    assert_success(&rimage(&dir, "png", "photo.jpg", &fixture("rotated")));

    let image = Image::open(dir.join("out/photo.png")).unwrap();
    assert_eq!(image.dimensions(), (64, 96));

    let _ = fs::remove_dir_all(&dir);
}

/// The name must not cost another format the metadata it keeps under its own name.
#[test]
fn a_png_file_named_heic_keeps_its_exif() {
    let dir = scratch("png-named-heic");
    let source = dir.join("source.png");
    let png = format!("{}/tests/files/png/f1t.png", env!("CARGO_MANIFEST_DIR"));
    fs::copy(png, &source).unwrap();
    let mut metadata = Metadata::new();
    metadata.set_tag(ExifTag::Make("rimage".to_string()));
    metadata.write_to_file(&source).unwrap();

    assert_success(&rimage(&dir, "png", "a.heic", &fs::read(&source).unwrap()));

    let copied = Metadata::new_from_path(&dir.join("out/a.png")).unwrap();
    assert!(
        copied
            .get_tag(&ExifTag::Make(String::new()))
            .next()
            .is_some()
    );

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn broken_files_are_input_errors_and_leave_no_output() {
    let dir = scratch("broken");
    let data = fixture("rotated");
    let mut corrupted = data.clone();
    let meta = data.windows(4).position(|name| name == b"hvcC").unwrap();
    corrupted[meta + 4..meta + 40].fill(0xFF);

    for (name, data) in [
        ("empty.heic", &b""[..]),
        ("text.heic", b"this is not a HEIC file"),
        ("truncated.heic", &data[..data.len() / 2]),
        ("corrupted.heic", &corrupted),
    ] {
        let output = rimage(&dir, "jpeg", name, data);
        let stderr = String::from_utf8_lossy(&output.stderr);

        assert_eq!(output.status.code(), Some(3), "{name}: {stderr}");
        assert!(stderr.contains("heic: "), "{name}: {stderr}");
    }
    assert_eq!(fs::read_dir(dir.join("out")).unwrap().count(), 0);

    let _ = fs::remove_dir_all(&dir);
}
