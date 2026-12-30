use fast_image_resize as fr;
pub use fast_image_resize::{FilterType, ResizeAlg};
use zune_core::bit_depth::BitType;
use zune_image::{
    channel::Channel,
    errors::{ImageErrors, ImageOperationsErrors},
    image::Image,
    traits::OperationsTrait,
};

/// Resize an image to a new dimensions
/// using the resize algorithm specified
pub struct Resize {
    new_dimensions: (usize, usize),
    algorithm: fr::ResizeAlg,
}

impl Resize {
    /// Create a new resize operation
    ///
    /// # Argument
    /// - width: The new image width
    /// - height: The new image height.
    /// - algorithm: The resize algorithm to use
    #[must_use]
    pub fn new(width: usize, height: usize, algorithm: fr::ResizeAlg) -> Self {
        Self {
            new_dimensions: (width, height),
            algorithm,
        }
    }
}

impl OperationsTrait for Resize {
    fn name(&self) -> &'static str {
        "fast resize"
    }

    fn execute_impl(&self, image: &mut Image) -> Result<(), ImageErrors> {
        let (src_width, src_height) = image.dimensions();
        let (dst_width, dst_height) = self.new_dimensions;
        if (dst_height == 0) || (dst_width == 0) {
            return Err(ImageErrors::OperationsError(
                ImageOperationsErrors::Generic("Width or Height cannot be 0"),
            ));
        }

        let src_width = u32::try_from(src_width).map_err(|_| {
            ImageOperationsErrors::Generic("Source width exceeds the resize backend limit")
        })?;
        let src_height = u32::try_from(src_height).map_err(|_| {
            ImageOperationsErrors::Generic("Source height exceeds the resize backend limit")
        })?;
        let dst_width_u32 = u32::try_from(dst_width).map_err(|_| {
            ImageOperationsErrors::Generic("Destination width exceeds the resize backend limit")
        })?;
        let dst_height_u32 = u32::try_from(dst_height).map_err(|_| {
            ImageOperationsErrors::Generic("Destination height exceeds the resize backend limit")
        })?;

        let depth = image.depth().bit_type();
        let new_length = dst_width
            .checked_mul(dst_height)
            .and_then(|pixels| pixels.checked_mul(image.depth().size_of()))
            .ok_or(ImageOperationsErrors::Generic(
                "Destination image allocation size overflow",
            ))?;

        #[cfg(feature = "threads")]
        std::thread::scope(|f| {
            let mut errors = vec![];

            for old_channel in image.channels_mut(false) {
                let result = f.spawn(|| {
                    use fast_image_resize::ResizeOptions;

                    let mut new_channel = Channel::new_with_bit_type(new_length, depth);

                    // `as_bytes_mut` exposes the channel data as a mutable byte
                    // slice for the resize operation; each channel is processed in its
                    // own thread so there is no aliasing across threads.
                    let src_image = fr::images::Image::from_slice_u8(
                        src_width,
                        src_height,
                        old_channel.as_bytes_mut(),
                        match depth {
                            BitType::U8 => fr::PixelType::U8,
                            BitType::U16 => fr::PixelType::U16,
                            BitType::F32 => fr::PixelType::F32,

                            d => {
                                return Err(ImageErrors::ImageOperationNotImplemented("resize", d));
                            }
                        },
                    )
                    .map_err(|e| ImageOperationsErrors::GenericString(e.to_string()))?;

                    let mut dst_image = fr::images::Image::new(
                        dst_width_u32,
                        dst_height_u32,
                        src_image.pixel_type(),
                    );

                    let mut resizer = fr::Resizer::new();

                    resizer
                        .resize(
                            &src_image,
                            &mut dst_image,
                            Some(&ResizeOptions {
                                algorithm: self.algorithm,
                                ..ResizeOptions::default()
                            }),
                        )
                        .map_err(|e| ImageOperationsErrors::GenericString(e.to_string()))?;

                    // dst_image.buffer() contains exactly the resized output with
                    // the same byte length as new_channel (dst_width * dst_height * pixel_size).
                    new_channel
                        .as_bytes_mut()
                        .copy_from_slice(dst_image.buffer());

                    *old_channel = new_channel;
                    Ok(())
                });
                errors.push(result);
            }

            errors
                .into_iter()
                .map(|result| {
                    result.join().map_err(|_| {
                        ImageErrors::OperationsError(ImageOperationsErrors::Generic(
                            "Resize worker panicked",
                        ))
                    })?
                })
                .collect::<Result<Vec<()>, ImageErrors>>()
        })?;

        #[cfg(not(feature = "threads"))]
        for old_channel in image.channels_mut(false) {
            let mut new_channel = Channel::new_with_bit_type(new_length, depth);

            // `as_bytes_mut` exposes the channel data as a mutable byte
            // slice consumed by from_slice_u8 for source data. The reference is used only within
            // this iteration and old_channel is replaced before the next one.
            let src_image = fr::images::Image::from_slice_u8(
                src_width,
                src_height,
                old_channel.as_bytes_mut(),
                match depth {
                    BitType::U8 => fr::PixelType::U8,
                    BitType::U16 => fr::PixelType::U16,
                    BitType::F32 => fr::PixelType::F32,

                    d => return Err(ImageErrors::ImageOperationNotImplemented("resize", d)),
                },
            )
            .map_err(|e| ImageOperationsErrors::GenericString(e.to_string()))?;

            let mut dst_image =
                fr::images::Image::new(dst_width_u32, dst_height_u32, src_image.pixel_type());

            let mut resizer = fr::Resizer::new();

            resizer
                .resize(
                    &src_image,
                    &mut dst_image,
                    Some(&fr::ResizeOptions {
                        algorithm: self.algorithm,
                        ..fr::ResizeOptions::default()
                    }),
                )
                .map_err(|e| ImageOperationsErrors::GenericString(e.to_string()))?;

            // new_channel was allocated with new_length bytes.
            // dst_image.buffer() has exactly the same length.
            new_channel
                .as_bytes_mut()
                .copy_from_slice(dst_image.buffer());

            *old_channel = new_channel;
        }

        image.set_dimensions(dst_width, dst_height);

        Ok(())
    }

    fn supported_types(&self) -> &'static [BitType] {
        &[BitType::U8, BitType::U16, BitType::F32]
    }
}

#[cfg(test)]
mod tests;
