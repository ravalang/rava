//! Complete encoded image validation with shared immutable storage.
mod png_validation;
mod webp_validation;
use std::{io::Cursor, num::NonZeroU64, sync::Arc};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ImageIssue {
    UnsupportedFormat,
    Damaged,
    TooLarge,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ImageFormat {
    Png,
    Jpeg,
    Gif,
    Webp,
}
impl ImageFormat {
    pub fn media_type(self) -> &'static str {
        match self {
            Self::Png => "image/png",
            Self::Jpeg => "image/jpeg",
            Self::Gif => "image/gif",
            Self::Webp => "image/webp",
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ImageInfo {
    pub format: ImageFormat,
    pub width: u32,
    pub height: u32,
    pub frames: u32,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Image {
    encoded: Arc<[u8]>,
    info: ImageInfo,
}
impl Image {
    pub fn encoded(&self) -> &Arc<[u8]> {
        &self.encoded
    }
    pub fn info(&self) -> &ImageInfo {
        &self.info
    }
    pub fn media_type(&self) -> &'static str {
        self.info.format.media_type()
    }
}
#[derive(Clone, Copy, Debug)]
pub struct ImageLimits {
    pub encoded_bytes: usize,
    pub working_bytes: usize,
    /// Canvas pixels across frames and JPEG scans.
    pub pixels: u64,
    pub frames: u32,
}
impl Default for ImageLimits {
    fn default() -> Self {
        Self {
            encoded_bytes: 20 * 1024 * 1024,
            working_bytes: 64 * 1024 * 1024,
            pixels: 32_000_000,
            frames: 256,
        }
    }
}
impl ImageLimits {
    pub fn from_lookup(
        mut get: impl FnMut(
            &str,
            u64,
        )
            -> Result<u64, rava_source::diagnostic::configuration::ConfigurationError>,
    ) -> Result<Self, rava_source::diagnostic::configuration::ConfigurationError> {
        use rava_source::diagnostic::configuration::{self as c, Origin};
        let mut result = Self::default();
        for (name, field) in [
            ("RAVA_MAX_IMAGE_ENCODED_BYTES", &mut result.encoded_bytes),
            ("RAVA_MAX_IMAGE_WORKING_BYTES", &mut result.working_bytes),
        ] {
            let default = *field as u64;
            *field = c::bounded(
                name,
                get(name, default)?,
                1,
                usize::MAX as u64,
                Origin::Environment,
            )? as usize;
        }
        result.pixels = c::bounded(
            "RAVA_MAX_IMAGE_PIXELS",
            get("RAVA_MAX_IMAGE_PIXELS", result.pixels)?,
            1,
            u64::MAX,
            Origin::Environment,
        )?;
        result.frames = c::bounded(
            "RAVA_MAX_IMAGE_FRAMES",
            get("RAVA_MAX_IMAGE_FRAMES", u64::from(result.frames))?,
            1,
            u64::from(u32::MAX),
            Origin::Environment,
        )? as u32;
        Ok(result)
    }
    fn dimensions(&self, width: u32, height: u32, passes: u32) -> Result<(), ImageIssue> {
        if width == 0 || height == 0 || passes == 0 {
            return Err(ImageIssue::Damaged);
        }
        if u128::from(width) * u128::from(height) * u128::from(passes) > u128::from(self.pixels) {
            return Err(ImageIssue::TooLarge);
        }
        Ok(())
    }
}

fn take(bytes: &[u8], start: usize, length: usize) -> Result<&[u8], ImageIssue> {
    bytes
        .get(start..start.checked_add(length).ok_or(ImageIssue::Damaged)?)
        .ok_or(ImageIssue::Damaged)
}
fn be(bytes: &[u8], at: usize, length: usize) -> Result<u32, ImageIssue> {
    Ok(take(bytes, at, length)?
        .iter()
        .fold(0, |n, b| (n << 8) | u32::from(*b)))
}
fn le(bytes: &[u8], at: usize, length: usize) -> Result<u32, ImageIssue> {
    Ok(take(bytes, at, length)?
        .iter()
        .rev()
        .fold(0, |n, b| (n << 8) | u32::from(*b)))
}
fn buffer(size: usize, maximum: usize) -> Result<Vec<u8>, ImageIssue> {
    if size > maximum {
        return Err(ImageIssue::TooLarge);
    }
    let mut bytes = Vec::new();
    bytes
        .try_reserve_exact(size)
        .map_err(|_| ImageIssue::TooLarge)?;
    bytes.resize(size, 0);
    Ok(bytes)
}

/// Validate the complete image before retaining a second owner of its encoded bytes.
pub fn decode_image(encoded: Arc<[u8]>, limits: &ImageLimits) -> Result<Image, ImageIssue> {
    use ImageIssue::*;
    if encoded.len() > limits.encoded_bytes
        || encoded.len().saturating_mul(2).saturating_add(262_144) > limits.working_bytes
    {
        return Err(TooLarge);
    }
    let bytes = &*encoded;
    let info = if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        png(bytes, limits)?
    } else if bytes.starts_with(&[0xff, 0xd8]) {
        jpeg(bytes, limits)?
    } else if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        gif(bytes, limits)?
    } else if bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP") {
        webp(bytes, limits)?
    } else {
        return Err(if bytes.is_empty() {
            Damaged
        } else {
            UnsupportedFormat
        });
    };
    Ok(Image { encoded, info })
}

