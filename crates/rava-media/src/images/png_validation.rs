//! Verify complete PNG/APNG zlib streams before the image decoder publishes pixels.
use super::{ImageIssue, ImageLimits, be, take};
use ImageIssue::{Damaged, TooLarge};
use flate2::{Decompress, FlushDecompress, Status};

struct Frame {
    decoder: Decompress,
    expected: u64,
    ended: bool,
    data: bool,
    animation_data: bool,
}
impl Frame {
    fn new(
        width: u32,
        height: u32,
        depth: u32,
        channels: u32,
        interlaced: bool,
        animation_data: bool,
    ) -> Self {
        let row = |w: u64, h: u64| {
            if w == 0 || h == 0 {
                0
            } else {
                (w * u64::from(depth * channels))
                    .div_ceil(8)
                    .saturating_add(1)
                    * h
            }
        };
        let expected = if interlaced {
            [
                (0, 0, 8, 8),
                (4, 0, 8, 8),
                (0, 4, 4, 8),
                (2, 0, 4, 4),
                (0, 2, 2, 4),
                (1, 0, 2, 2),
                (0, 1, 1, 2),
            ]
            .iter()
            .map(|&(x, y, dx, dy)| {
                row(
                    u64::from(width.saturating_sub(x).div_ceil(dx)),
                    u64::from(height.saturating_sub(y).div_ceil(dy)),
                )
            })
            .sum()
        } else {
            row(u64::from(width), u64::from(height))
        };
        Self {
            decoder: Decompress::new(true),
            expected,
            ended: false,
            data: false,
            animation_data,
        }
    }
    fn feed(&mut self, mut input: &[u8], finish: bool) -> Result<(), ImageIssue> {
        self.data |= !input.is_empty();
        let mut output = [0u8; 8192];
        loop {
            if self.ended {
                return if input.is_empty() {
                    Ok(())
                } else {
                    Err(Damaged)
                };
            }
            let read = self.decoder.total_in();
            let written = self.decoder.total_out();
            let status = self
                .decoder
                .decompress(
                    input,
                    &mut output,
                    if finish {
                        FlushDecompress::Finish
                    } else {
                        FlushDecompress::None
                    },
                )
                .map_err(|_| Damaged)?;
            let consumed = (self.decoder.total_in() - read) as usize;
            input = input.get(consumed..).ok_or(Damaged)?;
            if self.decoder.total_out() > self.expected {
                return Err(Damaged);
            }
            if status == Status::StreamEnd {
                self.ended = true;
                continue;
            }
            if consumed == 0 && self.decoder.total_out() == written {
                return if !finish && input.is_empty() {
                    Ok(())
                } else {
                    Err(Damaged)
                };
            }
            if !finish && input.is_empty() {
                return Ok(());
            }
        }
    }
    fn finish(mut self) -> Result<(), ImageIssue> {
        self.feed(&[], true)?;
        if !self.data || !self.ended || self.decoder.total_out() != self.expected {
            return Err(Damaged);
        }
        Ok(())
    }
}

