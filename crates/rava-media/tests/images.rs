use rava_media::images::{ImageFormat, ImageIssue, ImageLimits, decode_image};
use std::sync::Arc;
const CASES: [(&[u8], ImageFormat); 4] = [
    (
        include_bytes!("fixtures/images/square.png"),
        ImageFormat::Png,
    ),
    (
        include_bytes!("fixtures/images/square.jpg"),
        ImageFormat::Jpeg,
    ),
    (
        include_bytes!("fixtures/images/square.gif"),
        ImageFormat::Gif,
    ),
    (
        include_bytes!("fixtures/images/square.webp"),
        ImageFormat::Webp,
    ),
];
#[test]
fn complete_payloads_keep_the_original_storage() {
    for (bytes, format) in CASES {
        let original: Arc<[u8]> = Arc::from(bytes);
        let image = decode_image(original.clone(), &Default::default()).unwrap();
        assert_eq!(image.info().format, format);
        assert_eq!(
            (image.info().width, image.info().height, image.info().frames),
            (4, 4, 1)
        );
        assert!(Arc::ptr_eq(image.encoded(), &original));
    }
}
#[test]
fn every_truncated_prefix_and_trailing_payload_is_rejected() {
    for (bytes, format) in CASES {
        for length in 0..bytes.len() {
            assert!(
                decode_image(Arc::from(&bytes[..length]), &Default::default()).is_err(),
                "{format:?} prefix {length}"
            );
        }
        let mut trailing = bytes.to_vec();
        trailing.push(0);
        assert_eq!(
            decode_image(trailing.into(), &Default::default()).unwrap_err(),
            ImageIssue::Damaged
        );
    }
}
#[test]
fn configured_limits_refuse_before_decode_and_can_be_raised() {
    for (bytes, _) in CASES {
        for limits in [
            ImageLimits {
                encoded_bytes: bytes.len() - 1,
                ..Default::default()
            },
            ImageLimits {
                working_bytes: 1024,
                ..Default::default()
            },
            ImageLimits {
                pixels: 15,
                ..Default::default()
            },
        ] {
            assert_eq!(
                decode_image(Arc::from(bytes), &limits).unwrap_err(),
                ImageIssue::TooLarge
            );
        }
        assert!(
            decode_image(
                Arc::from(bytes),
                &ImageLimits {
                    encoded_bytes: bytes.len(),
                    pixels: 16,
                    ..Default::default()
                }
            )
            .is_ok()
        );
    }
}
#[test]
fn damaged_png_crc_and_gif_lzw_are_rejected() {
    let mut png = CASES[0].0.to_vec();
    png[29] ^= 1;
    assert_eq!(
        decode_image(png.into(), &Default::default()).unwrap_err(),
        ImageIssue::Damaged
    );
    let mut gif = CASES[2].0.to_vec();
    let image = gif.iter().position(|b| *b == 0x2c).unwrap();
    // This fixture has a global palette and no local one.
    assert_eq!(gif[image + 9] & 128, 0);
    gif[image + 10] = 1;
    assert_eq!(
        decode_image(gif.into(), &Default::default()).unwrap_err(),
        ImageIssue::Damaged
    );
}
#[test]
fn settings_accept_explicit_larger_limits_and_reject_zero() {
    let raised = ImageLimits::from_lookup(|_, value| Ok(value * 2)).unwrap();
    assert_eq!(raised.encoded_bytes, 40 * 1024 * 1024);
    assert_eq!(raised.pixels, 64_000_000);
    for setting in [
        "RAVA_MAX_IMAGE_ENCODED_BYTES",
        "RAVA_MAX_IMAGE_WORKING_BYTES",
        "RAVA_MAX_IMAGE_PIXELS",
        "RAVA_MAX_IMAGE_FRAMES",
    ] {
        let error =
            ImageLimits::from_lookup(|name, value| Ok(if name == setting { 0 } else { value }))
                .unwrap_err();
        assert_eq!(error.name, setting);
    }
}

