//! Container admission for every WebP frame before decoder allocation.
use super::{ImageIssue, ImageLimits, le, take};
use ImageIssue::{Damaged, TooLarge};

fn chunk<'a>(bytes: &'a [u8], at: &mut usize) -> Result<(&'a [u8], &'a [u8]), ImageIssue> {
    let tag = take(bytes, *at, 4)?;
    let size = le(bytes, *at + 4, 4)? as usize;
    let data = take(bytes, *at + 8, size)?;
    let end = at
        .checked_add(8)
        .and_then(|n| n.checked_add(size))
        .ok_or(Damaged)?;
    if size & 1 != 0 && take(bytes, end, 1)? != [0] {
        return Err(Damaged);
    }
    *at = end.checked_add(size & 1).ok_or(Damaged)?;
    Ok((tag, data))
}

fn image_size(tag: &[u8], data: &[u8]) -> Result<(u32, u32, bool), ImageIssue> {
    match tag {
        b"VP8L" => {
            if data.first() != Some(&0x2f) {
                return Err(Damaged);
            }
            let bits = le(data, 1, 4)?;
            if bits >> 29 != 0 {
                return Err(Damaged);
            }
            Ok((
                (bits & 0x3fff) + 1,
                ((bits >> 14) & 0x3fff) + 1,
                bits & (1 << 28) != 0,
            ))
        }
        b"VP8 " => {
            let header = le(data, 0, 3)?;
            if header & 1 != 0 || header & 16 == 0 || take(data, 3, 3)? != [0x9d, 0x01, 0x2a] {
                return Err(Damaged);
            }
            take(data, 10, (header >> 5) as usize)?;
            let width = le(data, 6, 2)? & 0x3fff;
            let height = le(data, 8, 2)? & 0x3fff;
            if width == 0 || height == 0 {
                return Err(Damaged);
            }
            Ok((width, height, false))
        }
        _ => Err(Damaged),
    }
}
fn alpha(data: &[u8], width: u32, height: u32) -> Result<(), ImageIssue> {
    let flags = *data.first().ok_or(Damaged)?;
    if flags & 3 > 1 || (flags >> 4) & 3 > 1 {
        return Err(Damaged);
    }
    if flags & 3 == 0 && data.len() as u128 != u128::from(width) * u128::from(height) + 1 {
        return Err(Damaged);
    }
    Ok(())
}
fn frame(bytes: &[u8], width: u32, height: u32) -> Result<bool, ImageIssue> {
    let (mut at, mut seen, mut has_alpha) = (0, false, false);
    while at < bytes.len() {
        let (tag, data) = chunk(bytes, &mut at)?;
        match tag {
            b"ALPH" if !seen && !has_alpha => {
                alpha(data, width, height)?;
                has_alpha = true;
                let (tag, data) = chunk(bytes, &mut at)?;
                if tag != b"VP8 "
                    || image_size(tag, data)?.0 != width
                    || image_size(tag, data)?.1 != height
                {
                    return Err(Damaged);
                }
                seen = true;
            }
            b"VP8 " | b"VP8L" if !seen => {
                let (w, h, transparency) = image_size(tag, data)?;
                if (w, h) != (width, height) {
                    return Err(Damaged);
                }
                has_alpha |= transparency;
                seen = true;
            }
            b"ALPH" | b"VP8 " | b"VP8L" | b"VP8X" | b"ANIM" | b"ANMF" => return Err(Damaged),
            _ => {}
        }
    }
    if !seen {
        return Err(Damaged);
    }
    Ok(has_alpha)
}

pub(super) struct Admission {
    pub width: u32,
    pub height: u32,
    pub frames: u32,
    pub huffman_bytes: usize,
}