fn png(bytes: &[u8], limits: &ImageLimits) -> Result<ImageInfo, ImageIssue> {
    use ImageIssue::*;
    let (width, height, frames) = png_validation::validate(bytes, limits)?;
    let allowance = limits
        .working_bytes
        .saturating_sub(bytes.len() * 2 + 262_144)
        / 2;
    let mut options = png::DecodeOptions::default();
    options.set_ignore_adler32(false);
    options.set_skip_ancillary_crc_failures(false);
    let mut decoder = png::Decoder::new_with_options(Cursor::new(bytes), options);
    decoder.set_limits(png::Limits { bytes: allowance });
    decoder.set_ignore_text_chunk(true);
    decoder.set_ignore_iccp_chunk(true);
    let mut reader = decoder.read_info().map_err(png_error)?;
    let actual_frames = match reader.info().animation_control {
        None => 1,
        Some(animation) => animation
            .num_frames
            .checked_add(u32::from(reader.info().frame_control.is_none()))
            .ok_or(TooLarge)?,
    };
    if actual_frames != frames {
        return Err(Damaged);
    }
    if actual_frames > limits.frames {
        return Err(TooLarge);
    }
    limits.dimensions(width, height, actual_frames)?;
    let mut output = buffer(reader.output_buffer_size().ok_or(TooLarge)?, allowance)?;
    for _ in 0..actual_frames {
        reader.next_frame(&mut output).map_err(png_error)?;
    }
    reader.finish().map_err(png_error)?;
    Ok(ImageInfo {
        format: ImageFormat::Png,
        width,
        height,
        frames: actual_frames,
    })
}