pub(super) fn validate(bytes: &[u8], limits: &ImageLimits) -> Result<(u32, u32, u32), ImageIssue> {
    if be(bytes, 8, 4)? != 13 || take(bytes, 12, 4)? != b"IHDR" {
        return Err(Damaged);
    }
    let (width, height) = (be(bytes, 16, 4)?, be(bytes, 20, 4)?);
    limits.dimensions(width, height, 1)?;
    let header = take(bytes, 16, 13)?;
    let depth = u32::from(header[8]);
    let channels = match (header[9], depth) {
        (0, 1 | 2 | 4 | 8 | 16) => 1,
        (2, 8 | 16) => 3,
        (3, 1 | 2 | 4 | 8) => 1,
        (4, 8 | 16) => 2,
        (6, 8 | 16) => 4,
        _ => return Err(Damaged),
    };
    let canvas_bytes =
        (u128::from(width) * u128::from(depth * channels)).div_ceil(8) * u128::from(height);
    let allowance = limits
        .working_bytes
        .saturating_sub(bytes.len() * 2 + 262_144)
        / 2;
    if canvas_bytes > allowance as u128 {
        return Err(TooLarge);
    }
    if header[10] != 0 || header[11] != 0 || header[12] > 1 {
        return Err(Damaged);
    }
    let interlaced = header[12] == 1;
    let (mut at, mut declared, mut controls, mut total, mut sequence) =
        (8usize, None, 0u32, 0u32, 0u64);
    let (mut idat, mut idat_closed, mut ended) = (false, false, false);
    let mut frame: Option<Frame> = None;
    while at < bytes.len() {
        let length = be(bytes, at, 4)? as usize;
        let tag = take(bytes, at + 4, 4)?;
        let data = take(bytes, at + 8, length)?;
        if crc32fast::hash(take(bytes, at + 4, length.checked_add(4).ok_or(Damaged)?)?)
            != be(bytes, at + 8 + length, 4)?
        {
            return Err(Damaged);
        }
        if idat && tag != b"IDAT" {
            idat_closed = true;
        }
        match tag {
            b"IHDR" if at != 8 => return Err(Damaged),
            b"acTL" => {
                if length != 8 || idat || declared.is_some() {
                    return Err(Damaged);
                }
                let count = be(data, 0, 4)?;
                if count == 0 {
                    return Err(Damaged);
                }
                if count > limits.frames {
                    return Err(TooLarge);
                }
                declared = Some(count);
            }
            b"fcTL" => {
                if length != 26 || declared.is_none() || u64::from(be(data, 0, 4)?) != sequence {
                    return Err(Damaged);
                }
                sequence += 1;
                if let Some(previous) = frame.take() {
                    previous.finish()?;
                }
                let (w, h, x, y) = (
                    be(data, 4, 4)?,
                    be(data, 8, 4)?,
                    be(data, 12, 4)?,
                    be(data, 16, 4)?,
                );
                if w == 0
                    || h == 0
                    || u64::from(x) + u64::from(w) > u64::from(width)
                    || u64::from(y) + u64::from(h) > u64::from(height)
                    || data[24] > 2
                    || data[25] > 1
                {
                    return Err(Damaged);
                }
                if !idat && (w, h, x, y) != (width, height, 0, 0) {
                    return Err(Damaged);
                }
                controls = controls.checked_add(1).ok_or(TooLarge)?;
                total = total.checked_add(1).ok_or(TooLarge)?;
                frame = Some(Frame::new(w, h, depth, channels, interlaced, idat));
            }
            b"IDAT" => {
                if idat_closed {
                    return Err(Damaged);
                }
                if frame.is_none() {
                    total += 1;
                    frame = Some(Frame::new(
                        width, height, depth, channels, interlaced, false,
                    ));
                }
                let current = frame.as_mut().ok_or(Damaged)?;
                if current.animation_data {
                    return Err(Damaged);
                }
                current.feed(data, false)?;
                idat = true;
            }
            b"fdAT" => {
                if length < 4 || u64::from(be(data, 0, 4)?) != sequence {
                    return Err(Damaged);
                }
                sequence += 1;
                let current = frame.as_mut().ok_or(Damaged)?;
                if !current.animation_data {
                    return Err(Damaged);
                }
                current.feed(&data[4..], false)?;
            }
            b"IEND" => {
                if length != 0 || !idat {
                    return Err(Damaged);
                }
                frame.take().ok_or(Damaged)?.finish()?;
                ended = true;
            }
            _ => {}
        }
        if total > limits.frames {
            return Err(TooLarge);
        }
        if total != 0 {
            limits.dimensions(width, height, total)?;
        }
        at = at
            .checked_add(length.checked_add(12).ok_or(Damaged)?)
            .ok_or(Damaged)?;
        if ended {
            break;
        }
    }
    if !ended || at != bytes.len() || declared.is_some_and(|count| count != controls) {
        return Err(Damaged);
    }
    Ok((width, height, total))
}