pub(super) fn validate(bytes: &[u8], limits: &ImageLimits) -> Result<Admission, ImageIssue> {
    if u64::from(le(bytes, 4, 4)?) + 8 != bytes.len() as u64 {
        return Err(Damaged);
    }
    let mut at = 12;
    let (first, data) = chunk(bytes, &mut at)?;
    let (width, height, flags) = if first == b"VP8X" {
        if data.len() != 10 {
            return Err(Damaged);
        }
        (le(data, 4, 3)? + 1, le(data, 7, 3)? + 1, Some(data[0]))
    } else {
        let (w, h, _) = image_size(first, data)?;
        (w, h, None)
    };
    limits.dimensions(width, height, 1)?;
    let animated = flags.is_some_and(|f| f & 2 != 0);
    let (mut anim_control, mut seen_image, mut pending_alpha) = (false, flags.is_none(), false);
    let (mut frames, mut max_padded) = (0u32, 0u128);
    let (mut icc, mut exif, mut xmp, mut seen_alpha) = (false, false, false, false);
    if flags.is_none() {
        frames = 1;
        max_padded = u128::from(width.div_ceil(16)) * u128::from(height.div_ceil(16)) * 256;
    }
    while at < bytes.len() {
        let (tag, data) = chunk(bytes, &mut at)?;
        if pending_alpha && tag != b"VP8 " {
            return Err(Damaged);
        }
        match tag {
            b"VP8X" => return Err(Damaged),
            b"ANIM" if animated && !anim_control && frames == 0 && data.len() == 6 => {
                anim_control = true
            }
            b"ANMF" if animated && anim_control => {
                take(data, 0, 16)?;
                let (x, y, w, h) = (
                    le(data, 0, 3)? * 2,
                    le(data, 3, 3)? * 2,
                    le(data, 6, 3)? + 1,
                    le(data, 9, 3)? + 1,
                );
                if u64::from(x) + u64::from(w) > u64::from(width)
                    || u64::from(y) + u64::from(h) > u64::from(height)
                {
                    return Err(Damaged);
                }
                frames = frames.checked_add(1).ok_or(TooLarge)?;
                if frames > limits.frames {
                    return Err(TooLarge);
                }
                limits.dimensions(width, height, frames)?;
                seen_alpha |= frame(&data[16..], w, h)?;
                max_padded =
                    max_padded.max(u128::from(w.div_ceil(16)) * u128::from(h.div_ceil(16)) * 256);
            }
            b"ALPH" if flags.is_some() && !animated && !seen_image && !pending_alpha => {
                alpha(data, width, height)?;
                pending_alpha = true;
                seen_alpha = true;
            }
            b"VP8 " | b"VP8L" if flags.is_some() && !animated && !seen_image => {
                let (w, h, transparency) = image_size(tag, data)?;
                if (w, h) != (width, height) {
                    return Err(Damaged);
                }
                seen_alpha |= transparency;
                pending_alpha = false;
                seen_image = true;
                frames = 1;
                max_padded = u128::from(width.div_ceil(16)) * u128::from(height.div_ceil(16)) * 256;
            }
            b"ICCP" if flags.is_some() && !icc && !seen_image && frames == 0 => icc = true,
            b"EXIF" if flags.is_some() && !exif => exif = true,
            b"XMP " if flags.is_some() && !xmp => xmp = true,
            b"ALPH" | b"VP8 " | b"VP8L" | b"ANIM" | b"ANMF" | b"ICCP" | b"EXIF" | b"XMP " => {
                return Err(Damaged);
            }
            _ => {}
        }
    }
    if frames == 0 || pending_alpha || (animated && !anim_control) {
        return Err(Damaged);
    }
    if let Some(flags) = flags {
        if (flags & 32 != 0) != icc
            || (flags & 8 != 0) != exif
            || (flags & 4 != 0) != xmp
            || (seen_alpha && flags & 16 == 0)
        {
            return Err(Damaged);
        }
    }
    if frames > limits.frames {
        return Err(TooLarge);
    }
    limits.dimensions(width, height, frames)?;
    // Output + retained animation canvas: at most eight bytes per canvas pixel.
    // Frame workspace: RGBA/alpha temporaries, VP8 padded planes, macroblocks,
    // borders, and lossless transforms/meta images fit sixteen bytes per padded
    // frame pixel. Encoded partitions and fixed/cache/tree-construction scratch
    // are reserved separately. Huffman group storage uses the remaining budget.
    let base = u128::from(width) * u128::from(height) * 8
        + max_padded * 16
        + bytes.len() as u128 * 2
        + 2_097_152;
    let huffman_bytes = (limits.working_bytes as u128)
        .checked_sub(base)
        .ok_or(TooLarge)? as usize;
    Ok(Admission {
        width,
        height,
        frames,
        huffman_bytes,
    })
}