fn jpeg(bytes: &[u8], limits: &ImageLimits) -> Result<ImageInfo, ImageIssue> {
    use ImageIssue::*;
    let (mut at, mut dimensions, mut scans, mut ended) = (2usize, None, 0u32, false);
    let mut components = [(1u32, 1u32); 4];
    let mut component_count = 0usize;
    let mut full_coefficients = false;
    while at < bytes.len() {
        if bytes[at] != 0xff {
            return Err(Damaged);
        }
        while bytes.get(at) == Some(&0xff) {
            at += 1;
        }
        let marker = *bytes.get(at).ok_or(Damaged)?;
        at += 1;
        if marker == 0xd9 {
            ended = true;
            break;
        }
        if matches!(marker, 0x00 | 0xd8 | 0xd0..=0xd7) {
            return Err(Damaged);
        }
        if marker == 0x01 {
            continue;
        }
        let length = be(bytes, at, 2)? as usize;
        if length < 2 {
            return Err(Damaged);
        }
        take(bytes, at, length)?;
        if matches!(marker, 0xc0..=0xc3 | 0xc5..=0xc7 | 0xc9..=0xcb | 0xcd..=0xcf) {
            if length < 8 {
                return Err(Damaged);
            }
            if !matches!(marker, 0xc0..=0xc2) {
                return Err(UnsupportedFormat);
            }
            component_count = usize::from(bytes[at + 7]);
            if !(1..=4).contains(&component_count) || length != 8 + component_count * 3 {
                return Err(Damaged);
            }
            for (i, component) in components[..component_count].iter_mut().enumerate() {
                let sampling = bytes[at + 9 + i * 3];
                *component = (u32::from(sampling >> 4), u32::from(sampling & 15));
                if !(1..=4).contains(&component.0) || !(1..=4).contains(&component.1) {
                    return Err(Damaged);
                }
            }
            full_coefficients = marker == 0xc2;
            let size = (be(bytes, at + 5, 2)?, be(bytes, at + 3, 2)?);
            limits.dimensions(size.0, size.1, 1)?;
            if dimensions.replace(size).is_some() {
                return Err(UnsupportedFormat);
            }
        }
        if marker == 0xda {
            if length < 6 || component_count == 0 {
                return Err(Damaged);
            }
            let scan_components = usize::from(bytes[at + 2]);
            if scan_components == 0
                || scan_components > component_count
                || length != 6 + 2 * scan_components
            {
                return Err(Damaged);
            }
            full_coefficients |= scans == 0 && scan_components != component_count;
        }
        at += length;
        if marker == 0xda {
            scans = scans.checked_add(1).ok_or(TooLarge)?;
            let (w, h) = dimensions.ok_or(Damaged)?;
            limits.dimensions(w, h, scans)?;
            while at < bytes.len() {
                if bytes[at] != 0xff {
                    at += 1;
                    continue;
                }
                let mut next = at + 1;
                while bytes.get(next) == Some(&0xff) {
                    next += 1;
                }
                match bytes.get(next) {
                    Some(0x00 | 0xd0..=0xd7) => at = next + 1,
                    Some(_) => break,
                    None => return Err(Damaged),
                }
            }
        }
    }
    if !ended || at != bytes.len() || scans == 0 {
        return Err(Damaged);
    }
    let (width, height) = dimensions.ok_or(Damaged)?;
    let selected = &components[..component_count];
    let max_h = selected.iter().map(|c| c.0).max().ok_or(Damaged)?;
    let max_v = selected.iter().map(|c| c.1).max().ok_or(Damaged)?;
    let columns = u128::from(width.div_ceil(max_h * 8));
    let rows = u128::from(height.div_ceil(max_v * 8));
    let row_stride: u128 = selected.iter().map(|c| u128::from(c.0) * columns * 8).sum();
    let coefficients: u128 = if full_coefficients {
        selected
            .iter()
            .map(|c| u128::from(c.0 * c.1) * columns * rows * 128)
            .sum()
    } else {
        0
    };
    // Four output channels, bounded component/upsampling rows, and full i16
    // coefficients only for progressive or separate-component scans.
    let working = u128::from(width) * u128::from(height) * 4
        + row_stride * 512
        + coefficients
        + bytes.len() as u128 * 2
        + 2_097_152;
    if working > limits.working_bytes as u128 {
        return Err(TooLarge);
    }
    let options = zune_core::options::DecoderOptions::default()
        .set_strict_mode(true)
        .jpeg_set_max_scans(scans as usize)
        .set_max_width(width as usize)
        .set_max_height(height as usize);
    let mut decoder = zune_jpeg::JpegDecoder::new_with_options(
        zune_core::bytestream::ZCursor::new(bytes),
        options,
    );
    decoder.decode_headers().map_err(jpeg_error)?;
    let info = decoder.info().ok_or(Damaged)?;
    if (u32::from(info.width), u32::from(info.height)) != (width, height) {
        return Err(Damaged);
    }
    let mut output = buffer(
        decoder.output_buffer_size().ok_or(Damaged)?,
        limits.working_bytes / 2,
    )?;
    decoder.decode_into(&mut output).map_err(jpeg_error)?;
    Ok(ImageInfo {
        format: ImageFormat::Jpeg,
        width,
        height,
        frames: 1,
    })
}

