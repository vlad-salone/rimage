use std::{io::Read, marker::PhantomData};

use heifer::{FileTypeResult, Options};
use zune_core::colorspace::ColorSpace;
use zune_image::{errors::ImageErrors, image::Image, traits::DecoderTrait};

/// Checks whether `data` looks like a HEIC/HEIF file.
///
/// The generic `mif1` brand does not name a codec, so a file that also lists an
/// AVIF brand is left to the AVIF decoder.
pub fn is_heic(data: &[u8]) -> bool {
    if data.len() < 12 || &data[4..8] != b"ftyp" {
        return false;
    }

    let size = u32::from_be_bytes([data[0], data[1], data[2], data[3]]) as usize;
    let lists_avif = data[8..size.clamp(8, data.len())]
        .as_chunks::<4>()
        .0
        .iter()
        .any(|brand| brand == b"avif" || brand == b"avis");

    !lists_avif
        && matches!(
            heifer::check_file_type(data),
            FileTypeResult::Supported | FileTypeResult::MayBe
        )
}

/// Reads the raw EXIF data (a TIFF structure) of a HEIC file.
///
/// The orientation tag is removed, which EXIF defines as orientation 1: HEIC
/// stores the rotation in its container, [`HeicDecoder`] already applies it, and
/// most phones repeat it in EXIF, so keeping the tag would rotate the image twice.
pub fn read_exif(data: &[u8]) -> Result<Option<Vec<u8>>, ImageErrors> {
    const ORIENTATION: u16 = 0x0112;

    heifer::read_metadata(data)
        .map_err(decode_error)?
        .exif
        .map(|exif| heifer::strip_exif_tags(&exif, &[ORIENTATION]).map_err(decode_error))
        .transpose()
}

/// A HEIC decoder
///
/// Rotation, mirroring and cropping stored in the container are applied, and
/// 10/12-bit sources are converted to 8-bit output.
pub struct HeicDecoder<R: Read> {
    inner: Vec<u8>,
    dimensions: Option<(usize, usize)>,
    colorspace: ColorSpace,
    phantom: PhantomData<R>,
}

impl<R: Read> HeicDecoder<R> {
    /// Create a new heic decoder that reads data from `source`
    pub fn try_new(mut source: R) -> Result<HeicDecoder<R>, ImageErrors> {
        let mut buf = Vec::new();
        source.read_to_end(&mut buf)?;

        Ok(HeicDecoder {
            inner: buf,
            dimensions: None,
            colorspace: ColorSpace::Unknown,
            phantom: PhantomData,
        })
    }
}

impl<R> DecoderTrait for HeicDecoder<R>
where
    R: Read,
{
    fn decode(&mut self) -> Result<Image, ImageErrors> {
        // heifer refuses images above 2^28 pixels by default, before allocating them.
        let options = Options::new()
            .with_max_threads(if cfg!(feature = "threads") { 0 } else { 1 })
            .with_fallback_to_coded_color(true);

        // Only an RGB profile describes the decoded pixels. Without one the colours may be
        // described by the container alone, which the output cannot carry: convert to sRGB.
        // Unreadable metadata is not a reason to refuse the picture.
        let icc = heifer::read_metadata(&self.inner)
            .ok()
            .and_then(|metadata| metadata.icc_profile)
            .filter(|icc| icc.get(16..20) == Some(b"RGB "));

        let decoded = if icc.is_some() {
            heifer::decode_rgba8(&self.inner, &options)
        } else {
            heifer::decode_srgb_rgba8(&self.inner, &options)
        }
        .map_err(decode_error)?;

        let (width, height) = (decoded.width as usize, decoded.height as usize);
        self.dimensions = Some((width, height));

        let (pixels, colorspace) = if decoded.has_alpha {
            (decoded.data, ColorSpace::RGBA)
        } else {
            (decoded.into_rgb8(), ColorSpace::RGB)
        };
        self.colorspace = colorspace;

        let mut image = Image::from_u8(&pixels, width, height, colorspace);
        if let Some(icc) = icc {
            image.metadata_mut().set_icc_chunk(icc);
        }

        Ok(image)
    }

    fn dimensions(&self) -> Option<(usize, usize)> {
        self.dimensions
    }

    fn out_colorspace(&self) -> ColorSpace {
        self.colorspace
    }

    fn name(&self) -> &'static str {
        "heic-decoder (heifer)"
    }
}

fn decode_error(err: impl std::fmt::Display) -> ImageErrors {
    ImageErrors::ImageDecodeErrors(format!("heic: {err}"))
}

#[cfg(test)]
mod tests;
