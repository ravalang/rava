use super::*;
use ed25519_dalek::Signer;

fn hex(text: &str) -> Vec<u8> {
    (0..text.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&text[i..i + 2], 16).unwrap())
        .collect()
}

#[test]
fn digests_are_sha256_of_the_exact_content() {
    assert_eq!(
        digest(b"").unwrap().to_vec(),
        hex("e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855")
    );
    assert_eq!(
        digest(b"abc").unwrap().to_vec(),
        hex("ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad")
    );
    assert_eq!(digest(&vec![0; MESSAGE_MAX + 1]), Err(ValueIssue::TooLarge));
    assert!(digest(&vec![0; MESSAGE_MAX]).is_ok());
}

#[test]
fn exact_values_have_exact_lengths() {
    assert_eq!(exact::<16>(&[7; 16]), Ok([7; 16]));
    assert_eq!(exact::<16>(&[7; 15]), Err(ValueIssue::Malformed));
    assert_eq!(exact::<64>(&[7; 65]), Err(ValueIssue::Malformed));
}

/// RFC 8032 section 7.1, test 1: the backend's raw Ed25519.
#[test]
fn the_backend_is_rfc_8032_ed25519() {
    let seed: [u8; 32] = exact(&hex(
        "9d61b19deffd5a60ba844af492ec2cc44449c5697b326919703bac031cae7f60",
    ))
    .unwrap();
    let public = hex("d75a980182b10ab7d54bfed3c964073a0ee172f3daa62325af021a68f707511a");
    let signing = ed25519_dalek::SigningKey::from_bytes(&seed);
    assert_eq!(signing.verifying_key().to_bytes().to_vec(), public);
    assert_eq!(
        signing.sign(b"").to_bytes().to_vec(),
        hex(
            "e5564300c360ac729086e2cc806e828a84877f1eb8e5d974d873e065224901555fb8821590a33bacc61e39701cf9b46bd25bf5f0595bbe24655141438e7a100b"
        )
    );
    assert_eq!(verification_key(&public), Ok(exact(&public).unwrap()));
}

#[test]
fn public_keys_must_decode_and_not_be_weak() {
    assert_eq!(verification_key(&[1; 31]), Err(ValueIssue::Malformed));
    // The identity point has small order.
    let mut identity = [0u8; 32];
    identity[0] = 1;
    assert_eq!(verification_key(&identity), Err(ValueIssue::Malformed));
}

#[test]
fn frames_delimit_context_and_content() {
    assert_eq!(
        frame(SIGNATURE_TAG, b"ctx", b"hi").unwrap(),
        [
            b"RAVA-SECURITY".as_slice(),
            &[0x00, 0x02],
            &[0, 0, 0, 3],
            b"ctx",
            &[0, 0, 0, 0, 0, 0, 0, 2],
            b"hi"
        ]
        .concat()
    );
    assert_eq!(frame(HMAC_TAG, b"", b"").unwrap().len(), 27);
    assert_eq!(
        frame(SIGNATURE_TAG, &[0; CONTEXT_MAX + 1], b""),
        Err(ValueIssue::TooLarge)
    );
}

#[test]
fn signatures_verify_strictly_over_the_frame() {
    let signing = ed25519_dalek::SigningKey::from_bytes(&[42; 32]);
    let key = signing.verifying_key().to_bytes();
    let signature = signing
        .sign(&frame(SIGNATURE_TAG, b"orders.v1", b"order 7").unwrap())
        .to_bytes();
    assert_eq!(
        verify_signature(&signature, b"order 7", b"orders.v1", &key),
        Ok(true)
    );
    // Another context, other content, or a changed byte is false, not a refusal.
    assert_eq!(
        verify_signature(&signature, b"order 7", b"orders.v2", &key),
        Ok(false)
    );
    assert_eq!(
        verify_signature(&signature, b"order 8", b"orders.v1", &key),
        Ok(false)
    );
    let mut changed = signature;
    changed[63] ^= 1;
    assert_eq!(
        verify_signature(&changed, b"order 7", b"orders.v1", &key),
        Ok(false)
    );
    // A signature over the raw content, without the frame, does not verify.
    let raw = signing.sign(b"order 7").to_bytes();
    assert_eq!(
        verify_signature(&raw, b"order 7", b"orders.v1", &key),
        Ok(false)
    );
    assert_eq!(
        verify_signature(&signature, b"", &[0; CONTEXT_MAX + 1], &key),
        Err(ValueIssue::TooLarge)
    );
}