fn gif(bytes: &[u8], limits: &ImageLimits) -> Result<ImageInfo, ImageIssue> {
    use ImageIssue::*;
    let header = take(bytes, 0, 13)?;
    let (width, height) = (le(bytes, 6, 2)?, le(bytes, 8, 2)?);
    limits.dimensions(width, height, 1)?;
    let palette = |packed: u8| {
        if packed & 128 != 0 {
            3usize << ((packed & 7) + 1)
        } else {
            0
        }
    };
    let mut at = 13 + palette(header[10]);
    take(bytes, 0, at)?;
    let (mut frames, mut ended) = (0u32, false);
    while at < bytes.len() {
        let block = bytes[at];
        at += 1;
        match block {
            0x3b => {
                ended = true;
                break;
            }
            0x21 => {
                take(bytes, at, 1)?;
                at += 1;
            }
            0x2c => {
                let descriptor = take(bytes, at, 9)?;
                let (x, y, w, h) = (
                    le(descriptor, 0, 2)?,
                    le(descriptor, 2, 2)?,
                    le(descriptor, 4, 2)?,
                    le(descriptor, 6, 2)?,
                );
                if w == 0 || h == 0 || x + w > width || y + h > height {
                    return Err(Damaged);
                }
                at += 9 + palette(descriptor[8]);
                let code_size = *bytes.get(at).ok_or(Damaged)?;
                if !(2..=8).contains(&code_size) {
                    return Err(Damaged);
                }
                at += 1;
                frames = frames.checked_add(1).ok_or(TooLarge)?;
                if frames > limits.frames {
                    return Err(TooLarge);
                }
                limits.dimensions(width, height, frames)?;
            }
            _ => return Err(Damaged),
        }
        loop {
            let size = *bytes.get(at).ok_or(Damaged)? as usize;
            at += 1;
            take(bytes, at, size)?;
            at += size;
            if size == 0 {
                break;
            }
        }
    }
    if !ended || at != bytes.len() || frames == 0 {
        return Err(Damaged);
    }
    let allowance = limits
        .working_bytes
        .saturating_sub(bytes.len() * 2 + 262_144)
        / 2;
    let mut options = gif::DecodeOptions::new();
    options.check_frame_consistency(true);
    options.check_lzw_end_code(true);
    options.set_memory_limit(gif::MemoryLimit::Bytes(
        NonZeroU64::new(allowance as u64).ok_or(TooLarge)?,
    ));
    let mut decoder = options.read_info(Cursor::new(bytes)).map_err(gif_error)?;
    let global_colors = decoder
        .global_palette()
        .map_or(0, |palette| palette.len() / 3);
    let mut decoded = 0;
    while let Some(frame) = decoder.read_next_frame().map_err(gif_error)? {
        let colors = frame
            .palette
            .as_ref()
            .map_or(global_colors, |palette| palette.len() / 3);
        if frame
            .buffer
            .iter()
            .any(|index| Some(*index) != frame.transparent && usize::from(*index) >= colors)
        {
            return Err(Damaged);
        }
        decoded += 1;
        if decoded > frames {
            return Err(Damaged);
        }
    }
    if decoded != frames {
        return Err(Damaged);
    }
    Ok(ImageInfo {
        format: ImageFormat::Gif,
        width,
        height,
        frames,
    })
}

fn webp(bytes: &[u8], limits: &ImageLimits) -> Result<ImageInfo, ImageIssue> {
    use ImageIssue::*;
    let admitted = webp_validation::validate(bytes, limits)?;
    let (width, height, frames) = (admitted.width, admitted.height, admitted.frames);
    let mut decoder = image_webp::WebPDecoder::new(Cursor::new(bytes)).map_err(webp_error)?;
    decoder.set_memory_limit(limits.working_bytes);
    decoder.set_huffman_memory_limit(admitted.huffman_bytes);
    if decoder.dimensions() != (width, height) || decoder.num_frames().max(1) != frames {
        return Err(Damaged);
    }
    let mut output = buffer(
        decoder.output_buffer_size().ok_or(TooLarge)?,
        limits.working_bytes,
    )?;
    if decoder.is_animated() {
        for _ in 0..frames {
            decoder.read_frame(&mut output).map_err(webp_error)?;
        }
    } else {
        decoder.read_image(&mut output).map_err(webp_error)?;
    }
    Ok(ImageInfo {
        format: ImageFormat::Webp,
        width,
        height,
        frames,
    })
}

fn png_error(error: png::DecodingError) -> ImageIssue {
    match error {
        png::DecodingError::LimitsExceeded => ImageIssue::TooLarge,
        _ => ImageIssue::Damaged,
    }
}
fn gif_error(error: gif::DecodingError) -> ImageIssue {
    match error {
        gif::DecodingError::MemoryLimit | gif::DecodingError::OutOfMemory => ImageIssue::TooLarge,
        _ => ImageIssue::Damaged,
    }
}
fn jpeg_error(error: zune_jpeg::errors::DecodeErrors) -> ImageIssue {
    match error {
        zune_jpeg::errors::DecodeErrors::Unsupported(_) => ImageIssue::UnsupportedFormat,
        _ => ImageIssue::Damaged,
    }
}
fn webp_error(error: image_webp::DecodingError) -> ImageIssue {
    match error {
        image_webp::DecodingError::MemoryLimitExceeded => ImageIssue::TooLarge,
        _ => ImageIssue::Damaged,
    }
}
