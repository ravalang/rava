use super::*;
use AudioIssue::*;
use symphonia::core::{audio::Channels, codecs::*};
fn take(b: &[u8], p: usize, n: usize) -> Result<&[u8], AudioIssue> {
    b.get(p..p.checked_add(n).ok_or(MalformedMedia)?)
        .ok_or(MalformedMedia)
}
fn be(b: &[u8], p: usize, n: usize) -> Result<u64, AudioIssue> {
    Ok(take(b, p, n)?
        .iter()
        .fold(0, |a, v| (a << 8) | u64::from(*v)))
}
fn le(b: &[u8], p: usize, n: usize) -> Result<u64, AudioIssue> {
    Ok(take(b, p, n)?
        .iter()
        .rev()
        .fold(0, |a, v| (a << 8) | u64::from(*v)))
}
fn base(container: Container, codec: Codec, rate: u32, channels: u32, ty: CodecType) -> Layout {
    let mut params = CodecParameters::new();
    params.for_codec(ty).with_sample_rate(rate);
    if let Some(c) = Channels::from_bits((1u32.checked_shl(channels).unwrap_or(0)).wrapping_sub(1))
    {
        params.with_channels(c);
    }
    Layout {
        container,
        codec,
        params,
        rate,
        channels,
        track: 0,
        packets: Vec::new(),
        frames: 0,
        max_block: 0,
    }
}
fn dimensions(rate: u32, channels: u32, l: &AudioLimits) -> Result<(), AudioIssue> {
    if rate == 0 || channels == 0 {
        return Err(MalformedMedia);
    }
    if rate > l.sample_rate || channels > l.channels {
        return Err(LimitExceeded);
    }
    Ok(())
}
pub(super) fn inspect(b: &[u8], l: &AudioLimits) -> Result<Layout, AudioIssue> {
    if b.starts_with(b"RIFF") {
        wav(b, l)
    } else if b.starts_with(b"fLaC") {
        flac(b, l)
    } else if b.starts_with(b"ID3") || b.starts_with(&[0xff]) {
        mp3(b, l)
    } else if b.get(4..8) == Some(b"ftyp") {
        mp4(b, l)
    } else {
        Err(UnsupportedContainer)
    }
}
fn wav(b: &[u8], l: &AudioLimits) -> Result<Layout, AudioIssue> {
    if take(b, 8, 4)? != b"WAVE" {
        return Err(UnsupportedContainer);
    }
    if le(b, 4, 4)? + 8 != b.len() as u64 {
        return Err(MalformedMedia);
    }
    let (mut p, mut fmt, mut data, mut metadata, mut items) = (12, None, None, 12usize, 0);
    while p < b.len() {
        items += 1;
        if items > l.structural_items {
            return Err(LimitExceeded);
        }
        let tag = take(b, p, 4)?;
        let n = le(b, p + 4, 4)? as usize;
        let start = p + 8;
        take(b, start, n)?;
        if tag == b"fmt " && fmt.replace((start, n)).is_some() {
            return Err(MalformedMedia);
        }
        if tag == b"data" && data.replace((start, n)).is_some() {
            return Err(MalformedMedia);
        }
        if tag != b"data" {
            metadata = metadata.checked_add(n + 8).ok_or(LimitExceeded)?;
            if metadata > l.metadata_bytes {
                return Err(LimitExceeded);
            }
        }
        p = start + n + (n % 2);
        if p > b.len() {
            return Err(MalformedMedia);
        }
    }
    let (f, n) = fmt.ok_or(MalformedMedia)?;
    if n < 16 {
        return Err(MalformedMedia);
    }
    let channels = le(b, f + 2, 2)? as u32;
    let rate = le(b, f + 4, 4)? as u32;
    dimensions(rate, channels, l)?;
    if le(b, f, 2)? != 1 {
        return Err(UnsupportedCodec);
    }
    let bits = le(b, f + 14, 2)? as u32;
    let ty = match bits {
        8 => CODEC_TYPE_PCM_U8,
        16 => CODEC_TYPE_PCM_S16LE,
        24 => CODEC_TYPE_PCM_S24LE,
        32 => CODEC_TYPE_PCM_S32LE,
        _ => return Err(UnsupportedCodec),
    };
    let align = channels as usize * (bits as usize / 8);
    if le(b, f + 12, 2)? as usize != align || le(b, f + 8, 4)? != rate as u64 * align as u64 {
        return Err(MalformedMedia);
    }
    let (start, n) = data.ok_or(MalformedMedia)?;
    if n % align != 0 {
        return Err(MalformedMedia);
    }
    let mut layout = base(Container::Wav, Codec::Pcm, rate, channels, ty);
    layout
        .params
        .with_bits_per_sample(bits)
        .with_bits_per_coded_sample(bits);
    let mut p = start;
    while p < start + n {
        let end = (p + align * 1024).min(start + n);
        layout.push(p, end, ((end - p) / align) as u64, l)?;
        p = end;
    }
    Ok(layout)
}
fn crc8(bytes: &[u8]) -> u8 {
    let mut c = 0u8;
    for b in bytes {
        c ^= b;
        for _ in 0..8 {
            c = if c & 128 != 0 { (c << 1) ^ 7 } else { c << 1 };
        }
    }
    c
}
fn crc16(c: u16, b: u8) -> u16 {
    let mut c = c ^ ((b as u16) << 8);
    for _ in 0..8 {
        c = if c & 0x8000 != 0 {
            (c << 1) ^ 0x8005
        } else {
            c << 1
        };
    }
    c
}
// Returns frame header length, block size and sequential frame/sample number.
fn flac_header(
    b: &[u8],
    rate: u32,
    channels: u32,
    bits: u32,
) -> Result<(usize, u64, u64, bool), AudioIssue> {
    if take(b, 0, 2)?[0] != 255 || b[1] & 0xfe != 0xf8 {
        return Err(MalformedMedia);
    }
    let x = *b.get(2).ok_or(MalformedMedia)?;
    let y = *b.get(3).ok_or(MalformedMedia)?;
    if y & 1 != 0 {
        return Err(MalformedMedia);
    }
    let ch = match y >> 4 {
        0..=7 => (y >> 4) as u32 + 1,
        8..=10 => 2,
        _ => return Err(MalformedMedia),
    };
    let sample_bits = match (y >> 1) & 7 {
        0 => bits,
        1 => 8,
        2 => 12,
        4 => 16,
        5 => 20,
        6 => 24,
        7 => 32,
        _ => return Err(MalformedMedia),
    };
    if ch != channels || sample_bits != bits {
        return Err(MalformedMedia);
    }
    let first = *b.get(4).ok_or(MalformedMedia)?;
    let leading = first.leading_ones() as usize;
    let (mut p, mut num) = if leading == 0 {
        (5, first as u64)
    } else {
        if !(2..=7).contains(&leading) {
            return Err(MalformedMedia);
        }
        let mut n = (first & (0x7f >> leading)) as u64;
        for &v in take(b, 5, leading - 1)? {
            if v & 0xc0 != 0x80 {
                return Err(MalformedMedia);
            }
            n = (n << 6) | u64::from(v & 63);
        }
        (4 + leading, n)
    };
    let block = match x >> 4 {
        0 => return Err(MalformedMedia),
        1 => 192,
        2..=5 => 576u64 << ((x >> 4) - 2),
        6 => {
            let v = be(b, p, 1)? + 1;
            p += 1;
            v
        }
        7 => {
            let v = be(b, p, 2)? + 1;
            p += 2;
            v
        }
        k => 256u64 << (k - 8),
    };
    let sr = match x & 15 {
        0 => rate,
        1 => 88200,
        2 => 176400,
        3 => 192000,
        4 => 8000,
        5 => 16000,
        6 => 22050,
        7 => 24000,
        8 => 32000,
        9 => 44100,
        10 => 48000,
        11 => 96000,
        12 => {
            let v = be(b, p, 1)? as u32 * 1000;
            p += 1;
            v
        }
        13 => {
            let v = be(b, p, 2)? as u32;
            p += 2;
            v
        }
        14 => {
            let v = be(b, p, 2)? as u32 * 10;
            p += 2;
            v
        }
        _ => return Err(MalformedMedia),
    };
    if sr != rate || crc8(take(b, 0, p + 1)?) != 0 {
        return Err(MalformedMedia);
    }
    // Keep the parsed number independent of the untrusted stream's claimed frame count.
    Ok((p + 1, block, std::mem::take(&mut num), b[1] & 1 != 0))
}
fn flac(b: &[u8], l: &AudioLimits) -> Result<Layout, AudioIssue> {
    let (mut p, mut stream, mut metadata, mut items) = (4, None, 4usize, 0);
    loop {
        items += 1;
        if items > l.structural_items {
            return Err(LimitExceeded);
        }
        let tag = *b.get(p).ok_or(MalformedMedia)?;
        let n = be(b, p + 1, 3)? as usize;
        take(b, p + 4, n)?;
        metadata = metadata.checked_add(n + 4).ok_or(LimitExceeded)?;
        if metadata > l.metadata_bytes {
            return Err(LimitExceeded);
        }
        if tag & 127 == 0 {
            if stream.is_some() || p != 4 || n != 34 {
                return Err(MalformedMedia);
            }
            stream = Some(p + 4);
        }
        p += 4 + n;
        if tag & 128 != 0 {
            break;
        }
    }
    let s = stream.ok_or(MalformedMedia)?;
    let packed = be(b, s + 10, 8)?;
    let rate = (packed >> 44) as u32;
    let channels = ((packed >> 41) & 7) as u32 + 1;
    let bits = ((packed >> 36) & 31) as u32 + 1;
    let expected = packed & 0xfffffffff;
    dimensions(rate, channels, l)?;
    if expected == 0 {
        return Err(UnsupportedContainer);
    }
    if expected > l.frames {
        return Err(LimitExceeded);
    }
    let max_block = be(b, s + 2, 2)?;
    if be(b, s, 2)? < 16 || max_block < be(b, s, 2)? {
        return Err(MalformedMedia);
    }
    if max_block as u128 * channels as u128 * 32 + 262144 > l.working_bytes as u128 {
        return Err(LimitExceeded);
    }
    let max_packet = be(b, s + 7, 3)? as usize;
    if max_packet > l.packet_bytes {
        return Err(LimitExceeded);
    }
    let mut layout = base(
        Container::Flac,
        Codec::Flac,
        rate,
        channels,
        CODEC_TYPE_FLAC,
    );
    layout.params.with_extra_data(take(b, s, 34)?.into());
    let mut sequence = 0;
    while p < b.len() {
        let (h, frames, index, variable) = flac_header(&b[p..], rate, channels, bits)?;
        if index != if variable { layout.frames } else { sequence } || frames > max_block {
            return Err(MalformedMedia);
        }
        let mut crc = 0;
        let mut end = p;
        loop {
            if end == b.len() {
                if crc != 0 {
                    return Err(MalformedMedia);
                }
                break;
            }
            if end - p >= h + 2
                && crc == 0
                && b.get(end..end + 2)
                    .is_some_and(|v| v[0] == 255 && v[1] & 0xfe == 0xf8)
                && flac_header(&b[end..], rate, channels, bits).is_ok()
            {
                break;
            }
            if end - p >= l.packet_bytes {
                return Err(LimitExceeded);
            }
            crc = crc16(crc, b[end]);
            end += 1;
        }
        if end - p < h + 2 {
            return Err(MalformedMedia);
        }
        layout.push(p, end, frames, l)?;
        p = end;
        sequence += 1;
    }
    if layout.frames != expected {
        return Err(MalformedMedia);
    }
    layout.max_block = max_block;
    Ok(layout)
}
fn mp3(b: &[u8], l: &AudioLimits) -> Result<Layout, AudioIssue> {
    let mut p = 0;
    if b.starts_with(b"ID3") {
        let hdr = take(b, 0, 10)?;
        if hdr[3] != 3 && hdr[3] != 4 {
            return Err(UnsupportedContainer);
        }
        if hdr[6..10].iter().any(|v| v & 128 != 0) {
            return Err(MalformedMedia);
        }
        let n = hdr[6..10]
            .iter()
            .fold(0usize, |n, v| (n << 7) | *v as usize);
        p = 10
            + n
            + if hdr[3] == 4 && hdr[5] & 16 != 0 {
                10
            } else {
                0
            };
        if p > l.metadata_bytes {
            return Err(LimitExceeded);
        }
        take(b, 0, p)?;
    }
    let end = if b.len() >= 128 && b.get(b.len() - 128..b.len() - 125) == Some(b"TAG") {
        b.len() - 128
    } else {
        b.len()
    };
    let stream_start = p;
    let mut declared_frames = None;
    let mut declared_bytes = None;
    let mut result: Option<Layout> = None;
    let mut seen = 0;
    while p < end {
        seen += 1;
        if seen > l.structural_items {
            return Err(LimitExceeded);
        }
        let h = be(b, p, 4)? as u32;
        if h & 0xffe00000 != 0xffe00000 {
            return Err(MalformedMedia);
        }
        let version = (h >> 19) & 3;
        let layer = (h >> 17) & 3;
        let bitrate = (h >> 12) & 15;
        let sr = (h >> 10) & 3;
        if version == 1 || sr == 3 || bitrate == 15 {
            return Err(MalformedMedia);
        }
        if layer != 1 || bitrate == 0 {
            return Err(UnsupportedCodec);
        }
        let rate = [44100, 48000, 32000][sr as usize]
            / match version {
                3 => 1,
                2 => 2,
                _ => 4,
            };
        let channels = if (h >> 6) & 3 == 3 { 1 } else { 2 };
        dimensions(rate, channels, l)?;
        let kbps = if version == 3 {
            [
                0, 32, 40, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320,
            ][bitrate as usize]
        } else {
            [0, 8, 16, 24, 32, 40, 48, 56, 64, 80, 96, 112, 128, 144, 160][bitrate as usize]
        };
        let size = (if version == 3 { 144000 } else { 72000 }) * kbps / rate + ((h >> 9) & 1);
        let next = p + size as usize;
        if next > end {
            return Err(MalformedMedia);
        }
        let layout = result.get_or_insert_with(|| {
            base(Container::Mp3, Codec::Mp3, rate, channels, CODEC_TYPE_MP3)
        });
        if layout.rate != rate || layout.channels != channels {
            return Err(MalformedMedia);
        }
        let side = if version == 3 {
            if channels == 1 { 17 } else { 32 }
        } else if channels == 1 {
            9
        } else {
            17
        };
        let xing = p + 4 + if h & 0x10000 == 0 { 2 } else { 0 } + side;
        let metadata = seen == 1 && matches!(b.get(xing..xing + 4), Some(b"Xing" | b"Info"));
        if metadata {
            let header = take(b, xing, next - xing)?;
            let flags = be(header, 4, 4)?;
            if flags & !15 != 0 {
                return Err(MalformedMedia);
            }
            let mut offset = 8;
            if flags & 1 != 0 {
                declared_frames = Some(be(header, offset, 4)?);
                offset += 4;
            }
            if flags & 2 != 0 {
                declared_bytes = Some(be(header, offset, 4)?);
                offset += 4;
            }
            if flags & 4 != 0 {
                take(header, offset, 100)?;
                offset += 100;
            }
            if flags & 8 != 0 {
                take(header, offset, 4)?;
            }
        } else {
            layout.push(p, next, if version == 3 { 1152 } else { 576 }, l)?;
        }
        p = next;
    }
    let layout = result.ok_or(MalformedMedia)?;
    if layout.packets.is_empty()
        || declared_frames.is_some_and(|n| n != layout.packets.len() as u64)
        || declared_bytes.is_some_and(|n| n != (end - stream_start) as u64)
    {
        return Err(MalformedMedia);
    }
    Ok(layout)
}
#[derive(Clone, Copy)]
struct Atom<'a> {
    tag: &'a [u8],
    data: &'a [u8],
    start: usize,
}
fn atoms<'a>(
    b: &'a [u8],
    offset: usize,
    l: &AudioLimits,
    items: &mut usize,
) -> Result<Vec<Atom<'a>>, AudioIssue> {
    let (mut p, mut out) = (0, Vec::new());
    while p < b.len() {
        *items += 1;
        if *items > l.structural_items || (*items).saturating_mul(64) > l.working_bytes {
            return Err(LimitExceeded);
        }
        let mut n = be(b, p, 4)? as usize;
        let tag = take(b, p + 4, 4)?;
        let head = if n == 1 {
            n = usize::try_from(be(b, p + 8, 8)?).map_err(|_| LimitExceeded)?;
            16
        } else {
            8
        };
        if n == 0 {
            n = b.len() - p;
        }
        if n < head {
            return Err(MalformedMedia);
        }
        let data = take(b, p + head, n - head)?;
        if out.len() == out.capacity() {
            let capacity = out
                .capacity()
                .max(4)
                .saturating_mul(2)
                .min(l.structural_items)
                .min(l.working_bytes / 64);
            if capacity <= out.len() {
                return Err(LimitExceeded);
            }
            out.try_reserve_exact(capacity - out.len())
                .map_err(|_| LimitExceeded)?;
        }
        out.push(Atom {
            tag,
            data,
            start: offset + p + head,
        });
        p += n;
    }
    Ok(out)
}
fn one<'a>(atoms: &[Atom<'a>], tag: &[u8]) -> Result<Atom<'a>, AudioIssue> {
    let mut found = atoms.iter().filter(|a| a.tag == tag);
    let a = *found.next().ok_or(MalformedMedia)?;
    if found.next().is_some() {
        return Err(MalformedMedia);
    }
    Ok(a)
}
fn child<'a>(
    parent: Atom<'a>,
    tag: &[u8],
    l: &AudioLimits,
    items: &mut usize,
) -> Result<Atom<'a>, AudioIssue> {
    one(&atoms(parent.data, parent.start, l, items)?, tag)
}
fn count_table<'a>(a: Atom<'a>, width: usize, l: &AudioLimits) -> Result<&'a [u8], AudioIssue> {
    if be(a.data, 0, 4)? != 0 {
        return Err(UnsupportedContainer);
    }
    let n = be(a.data, 4, 4)? as usize;
    if n > l.structural_items || n.saturating_mul(32) > l.working_bytes {
        return Err(LimitExceeded);
    }
    if a.data.len() != 8 + n.checked_mul(width).ok_or(LimitExceeded)? {
        return Err(MalformedMedia);
    }
    Ok(&a.data[8..])
}
// Parse the ES/DecoderConfig/DecoderSpecific descriptors without scanning arbitrary payload bytes.
fn asc(b: &[u8], depth: usize) -> Result<&[u8], AudioIssue> {
    if depth > 4 {
        return Err(MalformedMedia);
    }
    let (mut p, mut found) = (0, None);
    while p < b.len() {
        let tag = b[p];
        p += 1;
        let (mut n, mut ended) = (0usize, false);
        for _ in 0..4 {
            let v = *b.get(p).ok_or(MalformedMedia)?;
            p += 1;
            n = (n << 7) | usize::from(v & 127);
            if v & 128 == 0 {
                ended = true;
                break;
            }
        }
        if !ended {
            return Err(MalformedMedia);
        }
        let body = take(b, p, n)?;
        let candidate = match tag {
            3 => {
                if body.len() < 3 || body[2] != 0 {
                    return Err(UnsupportedCodec);
                }
                Some(asc(&body[3..], depth + 1)?)
            }
            4 => {
                if body.len() < 13 || body[0] != 0x40 {
                    return Err(UnsupportedCodec);
                }
                Some(asc(&body[13..], depth + 1)?)
            }
            5 => Some(body),
            6 => None,
            _ => return Err(UnsupportedCodec),
        };
        if let Some(v) = candidate
            && found.replace(v).is_some()
        {
            return Err(MalformedMedia);
        }
        p += n;
    }
    found.ok_or(MalformedMedia)
}
fn mp4(b: &[u8], l: &AudioLimits) -> Result<Layout, AudioIssue> {
    let mut items = 0;
    let top = atoms(b, 0, l, &mut items)?;
    if top.iter().any(|a| matches!(a.tag, b"moof" | b"sidx")) {
        return Err(UnsupportedContainer);
    }
    let moov = one(&top, b"moov")?;
    if top
        .iter()
        .filter(|a| a.tag != b"mdat")
        .map(|a| a.data.len() + 16)
        .sum::<usize>()
        > l.metadata_bytes
    {
        return Err(LimitExceeded);
    }
    let children = atoms(moov.data, moov.start, l, &mut items)?;
    if children.iter().any(|a| a.tag == b"mvex") {
        return Err(UnsupportedContainer);
    }
    let tracks = children.iter().filter(|a| a.tag == b"trak").count();
    let mut audio_tracks = 0;
    for trak in children.iter().filter(|a| a.tag == b"trak") {
        let mdia = child(*trak, b"mdia", l, &mut items)?;
        let handler = child(mdia, b"hdlr", l, &mut items)?;
        if take(handler.data, 8, 4)? == b"soun" {
            audio_tracks += 1;
        }
    }
    if audio_tracks > 1 {
        return Err(AmbiguousTracks);
    }
    if tracks != 1 || audio_tracks != 1 {
        return Err(UnsupportedContainer);
    }
    let trak = one(&children, b"trak")?;
    let tkhd = child(trak, b"tkhd", l, &mut items)?;
    let track = be(
        tkhd.data,
        if tkhd.data.first() == Some(&1) {
            20
        } else {
            12
        },
        4,
    )? as u32;
    let mdia = child(trak, b"mdia", l, &mut items)?;
    let hdlr = child(mdia, b"hdlr", l, &mut items)?;
    if take(hdlr.data, 8, 4)? != b"soun" {
        return Err(UnsupportedCodec);
    }
    let mdhd = child(mdia, b"mdhd", l, &mut items)?;
    let version = *mdhd.data.first().ok_or(MalformedMedia)?;
    if version > 1 {
        return Err(UnsupportedContainer);
    }
    let scale = be(mdhd.data, if version == 1 { 20 } else { 12 }, 4)?;
    let declared = be(
        mdhd.data,
        if version == 1 { 24 } else { 16 },
        if version == 1 { 8 } else { 4 },
    )?;
    let minf = child(mdia, b"minf", l, &mut items)?;
    let stbl = child(minf, b"stbl", l, &mut items)?;
    let tables = atoms(stbl.data, stbl.start, l, &mut items)?;
    if tables
        .iter()
        .any(|a| matches!(a.tag, b"stz2" | b"ctts" | b"senc"))
    {
        return Err(UnsupportedContainer);
    }
    let stsd = one(&tables, b"stsd")?;
    if be(stsd.data, 0, 4)? != 0 || be(stsd.data, 4, 4)? != 1 {
        return Err(UnsupportedCodec);
    }
    let entries = atoms(&stsd.data[8..], stsd.start + 8, l, &mut items)?;
    if entries.len() != 1 || entries[0].tag != b"mp4a" {
        return Err(UnsupportedCodec);
    }
    let entry = entries[0];
    if be(entry.data, 8, 2)? != 0 {
        return Err(UnsupportedCodec);
    }
    take(entry.data, 0, 28)?;
    let header_channels = be(entry.data, 16, 2)? as u32;
    let header_rate = (be(entry.data, 24, 4)? >> 16) as u32;
    dimensions(header_rate, header_channels, l)?;
    let ex = atoms(&entry.data[28..], entry.start + 28, l, &mut items)?;
    let esds = one(&ex, b"esds")?;
    if be(esds.data, 0, 4)? != 0 {
        return Err(UnsupportedCodec);
    }
    let extra = asc(&esds.data[4..], 0)?;
    if extra.len() < 2 || extra.len() > 64 {
        return Err(UnsupportedCodec);
    }
    let object = extra[0] >> 3;
    let freq = ((extra[0] & 7) << 1) | (extra[1] >> 7);
    let channels = (extra[1] >> 3) & 15;
    if object != 2 || freq > 12 || !(1..=2).contains(&channels) || extra[1] & 7 != 0 {
        return Err(UnsupportedCodec);
    }
    let rate = [
        96000, 88200, 64000, 48000, 44100, 32000, 24000, 22050, 16000, 12000, 11025, 8000, 7350,
    ][freq as usize];
    dimensions(rate, channels as u32, l)?;
    if scale != rate as u64 || header_rate != rate {
        return Err(MalformedMedia);
    }
    let mut layout = base(
        Container::Mp4,
        Codec::AacLc,
        rate,
        channels as u32,
        CODEC_TYPE_AAC,
    );
    layout.track = track;
    layout.params.with_extra_data(extra.into());
    let stsz = one(&tables, b"stsz")?;
    if be(stsz.data, 0, 4)? != 0 {
        return Err(UnsupportedContainer);
    }
    let constant = be(stsz.data, 4, 4)? as usize;
    let count = be(stsz.data, 8, 4)? as usize;
    if count > l.packets || count > l.structural_items || count.saturating_mul(32) > l.working_bytes
    {
        return Err(LimitExceeded);
    }
    if count == 0 {
        return Err(MalformedMedia);
    }
    if stsz.data.len() != 12 + if constant == 0 { count * 4 } else { 0 } {
        return Err(MalformedMedia);
    }
    let sizes = |i: usize| -> Result<usize, AudioIssue> {
        let n = if constant > 0 {
            constant
        } else {
            be(stsz.data, 12 + i * 4, 4)? as usize
        };
        if n == 0 {
            return Err(MalformedMedia);
        }
        if n > l.packet_bytes {
            return Err(LimitExceeded);
        }
        Ok(n)
    };
    let stts = count_table(one(&tables, b"stts")?, 8, l)?;
    let (mut sample_count, mut duration) = (0u64, 0u64);
    for row in stts.chunks_exact(8) {
        let n = be(row, 0, 4)?;
        let delta = be(row, 4, 4)?;
        if n == 0
            || delta == 0
            || delta > 1024
            || delta < 1024 && (n != 1 || sample_count + 1 != count as u64)
        {
            return Err(MalformedMedia);
        }
        sample_count = sample_count.checked_add(n).ok_or(LimitExceeded)?;
        duration = duration
            .checked_add(n.checked_mul(delta).ok_or(LimitExceeded)?)
            .ok_or(LimitExceeded)?;
    }
    if sample_count != count as u64 || duration != declared {
        return Err(MalformedMedia);
    }
    let stsc = count_table(one(&tables, b"stsc")?, 12, l)?;
    if stsc.is_empty() {
        return Err(MalformedMedia);
    }
    let wide = tables.iter().any(|a| a.tag == b"co64");
    if wide && tables.iter().any(|a| a.tag == b"stco") {
        return Err(MalformedMedia);
    }
    let offsets = count_table(
        one(&tables, if wide { b"co64" } else { b"stco" })?,
        if wide { 8 } else { 4 },
        l,
    )?;
    let width = if wide { 8 } else { 4 };
    let chunks = offsets.len() / width;
    let (mut previous, mut mapping) = (0usize, 0usize);
    for row in stsc.chunks_exact(12) {
        let first = be(row, 0, 4)? as usize;
        if first <= previous
            || first > chunks
            || previous == 0 && first != 1
            || be(row, 4, 4)? == 0
            || be(row, 8, 4)? != 1
        {
            return Err(MalformedMedia);
        }
        previous = first;
    }
    let (mut index, mut previous_end) = (0usize, 0usize);
    for chunk in 0..chunks {
        while mapping + 12 < stsc.len() && be(stsc, mapping + 12, 4)? as usize <= chunk + 1 {
            mapping += 12;
        }
        let n = be(stsc, mapping + 4, 4)? as usize;
        if n > count - index {
            return Err(MalformedMedia);
        }
        let mut start =
            usize::try_from(be(offsets, chunk * width, width)?).map_err(|_| LimitExceeded)?;
        if start < previous_end {
            return Err(MalformedMedia);
        }
        for _ in 0..n {
            let size = sizes(index)?;
            let end = start.checked_add(size).ok_or(LimitExceeded)?;
            if !top
                .iter()
                .any(|a| a.tag == b"mdat" && start >= a.start && end <= a.start + a.data.len())
            {
                return Err(MalformedMedia);
            }
            layout.push(start, end, 1024, l)?;
            start = end;
            index += 1;
        }
        previous_end = start;
    }
    if index != count {
        return Err(MalformedMedia);
    }
    Ok(layout)
}
