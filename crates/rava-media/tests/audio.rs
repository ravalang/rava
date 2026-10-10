use rava_media::*;
use std::sync::Arc;
fn decode_bytes(b: &[u8]) -> Result<Audio, AudioIssue> {
    decode(Arc::from(b), &AudioLimits::default())
}
const WAV: &[u8] = include_bytes!("fixtures/tone.wav");
const FLAC: &[u8] = include_bytes!("fixtures/tone.flac");
const MP3: &[u8] = include_bytes!("fixtures/tone.mp3");
const AAC: &[u8] = include_bytes!("fixtures/tone.m4a");
#[test]
fn four_families() {
    for (name, b) in [("wav", WAV), ("flac", FLAC), ("mp3", MP3), ("aac", AAC)] {
        let audio = decode_bytes(b).unwrap_or_else(|e| panic!("{name}: {e:?}"));
        eprintln!("{name}: {:?}", audio.info());
        assert_eq!(audio.info().rate, 16000);
        assert_eq!(audio.info().channels, 1);
        assert_eq!(audio.encoded().as_ref(), b);
        if name == "wav" || name == "flac" {
            assert_eq!(audio.info().frames, 4096);
            assert_eq!(audio.info().duration_nanoseconds, 256_000_000);
        }
    }
}
#[test]
fn zero_empty_silence() {
    assert_eq!(
        decode_bytes(include_bytes!("fixtures/zero.wav"))
            .unwrap()
            .info()
            .frames,
        0
    );
    assert_eq!(
        decode_bytes(include_bytes!("fixtures/silence.wav"))
            .unwrap()
            .info()
            .frames,
        256
    );
    assert_eq!(decode_bytes(&[]).unwrap_err(), AudioIssue::MalformedMedia);
}
#[test]
fn rounded_time() {
    assert_eq!(duration_nanoseconds(1, 3).unwrap(), 333_333_333);
    assert_eq!(duration_nanoseconds(2, 3).unwrap(), 666_666_667);
    assert_eq!(duration_nanoseconds(1, 1024).unwrap(), 976563);
    assert_eq!(
        duration_nanoseconds(u64::MAX, 1).unwrap(),
        u128::from(u64::MAX) * 1_000_000_000
    );
    assert!(duration_nanoseconds(0, 0).is_err());
}
#[test]
fn shared_identity() {
    let bytes: Arc<[u8]> = Arc::from(WAV);
    let a = decode(bytes.clone(), &AudioLimits::default()).unwrap();
    assert!(Arc::ptr_eq(&bytes, a.encoded()));
}
#[test]
fn every_truncation() {
    for b in [WAV, FLAC, AAC] {
        for n in 0..b.len() {
            assert!(
                decode_bytes(&b[..n]).is_err(),
                "accepted {} / {}",
                n,
                b.len()
            );
        }
    }
}
#[test]
fn limits() {
    for (key, b) in [(0, WAV), (1, FLAC), (2, MP3), (3, AAC)] {
        for dimension in 0..7 {
            let mut l = AudioLimits::default();
            match dimension {
                0 => l.encoded_bytes = 1,
                1 => l.sample_rate = 1,
                2 => l.channels = 0,
                3 => l.frames = 1,
                4 => l.packet_bytes = 1,
                5 => l.packets = 0,
                _ => l.working_bytes = 1,
            };
            assert_eq!(
                decode(Arc::from(b), &l).unwrap_err(),
                AudioIssue::LimitExceeded,
                "{key} {dimension}"
            );
        }
    }
}
#[test]
fn malformed_matrix() {
    let mut state = 7u32;
    for n in 0..512 {
        let b = (0..n)
            .map(|_| {
                state = state.wrapping_mul(1664525).wrapping_add(1013904223);
                (state >> 24) as u8
            })
            .collect::<Vec<_>>();
        let a = decode_bytes(&b).map(|a| a.info().clone());
        let c = decode_bytes(&b).map(|a| a.info().clone());
        assert_eq!(a, c);
        assert!(a.is_err());
    }
}
#[test]
fn magic_prefixed_malformed_matrix() {
    for template in [WAV, FLAC, MP3, AAC] {
        for seed in 0..128usize {
            let mut b = template[..template.len().min(512)].to_vec();
            let mut state = seed as u32 + 1;
            for v in &mut b[8..] {
                state = state.wrapping_mul(1664525).wrapping_add(1013904223);
                *v = (state >> 24) as u8;
            }
            let a = decode_bytes(&b).map(|v| v.info().clone());
            assert_eq!(a, decode_bytes(&b).map(|v| v.info().clone()));
            assert!(a.is_err());
        }
    }
}
#[test]
fn mp3_partial_headers_and_frames() {
    let b = MP3;
    let mut p = 0;
    if b.starts_with(b"ID3") {
        p = 10
            + b[6..10]
                .iter()
                .fold(0usize, |n, v| (n << 7) | usize::from(*v));
    }
    let mut boundaries = vec![p];
    while p < b.len() {
        let h = u32::from_be_bytes(b[p..p + 4].try_into().unwrap());
        let version = (h >> 19) & 3;
        let sr = (h >> 10) & 3;
        let rate = [44100, 48000, 32000][sr as usize]
            / if version == 3 {
                1
            } else if version == 2 {
                2
            } else {
                4
            };
        let index = ((h >> 12) & 15) as usize;
        let kbps = if version == 3 {
            [
                0, 32, 40, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320,
            ][index]
        } else {
            [0, 8, 16, 24, 32, 40, 48, 56, 64, 80, 96, 112, 128, 144, 160][index]
        };
        p +=
            (((if version == 3 { 144000 } else { 72000 }) * kbps / rate) + ((h >> 9) & 1)) as usize;
        boundaries.push(p);
    }
    assert_eq!(p, b.len());
    for n in 0..b.len() {
        if !boundaries.contains(&n) {
            assert!(decode_bytes(&b[..n]).is_err(), "partial MP3 accepted {n}");
        }
    }
}
#[test]
fn corrupt_lossless_frames_and_declared_lengths() {
    for b in [WAV, FLAC] {
        for n in [4, 5, 6, 7] {
            let mut changed = b.to_vec();
            changed[n] ^= 0x7f;
            assert!(decode_bytes(&changed).is_err());
        }
    }
    for i in FLAC.len() - 32..FLAC.len() {
        let mut b = FLAC.to_vec();
        b[i] ^= 1;
        assert_eq!(decode_bytes(&b).unwrap_err(), AudioIssue::MalformedMedia);
    }
}
#[test]
fn wav_header_bombs_and_foreign_codec() {
    for (offset, bytes) in [(22, vec![255, 255]), (24, vec![255; 4])] {
        let mut b = WAV.to_vec();
        b[offset..offset + bytes.len()].copy_from_slice(&bytes);
        assert_eq!(decode_bytes(&b).unwrap_err(), AudioIssue::LimitExceeded);
    }
    let mut b = WAV.to_vec();
    b[20] = 3;
    assert_eq!(decode_bytes(&b).unwrap_err(), AudioIssue::UnsupportedCodec);
    assert_eq!(
        decode_bytes(b"OggSforeign").unwrap_err(),
        AudioIssue::UnsupportedContainer
    );
}
#[test]
fn mp4_packet_count_size_and_dimension_bombs() {
    for (tag, after) in [
        (b"stsz", 8usize),
        (b"stsz", 12usize),
        (b"stco", 8usize),
        (b"stsc", 8usize),
    ] {
        let mut b = AAC.to_vec();
        let p = b.windows(4).position(|v| v == tag).unwrap();
        b[p + after..p + after + 4].copy_from_slice(&u32::MAX.to_be_bytes());
        assert!(decode_bytes(&b).is_err(), "{tag:?}");
    }
    let mut b = AAC.to_vec();
    let p = b.windows(4).position(|v| v == b"mp4a").unwrap();
    b[p + 20..p + 22].copy_from_slice(&u16::MAX.to_be_bytes());
    assert_eq!(decode_bytes(&b).unwrap_err(), AudioIssue::LimitExceeded);
}
#[test]
fn metadata_and_structural_limits() {
    for bytes in [WAV, FLAC, MP3, AAC] {
        for i in 0..2 {
            let mut l = AudioLimits::default();
            if i == 0 {
                l.metadata_bytes = 0;
            } else {
                l.structural_items = 0;
            }
            assert_eq!(
                decode(Arc::from(bytes), &l).unwrap_err(),
                AudioIssue::LimitExceeded
            );
        }
    }
}
#[test]
fn many_small_packets_are_bounded() {
    let mut b = WAV[..44].to_vec();
    let samples = 1024 * 1000;
    let bytes = samples * 2;
    b[4..8].copy_from_slice(&((bytes + 36) as u32).to_le_bytes());
    b[40..44].copy_from_slice(&(bytes as u32).to_le_bytes());
    b.resize(44 + bytes, 0);
    assert_eq!(decode_bytes(&b).unwrap().info().frames, samples as u64);
    let l = AudioLimits {
        packets: 999,
        ..Default::default()
    };
    assert_eq!(
        decode(Arc::from(b), &l).unwrap_err(),
        AudioIssue::LimitExceeded
    );
}

#[test]
fn mp3_declared_totals_are_checked() {
    for offset in [8, 12] {
        let mut b = MP3.to_vec();
        let x = b
            .windows(4)
            .position(|v| v == b"Info" || v == b"Xing")
            .unwrap();
        b[x + offset..x + offset + 4].copy_from_slice(&1u32.to_be_bytes());
        assert_eq!(decode_bytes(&b).unwrap_err(), AudioIssue::MalformedMedia);
    }
}
