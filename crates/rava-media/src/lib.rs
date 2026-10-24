//! Pure, bounded media validation. Encoded storage is immutable and shared.
pub mod evidence;
pub mod images;
mod preflight;
use sha2::{Digest, Sha256};
use std::sync::Arc;
use symphonia::core::{
    codecs::{CodecParameters, DecoderOptions},
    formats::Packet,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AudioIssue {
    UnsupportedContainer,
    UnsupportedCodec,
    MalformedMedia,
    LimitExceeded,
    AmbiguousTracks,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Container {
    Wav,
    Flac,
    Mp3,
    Mp4,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Codec {
    Pcm,
    Flac,
    Mp3,
    AacLc,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AudioInfo {
    pub container: Container,
    pub codec: Codec,
    pub frames: u64,
    pub rate: u32,
    pub channels: u32,
    pub selected_track: u32,
    pub duration_nanoseconds: u128,
    pub encoded_identity: String,
}
#[derive(Clone, Debug)]
pub struct Audio {
    encoded: Arc<[u8]>,
    info: AudioInfo,
}
impl Audio {
    pub fn encoded(&self) -> &Arc<[u8]> {
        &self.encoded
    }
    pub fn info(&self) -> &AudioInfo {
        &self.info
    }
}
#[derive(Clone, Copy, Debug)]
pub struct AudioLimits {
    pub encoded_bytes: usize,
    pub metadata_bytes: usize,
    pub packet_bytes: usize,
    pub packets: usize,
    pub frames: u64,
    pub sample_rate: u32,
    pub channels: u32,
    pub working_bytes: usize,
    pub structural_items: usize,
}
impl Default for AudioLimits {
    fn default() -> Self {
        Self {
            encoded_bytes: 20_000_000,
            metadata_bytes: 1_048_576,
            packet_bytes: 1_048_576,
            packets: 200_000,
            frames: 172_800_000,
            sample_rate: 192_000,
            channels: 8,
            working_bytes: 8_388_608,
            structural_items: 200_000,
        }
    }
}
pub fn duration_nanoseconds(frames: u64, rate: u32) -> Result<u128, AudioIssue> {
    if rate == 0 {
        return Err(AudioIssue::MalformedMedia);
    }
    Ok((u128::from(frames) * 1_000_000_000 + u128::from(rate) / 2) / u128::from(rate))
}
pub(crate) struct Layout {
    container: Container,
    codec: Codec,
    params: CodecParameters,
    rate: u32,
    channels: u32,
    track: u32,
    packets: Vec<(usize, usize, u64)>,
    frames: u64,
    max_block: u64,
}
impl Layout {
    fn dimensions(&self, l: &AudioLimits) -> Result<(), AudioIssue> {
        if self.rate == 0 || self.channels == 0 {
            return Err(AudioIssue::MalformedMedia);
        }
        if self.rate > l.sample_rate
            || self.channels > l.channels
            || self.frames > l.frames
            || self.packets.len() > l.packets
        {
            return Err(AudioIssue::LimitExceeded);
        }
        // Working allowance reserves codec state, packet storage, index capacity and
        // sample buffers from conservative checked dimensions.
        let working = 262_144u128
            + self.max_block as u128 * self.channels as u128 * 32
            + self.packets.capacity() as u128 * 32
            + self.packets.iter().map(|p| p.1 - p.0).max().unwrap_or(0) as u128;
        if working > l.working_bytes as u128 {
            return Err(AudioIssue::LimitExceeded);
        }
        Ok(())
    }
    fn push(
        &mut self,
        start: usize,
        end: usize,
        frames: u64,
        l: &AudioLimits,
    ) -> Result<(), AudioIssue> {
        if start >= end {
            return Err(AudioIssue::MalformedMedia);
        }
        if end - start > l.packet_bytes
            || self.packets.len() >= l.packets
            || self.packets.len() >= l.structural_items
        {
            return Err(AudioIssue::LimitExceeded);
        }
        self.frames = self
            .frames
            .checked_add(frames)
            .ok_or(AudioIssue::LimitExceeded)?;
        self.max_block = self.max_block.max(frames);
        if (self.packets.len() + 1).saturating_mul(32) > l.working_bytes || self.frames > l.frames {
            return Err(AudioIssue::LimitExceeded);
        }
        if self.packets.len() == self.packets.capacity() {
            let capacity = self
                .packets
                .capacity()
                .max(8)
                .saturating_mul(2)
                .min(l.packets)
                .min(l.structural_items)
                .min(l.working_bytes / 32);
            if capacity <= self.packets.len() {
                return Err(AudioIssue::LimitExceeded);
            }
            self.packets
                .try_reserve_exact(capacity - self.packets.len())
                .map_err(|_| AudioIssue::LimitExceeded)?;
        }
        self.packets.push((start, end, frames));
        Ok(())
    }
}
pub fn decode(encoded: Arc<[u8]>, limits: &AudioLimits) -> Result<Audio, AudioIssue> {
    use AudioIssue::*;
    if encoded.len() > limits.encoded_bytes {
        return Err(LimitExceeded);
    }
    if encoded.is_empty() {
        return Err(MalformedMedia);
    }
    let mut layout = preflight::inspect(&encoded, limits)?;
    layout.dimensions(limits)?;
    layout
        .params
        .with_max_frames_per_packet(layout.max_block.max(1))
        .with_n_frames(layout.frames);
    let mut decoder = symphonia::default::get_codecs()
        .make(&layout.params, &DecoderOptions { verify: true })
        .map_err(map_error)?;
    let mut frames = 0u64;
    for &(start, end, expected) in &layout.packets {
        let packet = Packet::new_from_slice(layout.track, frames, expected, &encoded[start..end]);
        let decoded = decoder.decode(&packet).map_err(map_error)?;
        if decoded.frames() as u64 != expected
            || decoded.spec().rate != layout.rate
            || decoded.spec().channels.count() != layout.channels as usize
        {
            return Err(MalformedMedia);
        }
        frames = frames
            .checked_add(decoded.frames() as u64)
            .ok_or(LimitExceeded)?;
    }
    if frames != layout.frames || decoder.finalize().verify_ok == Some(false) {
        return Err(MalformedMedia);
    }
    let info = AudioInfo {
        container: layout.container,
        codec: layout.codec,
        frames,
        rate: layout.rate,
        channels: layout.channels,
        selected_track: layout.track,
        duration_nanoseconds: duration_nanoseconds(frames, layout.rate)?,
        encoded_identity: format!("{:x}", Sha256::digest(&encoded)),
    };
    Ok(Audio { encoded, info })
}
fn map_error(error: symphonia::core::errors::Error) -> AudioIssue {
    match error {
        symphonia::core::errors::Error::Unsupported(_) => AudioIssue::UnsupportedCodec,
        _ => AudioIssue::MalformedMedia,
    }
}

impl AudioLimits {
    /// The host supplies configuration; pure decoding never reads process state.
    pub fn from_lookup(
        mut lookup: impl FnMut(
            &str,
            u64,
        ) -> Result<
            u64,
            rava_source::diagnostic::configuration::ConfigurationError,
        >,
    ) -> Result<Self, rava_source::diagnostic::configuration::ConfigurationError> {
        use rava_source::diagnostic::configuration::{self as c, Origin};
        let mut value = Self::default();
        for (name, field) in [
            ("RAVA_MAX_AUDIO_ENCODED_BYTES", &mut value.encoded_bytes),
            ("RAVA_MAX_AUDIO_METADATA_BYTES", &mut value.metadata_bytes),
            ("RAVA_MAX_AUDIO_PACKET_BYTES", &mut value.packet_bytes),
            ("RAVA_MAX_AUDIO_PACKETS", &mut value.packets),
            ("RAVA_MAX_AUDIO_WORKING_BYTES", &mut value.working_bytes),
            (
                "RAVA_MAX_AUDIO_STRUCTURAL_ITEMS",
                &mut value.structural_items,
            ),
        ] {
            *field = c::size_value(name, lookup(name, *field as u64)?, Origin::Environment)?;
        }
        value.frames = lookup("RAVA_MAX_AUDIO_FRAMES", value.frames)?;
        for (name, field) in [
            ("RAVA_MAX_AUDIO_SAMPLE_RATE", &mut value.sample_rate),
            ("RAVA_MAX_AUDIO_CHANNELS", &mut value.channels),
        ] {
            *field = c::bounded(
                name,
                lookup(name, *field as u64)?,
                0,
                u32::MAX as u64,
                Origin::Environment,
            )? as u32;
        }
        Ok(value)
    }
}