#[test]
fn sealed_envelopes_check_their_grammar_without_opening() {
    let envelope = |version: u8, length: u64, ciphertext: usize| {
        [
            SEALED_MAGIC.as_slice(),
            &[version],
            &[9; 24],
            &length.to_be_bytes(),
            &vec![5; ciphertext],
            &[6; 16],
        ]
        .concat()
    };
    assert_eq!(sealed_bytes(&envelope(1, 3, 3)), Ok(()));
    assert_eq!(sealed_bytes(&envelope(1, 0, 0)), Ok(()));
    assert_eq!(
        sealed_bytes(&envelope(2, 3, 3)),
        Err(ValueIssue::UnsupportedProfile)
    );
    // Truncated, trailing or misdeclared lengths are malformed.
    assert_eq!(sealed_bytes(&envelope(1, 3, 2)), Err(ValueIssue::Malformed));
    assert_eq!(sealed_bytes(&envelope(1, 3, 4)), Err(ValueIssue::Malformed));
    assert_eq!(sealed_bytes(b"RVSB"), Err(ValueIssue::Malformed));
    assert_eq!(sealed_bytes(b"RVSX\x01"), Err(ValueIssue::Malformed));
    assert_eq!(
        sealed_bytes(&envelope(1, 3, 3)[..30]),
        Err(ValueIssue::Malformed)
    );
    assert_eq!(
        sealed_bytes(&envelope(1, MESSAGE_MAX as u64 + 1, 0)),
        Err(ValueIssue::TooLarge)
    );
}

#[test]
fn password_records_are_exactly_53_bytes_of_profile_one() {
    let record = |version: u8, extra: usize| {
        [
            RECORD_MAGIC.as_slice(),
            &[version],
            &[1; 16],
            &[2; 32],
            &vec![0; extra],
        ]
        .concat()
    };
    assert_eq!(password_record(&record(1, 0)), Ok(()));
    assert_eq!(password_record(&record(1, 1)), Err(ValueIssue::Malformed));
    assert_eq!(
        password_record(&record(1, 0)[..52]),
        Err(ValueIssue::Malformed)
    );
    assert_eq!(
        password_record(&record(3, 0)),
        Err(ValueIssue::UnsupportedProfile)
    );
    assert_eq!(password_record(b"RVSB\x01"), Err(ValueIssue::Malformed));
}

/// draft-irtf-cfrg-xchacha-03, appendix A.3.1: the backend's raw
/// XChaCha20-Poly1305, which sealing will use.
#[test]
fn the_sealing_backend_is_xchacha20_poly1305() {
    use chacha20poly1305::{
        XChaCha20Poly1305,
        aead::{AeadInOut, KeyInit},
    };
    let cipher = XChaCha20Poly1305::new_from_slice(&hex(
        "808182838485868788898a8b8c8d8e8f909192939495969798999a9b9c9d9e9f",
    ))
    .unwrap();
    let nonce = hex("404142434445464748494a4b4c4d4e4f5051525354555657");
    let aad = hex("50515253c0c1c2c3c4c5c6c7");
    let plaintext = b"Ladies and Gentlemen of the class of '99: If I could offer you only one tip for the future, sunscreen would be it.";
    let mut buffer = plaintext.to_vec();
    let tag = cipher
        .encrypt_inout_detached(
            nonce.as_slice().try_into().unwrap(),
            &aad,
            buffer.as_mut_slice().into(),
        )
        .unwrap();
    assert_eq!(
        buffer,
        hex(concat!(
            "bd6d179d3e83d43b9576579493c0e939572a1700252bfaccbed2902c21396cbb",
            "731c7f1b0b4aa6440bf3a82f4eda7e39ae64c6708c54c216cb96b72e1213b452",
            "2f8c9ba40db5d945b11b69b982c1bb9e3f3fac2bc369488f76b2383565d3fff9",
            "21f9664c97637da9768812f615c68b13b52e"
        ))
    );
    assert_eq!(tag.to_vec(), hex("c0875924c1c7987947deafd8780acf49"));
    // Opening restores the plaintext; a changed tag is refused.
    let mut opened = buffer.clone();
    cipher
        .decrypt_inout_detached(
            nonce.as_slice().try_into().unwrap(),
            &aad,
            opened.as_mut_slice().into(),
            &tag,
        )
        .unwrap();
    assert_eq!(opened, plaintext);
    let mut changed = tag;
    changed[0] ^= 1;
    assert!(
        cipher
            .decrypt_inout_detached(
                nonce.as_slice().try_into().unwrap(),
                &aad,
                buffer.as_mut_slice().into(),
                &changed,
            )
            .is_err()
    );
}

/// RFC 9106 section 5.3: the backend's raw Argon2id, version 0x13, which
/// password records will use with caller-allocated memory.
#[test]
fn the_password_backend_is_rfc_9106_argon2id() {
    use argon2::{Algorithm, Argon2, AssociatedData, Block, ParamsBuilder, Version};
    let params = ParamsBuilder::new()
        .m_cost(32)
        .t_cost(3)
        .p_cost(4)
        .output_len(32)
        .data(AssociatedData::new(&[4; 12]).unwrap())
        .build()
        .unwrap();
    let argon2 =
        Argon2::new_with_secret(&[3; 8], Algorithm::Argon2id, Version::V0x13, params).unwrap();
    let mut tag = [0u8; 32];
    argon2
        .hash_password_into_with_memory(&[1; 32], &[2; 16], &mut tag, vec![Block::new(); 32])
        .unwrap();
    assert_eq!(
        tag.to_vec(),
        hex("0d640df58d78766c08c037a34a8b53c9d01ef0452d75b65eb52520e96b01e659")
    );
}