fn png_chunk(tag: &[u8; 4], data: &[u8]) -> Vec<u8> {
    let mut out = (data.len() as u32).to_be_bytes().to_vec();
    out.extend_from_slice(tag);
    out.extend_from_slice(data);
    let checksum = crc32fast::hash(&out[4..]);
    out.extend_from_slice(&checksum.to_be_bytes());
    out
}
fn png_with_data(data: &[u8]) -> Vec<u8> {
    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    let mut header = 4u32.to_be_bytes().to_vec();
    header.extend_from_slice(&4u32.to_be_bytes());
    header.extend_from_slice(&[8, 2, 0, 0, 0]);
    out.extend(png_chunk(b"IHDR", &header));
    out.extend(png_chunk(b"IDAT", data));
    out.extend(png_chunk(b"IEND", &[]));
    out
}
fn compressed(bytes: &[u8]) -> Vec<u8> {
    use std::io::Write;
    let mut encoder = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
    encoder.write_all(bytes).unwrap();
    encoder.finish().unwrap()
}
#[test]
fn png_zlib_checksum_termination_and_exact_frame_size_are_required() {
    let data = compressed(&[0; 52]);
    assert!(decode_image(png_with_data(&data).into(), &Default::default()).is_ok());
    let mut corrupt = data.clone();
    *corrupt.last_mut().unwrap() ^= 1;
    for data in [
        corrupt,
        data[..data.len() - 4].to_vec(),
        compressed(&[0; 53]),
        compressed(&[0; 51]),
    ] {
        assert_eq!(
            decode_image(png_with_data(&data).into(), &Default::default()).unwrap_err(),
            ImageIssue::Damaged
        );
    }
}
#[test]
fn every_animated_frame_is_counted_and_checked() {
    for bytes in [
        include_bytes!("fixtures/images/animated.apng").as_slice(),
        include_bytes!("fixtures/images/animated.gif").as_slice(),
    ] {
        let image = decode_image(Arc::from(bytes), &Default::default()).unwrap();
        assert_eq!(image.info().frames, 2);
        assert_eq!(
            decode_image(
                Arc::from(bytes),
                &ImageLimits {
                    frames: 1,
                    ..Default::default()
                }
            )
            .unwrap_err(),
            ImageIssue::TooLarge
        );
    }
    let original = include_bytes!("fixtures/images/animated.apng");
    for declared in [0u32, 1] {
        let mut bytes = original.to_vec();
        let control = bytes.windows(4).position(|b| b == b"acTL").unwrap();
        bytes[control + 4..control + 8].copy_from_slice(&declared.to_be_bytes());
        let crc = crc32fast::hash(&bytes[control..control + 12]);
        bytes[control + 12..control + 16].copy_from_slice(&crc.to_be_bytes());
        assert_eq!(
            decode_image(bytes.into(), &Default::default()).unwrap_err(),
            ImageIssue::Damaged
        );
    }
}

fn gray_jpeg(width: u16, height: u16, entropy: &[u8]) -> Vec<u8> {
    fn marker(bytes: &mut Vec<u8>, marker: u8, data: &[u8]) {
        bytes.extend([0xff, marker]);
        bytes.extend(((data.len() + 2) as u16).to_be_bytes());
        bytes.extend(data);
    }
    let mut bytes = vec![0xff, 0xd8];
    let mut quant = vec![0];
    quant.extend([1; 64]);
    marker(&mut bytes, 0xdb, &quant);
    let mut frame = vec![8];
    frame.extend(height.to_be_bytes());
    frame.extend(width.to_be_bytes());
    frame.extend([1, 1, 0x11, 0]);
    marker(&mut bytes, 0xc0, &frame);
    let mut tables = Vec::new();
    for id in [0, 0x10] {
        tables.push(id);
        tables.extend([1]);
        tables.extend([0; 15]);
        tables.push(0);
    }
    marker(&mut bytes, 0xc4, &tables);
    marker(&mut bytes, 0xda, &[1, 1, 0, 0, 63, 0]);
    bytes.extend(entropy);
    bytes.extend([0xff, 0xd9]);
    bytes
}
#[test]
fn jpeg_lookahead_must_not_supply_missing_entropy_or_skip_rows() {
    for (width, height, good) in [(8, 8, vec![0x3f]), (16, 16, vec![0]), (64, 64, vec![0; 16])] {
        assert!(decode_image(gray_jpeg(width, height, &good).into(), &Default::default()).is_ok());
        for length in 0..good.len() {
            assert_eq!(
                decode_image(
                    gray_jpeg(width, height, &good[..length]).into(),
                    &Default::default()
                )
                .unwrap_err(),
                ImageIssue::Damaged
            );
        }
    }
    let mut early_scan = gray_jpeg(64, 64, &[0]);
    early_scan.truncate(early_scan.len() - 2);
    early_scan.extend([0xff, 0xda, 0, 8, 1, 1, 0, 0, 63, 0, 0, 0xff, 0xd9]);
    assert_eq!(
        decode_image(early_scan.into(), &Default::default()).unwrap_err(),
        ImageIssue::Damaged
    );
}
#[test]
fn ordinary_megapixel_jpeg_and_progressive_frames_fit_default_limits() {
    let image = decode_image(
        gray_jpeg(1024, 1024, &vec![0; 4096]).into(),
        &Default::default(),
    )
    .unwrap();
    assert_eq!((image.info().width, image.info().height), (1024, 1024));
    assert!(
        decode_image(
            Arc::from(include_bytes!("fixtures/images/progressive.jpg").as_slice()),
            &Default::default()
        )
        .is_ok()
    );
}
#[test]
fn gif_indices_must_have_a_palette_entry() {
    let mut bytes = b"GIF89a\x01\x00\x01\x00\x80\x00\x00\0\0\0\xff\xff\xff\x2c\0\0\0\0\x01\0\x01\0\0\x02\x02\x4c\x01\0\x3b".to_vec();
    assert!(decode_image(bytes.clone().into(), &Default::default()).is_ok());
    let data = bytes.len() - 4;
    bytes[data] = 0x5c; // LZW clear, palette index 3, end; the palette has two entries.
    assert_eq!(
        decode_image(bytes.into(), &Default::default()).unwrap_err(),
        ImageIssue::Damaged
    );
}
fn webp_chunk(tag: &[u8; 4], data: &[u8]) -> Vec<u8> {
    let mut bytes = tag.to_vec();
    bytes.extend((data.len() as u32).to_le_bytes());
    bytes.extend(data);
    if data.len() & 1 != 0 {
        bytes.push(0);
    }
    bytes
}
fn webp_container(chunks: &[Vec<u8>]) -> Vec<u8> {
    let mut body = b"WEBP".to_vec();
    for chunk in chunks {
        body.extend(chunk);
    }
    let mut bytes = b"RIFF".to_vec();
    bytes.extend((body.len() as u32).to_le_bytes());
    bytes.extend(body);
    bytes
}
#[test]
fn webp_checks_all_chunks_inner_dimensions_and_partition_extents() {
    let original = CASES[3].0;
    let chunk = original[12..].to_vec();
    for bytes in [
        webp_container(&[chunk.clone(), chunk.clone()]),
        webp_container(&[chunk.clone(), webp_chunk(b"ANMF", &[0; 16])]),
        webp_container(&[webp_chunk(b"VP8X", &[0; 10]), chunk]),
    ] {
        assert_eq!(
            decode_image(bytes.into(), &Default::default()).unwrap_err(),
            ImageIssue::Damaged
        );
    }
    let lossy = include_bytes!("fixtures/images/lossy.webp");
    let mut inner = lossy[20..].to_vec();
    inner[6..10].copy_from_slice(&[255, 63, 255, 63]);
    let mut header = [0u8; 10];
    header[4] = 3;
    header[7] = 3;
    assert_eq!(
        decode_image(
            webp_container(&[webp_chunk(b"VP8X", &header), webp_chunk(b"VP8 ", &inner)]).into(),
            &Default::default()
        )
        .unwrap_err(),
        ImageIssue::Damaged
    );
    let mut bad_partition = lossy.to_vec();
    bad_partition[20..23].copy_from_slice(&[0xf0, 0xff, 0xff]);
    assert_eq!(
        decode_image(bad_partition.into(), &Default::default()).unwrap_err(),
        ImageIssue::Damaged
    );
}
#[test]
fn webp_animation_alpha_and_entropy_limits_are_checked() {
    use std::io::Cursor;
    for (bytes, frames) in [
        (include_bytes!("fixtures/images/lossy.webp").as_slice(), 1),
        (include_bytes!("fixtures/images/alpha.webp").as_slice(), 1),
        (
            include_bytes!("fixtures/images/animated.webp").as_slice(),
            2,
        ),
    ] {
        let image = decode_image(Arc::from(bytes), &Default::default()).unwrap();
        assert_eq!(image.info().frames, frames);
        assert_eq!(
            decode_image(
                Arc::from(bytes),
                &ImageLimits {
                    working_bytes: 2_097_152,
                    ..Default::default()
                }
            )
            .unwrap_err(),
            ImageIssue::TooLarge
        );
    }
    // The same entropy allowance reaches direct and compressed-alpha streams.
    for bytes in [
        CASES[3].0,
        include_bytes!("fixtures/images/alpha.webp").as_slice(),
    ] {
        let mut decoder = image_webp::WebPDecoder::new(Cursor::new(bytes)).unwrap();
        decoder.set_huffman_memory_limit(0);
        let mut output = vec![0; decoder.output_buffer_size().unwrap()];
        assert!(matches!(
            decoder.read_image(&mut output),
            Err(image_webp::DecodingError::MemoryLimitExceeded)
        ));
    }
}
#[test]
fn sparse_webp_huffman_groups_are_admitted_before_their_tables() {
    // A one-pixel meta image selects group 65535. That is legal sparse indexing,
    // but constructing 65536 groups exceeds the default working allowance.
    let mut bits = Vec::new();
    let mut write = |value: u32, count: u32| {
        for bit in 0..count {
            bits.push((value >> bit) & 1);
        }
    };
    write(0, 1); // no transforms
    write(0, 1); // no color cache
    write(1, 1); // meta-Huffman image
    write(0, 3); // 4x4 tiles
    write(0, 1); // meta-image color cache
    for value in [255, 255, 0, 255, 0] {
        write(1, 1);
        write(0, 1);
        write(1, 1);
        write(value, 8);
    }
    let mut payload = vec![0x2f, 0, 0, 0, 0];
    for part in bits.chunks(8) {
        payload.push(
            part.iter()
                .enumerate()
                .fold(0u8, |n, (i, b)| n | ((*b as u8) << i)),
        );
    }
    let image = webp_container(&[webp_chunk(b"VP8L", &payload)]);
    assert_eq!(
        decode_image(image.into(), &Default::default()).unwrap_err(),
        ImageIssue::TooLarge
    );
}
