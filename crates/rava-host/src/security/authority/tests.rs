use super::*;
use crate::{IOWorkPolicy, RELEASE_CLEANUP_GRACE};

const TASK: TaskId = 1;

fn host() -> Host {
    let mut host = Host::memory();
    host.install_io_work(IOWorkPolicy::release(RELEASE_CLEANUP_GRACE).unwrap())
        .unwrap();
    host
}

fn entropy(maximum_bytes: u64, maximum_calls: u64) -> EntropyRequest {
    EntropyRequest {
        name: "entropy".into(),
        maximum_bytes,
        maximum_calls,
    }
}

fn uses(items: &[&str]) -> Vec<String> {
    items.iter().map(|item| (*item).into()).collect()
}

fn slot(name: &str, purpose: Purpose, env: &str, encoding: Encoding, items: &[&str]) -> SecretSlot {
    SecretSlot {
        name: name.into(),
        purpose,
        credential_env: env.into(),
        encoding,
        uses: uses(items),
    }
}

fn secrets(slots: Vec<SecretSlot>, create: Vec<CreateRecord>) -> SecretRequest {
    SecretRequest {
        name: "keys".into(),
        slots,
        create,
        maximum_live_handles: 8,
        maximum_live_bytes: 4096,
        maximum_operations: 100,
        maximum_password_operations: 4,
        maximum_in_flight: 4,
    }
}

fn create(purpose: Purpose, items: &[&str]) -> CreateRecord {
    CreateRecord {
        purpose,
        uses: uses(items),
    }
}

fn every_create() -> Vec<CreateRecord> {
    vec![
        create(
            Purpose::Secret,
            &["password-record", "verify-password", "export"],
        ),
        create(Purpose::EncryptionKey, &["seal", "open", "export"]),
        create(
            Purpose::AuthenticationKey,
            &["authenticate", "verify-authenticator", "export"],
        ),
        create(Purpose::SigningKey, &["sign", "verification-key", "export"]),
    ]
}

fn go() -> Cancellation {
    Cancellation::default()
}

#[test]
fn memory_hosts_have_no_entropy_until_a_test_installs_a_fixture() {
    let mut host = host();
    let grant = host.entropy_grant(entropy(1024, 16)).unwrap();
    assert_eq!(
        host.secure_bytes(grant, Some(8), &go()).unwrap(),
        Err(EntropyIssue::Unavailable)
    );
    host.install_fixture_entropy([7; 32]).unwrap();
    let first = host.secure_bytes(grant, Some(40), &go()).unwrap().unwrap();
    let second = host.secure_bytes(grant, Some(40), &go()).unwrap().unwrap();
    assert_eq!(first.len(), 40);
    assert_ne!(first, second);
    // The fixture stream is SHA-256 of the label, the seed and the counter.
    let mut context = ring::digest::Context::new(&ring::digest::SHA256);
    context.update(b"RAVA-FIXTURE-ENTROPY");
    context.update(&[7; 32]);
    context.update(&0u64.to_be_bytes());
    assert_eq!(&first[..32], context.finish().as_ref());
    // A release host cannot install one.
    assert!(Host::real().install_fixture_entropy([0; 32]).is_err());
}

#[test]
fn entropy_checks_the_grant_then_the_count_then_the_allowance() {
    let mut host = host();
    host.install_fixture_entropy([1; 32]).unwrap();
    let grant = host.entropy_grant(entropy(64, 3)).unwrap();
    assert_eq!(
        host.secure_bytes(grant, Some(ENTROPY_CALL_MAX + 1), &go())
            .unwrap(),
        Err(EntropyIssue::TooLarge)
    );
    assert_eq!(
        host.secure_bytes(grant, None, &go()).unwrap(),
        Err(EntropyIssue::TooLarge)
    );
    // Zero bytes still spend a call; 64 bytes spend the byte allowance.
    assert_eq!(
        host.secure_bytes(grant, Some(0), &go()).unwrap(),
        Ok(vec![])
    );
    assert_eq!(
        host.secure_bytes(grant, Some(65), &go()).unwrap(),
        Err(EntropyIssue::QuotaExceeded)
    );
    assert!(host.secure_bytes(grant, Some(64), &go()).unwrap().is_ok());
    assert_eq!(
        host.secure_bytes(grant, Some(0), &go()).unwrap(),
        Ok(vec![])
    );
    assert_eq!(
        host.secure_bytes(grant, Some(0), &go()).unwrap(),
        Err(EntropyIssue::QuotaExceeded)
    );
    // Cancellation comes after the allowance, which stays spent.
    let other = host.entropy_grant(EntropyRequest {
        name: "other".into(),
        maximum_bytes: 16,
        maximum_calls: 1,
    });
    let other = other.unwrap();
    let cancelled = go();
    cancelled.cancel();
    assert_eq!(
        host.secure_bytes(other, Some(8), &cancelled).unwrap(),
        Err(EntropyIssue::Cancelled)
    );
    assert_eq!(
        host.secure_bytes(other, Some(8), &go()).unwrap(),
        Err(EntropyIssue::QuotaExceeded)
    );
    host.revoke(grant).unwrap();
    assert_eq!(
        host.secure_bytes(grant, Some(ENTROPY_CALL_MAX + 1), &go())
            .unwrap(),
        Err(EntropyIssue::Denied)
    );
}

#[test]
fn slots_resolve_once_with_their_typed_states() {
    let mut host = host();
    let key = base64_of(&[9; 32]);
    let request = secrets(
        vec![
            slot(
                "password",
                Purpose::Secret,
                "APP_PASSWORD",
                Encoding::Utf8,
                &["verify-password"],
            ),
            slot("empty", Purpose::Secret, "APP_EMPTY", Encoding::Utf8, &[]),
            slot("unset", Purpose::Secret, "APP_UNSET", Encoding::Utf8, &[]),
            slot("bytes", Purpose::Secret, "APP_BYTES", Encoding::Utf8, &[]),
            slot(
                "signing",
                Purpose::SigningKey,
                "APP_SIGNING",
                Encoding::Base64,
                &["sign"],
            ),
            slot(
                "short",
                Purpose::SigningKey,
                "APP_SHORT",
                Encoding::Base64,
                &["sign"],
            ),
            slot(
                "loose",
                Purpose::SigningKey,
                "APP_LOOSE",
                Encoding::Base64,
                &["sign"],
            ),
        ],
        vec![],
    );
    let grant = host
        .secret_grant_with(
            request,
            &[
                ("APP_PASSWORD".into(), Some(b"hunter2".to_vec())),
                ("APP_EMPTY".into(), Some(vec![])),
                ("APP_BYTES".into(), Some(vec![0xff])),
                ("APP_SIGNING".into(), Some(key.clone().into_bytes())),
                ("APP_SHORT".into(), Some(base64_of(&[9; 31]).into_bytes())),
                ("APP_LOOSE".into(), Some(format!(" {key}").into_bytes())),
            ],
        )
        .unwrap();
    // The two present snapshots are retained: 7 + 0 + 32 bytes.
    assert_eq!(host.secret_usage(grant), Some((0, 39)));
    let open = |host: &Host, name: &str, purpose| host.open_slot(TASK, grant, name, purpose, &go());
    let password = open(&host, "password", Purpose::Secret).unwrap().unwrap();
    assert!(open(&host, "empty", Purpose::Secret).unwrap().is_ok());
    assert_eq!(
        open(&host, "unset", Purpose::Secret).unwrap(),
        Err(SecretIssue::Missing)
    );
    assert_eq!(
        open(&host, "bytes", Purpose::Secret).unwrap(),
        Err(SecretIssue::InvalidMaterial)
    );
    let signing = open(&host, "signing", Purpose::SigningKey)
        .unwrap()
        .unwrap();
    for name in ["short", "loose"] {
        assert_eq!(
            open(&host, name, Purpose::SigningKey).unwrap(),
            Err(SecretIssue::InvalidMaterial),
            "{name}"
        );
    }
    // An unlisted name and another purpose look the same.
    assert_eq!(
        open(&host, "nothing", Purpose::Secret).unwrap(),
        Err(SecretIssue::Denied)
    );
    assert_eq!(
        open(&host, "signing", Purpose::EncryptionKey).unwrap(),
        Err(SecretIssue::Denied)
    );
    assert_eq!(host.secret_usage(grant), Some((3, 39 + 7 + 32)));
    host.destroy_material(TASK, password, Purpose::Secret)
        .unwrap();
    host.destroy_material(TASK, signing, Purpose::SigningKey)
        .unwrap();
    assert_eq!(host.secret_usage(grant), Some((1, 39)));
    // A destroyed handle is a fault, never a typed issue.
    assert!(matches!(
        host.destroy_material(TASK, password, Purpose::Secret),
        Err(SecurityFault::Handle(_))
    ));
}

fn base64_of(bytes: &[u8]) -> String {
    use base64::Engine as _;
    base64::engine::general_purpose::STANDARD.encode(bytes)
}

#[test]
fn requests_are_checked_before_any_slot_is_read() {
    let mut host = host();
    let mut read = 0;
    for request in [
        // A key slot must be base64.
        secrets(
            vec![slot("k", Purpose::EncryptionKey, "K", Encoding::Utf8, &[])],
            vec![],
        ),
        // Uses are closed by purpose and unique.
        secrets(
            vec![slot(
                "k",
                Purpose::EncryptionKey,
                "K",
                Encoding::Base64,
                &["sign"],
            )],
            vec![],
        ),
        secrets(
            vec![slot(
                "k",
                Purpose::Secret,
                "K",
                Encoding::Utf8,
                &["export", "export"],
            )],
            vec![],
        ),
        // Slot names are unique identifiers.
        secrets(
            vec![
                slot("k", Purpose::Secret, "A", Encoding::Utf8, &[]),
                slot("k", Purpose::Secret, "B", Encoding::Utf8, &[]),
            ],
            vec![],
        ),
        secrets(
            vec![slot("1k", Purpose::Secret, "A", Encoding::Utf8, &[])],
            vec![],
        ),
        // One create record per purpose.
        secrets(
            vec![],
            vec![create(Purpose::Secret, &[]), create(Purpose::Secret, &[])],
        ),
        // A key's variable is never another purpose's slot.
        secrets(
            vec![
                slot("k", Purpose::SigningKey, "K", Encoding::Base64, &[]),
                slot("s", Purpose::Secret, "K", Encoding::Utf8, &[]),
            ],
            vec![],
        ),
    ] {
        assert!(
            host.install_secret(request.clone(), |_| {
                read += 1;
                None
            })
            .is_err(),
            "{request:?}"
        );
    }
    assert_eq!(read, 0);
    // Retained snapshots beyond the allowance fail installation.
    let mut small = secrets(
        vec![slot("p", Purpose::Secret, "P", Encoding::Utf8, &[])],
        vec![],
    );
    small.maximum_live_bytes = 4;
    assert!(
        host.secret_grant_with(small, &[("P".into(), Some(b"hello".to_vec()))])
            .is_err()
    );
}

fn keyed_host() -> (Host, Grant, Grant) {
    let mut host = host();
    host.install_fixture_entropy([3; 32]).unwrap();
    let keys = host
        .secret_grant_with(secrets(vec![], every_create()), &[])
        .unwrap();
    let entropy = host.entropy_grant(entropy(4096, 64)).unwrap();
    (host, keys, entropy)
}

#[test]
fn authentication_keys_mac_rava_frames() {
    let (host, keys, entropy) = keyed_host();
    let key = host
        .new_key(TASK, keys, entropy, Purpose::AuthenticationKey, &go())
        .unwrap()
        .unwrap();
    let tag = host
        .authenticate_bytes(TASK, key, b"order 7", b"orders.v1", &go())
        .unwrap()
        .unwrap();
    // An independent HMAC of the frame with the key's bytes agrees.
    let exported = payload(&host, key);
    let expected = ring::hmac::sign(
        &ring::hmac::Key::new(ring::hmac::HMAC_SHA256, &exported),
        &frame(HMAC_TAG, b"orders.v1", b"order 7").unwrap(),
    );
    assert_eq!(tag.as_slice(), expected.as_ref());
    let verify = |tag: &[u8], content: &[u8], context: &[u8]| {
        host.verify_authenticator(TASK, key, tag, content, context, &go())
            .unwrap()
            .unwrap()
    };
    assert!(verify(&tag, b"order 7", b"orders.v1"));
    assert!(!verify(&tag, b"order 8", b"orders.v1"));
    assert!(!verify(&tag, b"order 7", b"orders.v2"));
    let mut changed = tag;
    changed[0] ^= 1;
    assert!(!verify(&changed, b"order 7", b"orders.v1"));
    assert_eq!(
        host.authenticate_bytes(TASK, key, b"", &[0; CONTEXT_MAX + 1], &go())
            .unwrap(),
        Err(SecurityIssue::TooLarge)
    );
    host.destroy_material(TASK, key, Purpose::AuthenticationKey)
        .unwrap();
}

/// A resource's bytes, read through the table as only the host can.
fn payload(host: &Host, token: ResourceRef) -> Vec<u8> {
    let mut used = host
        .resource_lock()
        .unwrap()
        .begin_use(token, TASK)
        .unwrap();
    let bytes = used.driver.secret().unwrap().payload.to_vec();
    host.resource_lock().unwrap().end_use(used);
    bytes
}

#[test]
fn signing_keys_sign_frames_that_verify_strictly() {
    let (mut host, keys, entropy) = keyed_host();
    let export = host
        .secret_export_grant(
            SecretExportRequest {
                name: "export".into(),
                from: "keys".into(),
                purposes: vec![Purpose::SigningKey, Purpose::AuthenticationKey],
                maximum_bytes: 1024,
                maximum_calls: 8,
            },
            keys,
        )
        .unwrap();
    let key = host
        .new_key(TASK, keys, entropy, Purpose::SigningKey, &go())
        .unwrap()
        .unwrap();
    let public = host
        .verification_key_for(TASK, key, &go())
        .unwrap()
        .unwrap();
    let signature = host
        .sign_bytes(TASK, key, b"order 7", b"orders.v1", &go())
        .unwrap()
        .unwrap();
    assert_eq!(
        verify_signature(&signature, b"order 7", b"orders.v1", &public),
        Ok(true)
    );
    assert_eq!(
        verify_signature(&signature, b"order 7", b"orders.v2", &public),
        Ok(false)
    );
    // The exported seed is the Ed25519 seed of the same public key.
    let seed = host
        .export_material(TASK, key, Purpose::SigningKey, export, &go())
        .unwrap()
        .unwrap();
    let seed: [u8; 32] = seed.try_into().unwrap();
    assert_eq!(
        ed25519_dalek::SigningKey::from_bytes(&seed)
            .verifying_key()
            .to_bytes(),
        public
    );
    host.destroy_material(TASK, key, Purpose::SigningKey)
        .unwrap();
}

#[test]
fn sealed_bytes_open_only_with_the_same_key_and_context() {
    let (host, keys, entropy) = keyed_host();
    let key = host
        .new_key(TASK, keys, entropy, Purpose::EncryptionKey, &go())
        .unwrap()
        .unwrap();
    let other = host
        .new_key(TASK, keys, entropy, Purpose::EncryptionKey, &go())
        .unwrap()
        .unwrap();
    let envelope = host
        .seal_bytes(TASK, key, entropy, b"attack at dawn", b"orders.v1", &go())
        .unwrap()
        .unwrap();
    assert_eq!(envelope.len(), SEALED_OVERHEAD + 14);
    assert_eq!(sealed_bytes(&envelope), Ok(()));
    let again = host
        .seal_bytes(TASK, key, entropy, b"attack at dawn", b"orders.v1", &go())
        .unwrap()
        .unwrap();
    // A fresh nonce each time.
    assert_ne!(envelope[5..29], again[5..29]);
    let open = |key, envelope: &[u8], context: &[u8]| {
        host.open_bytes(TASK, key, envelope, context, &go())
            .unwrap()
    };
    assert_eq!(
        open(key, &envelope, b"orders.v1"),
        Ok(b"attack at dawn".to_vec())
    );
    assert_eq!(
        open(key, &envelope, b"orders.v2"),
        Err(SecurityIssue::AuthenticationFailed)
    );
    assert_eq!(
        open(other, &envelope, b"orders.v1"),
        Err(SecurityIssue::AuthenticationFailed)
    );
    let mut changed = envelope.clone();
    changed[40] ^= 1;
    assert_eq!(
        open(key, &changed, b"orders.v1"),
        Err(SecurityIssue::AuthenticationFailed)
    );
    // Empty content still authenticates its context.
    let empty = host
        .seal_bytes(TASK, key, entropy, b"", b"ctx", &go())
        .unwrap()
        .unwrap();
    assert_eq!(open(key, &empty, b"ctx"), Ok(vec![]));
    assert_eq!(
        open(key, &empty, b"other"),
        Err(SecurityIssue::AuthenticationFailed)
    );
    // The envelope is the backend's XChaCha20-Poly1305 with Rava's data.
    let exported: [u8; 32] = payload(&host, key).try_into().unwrap();
    assert_eq!(
        open_reference(&exported, &envelope, b"orders.v1"),
        b"attack at dawn"
    );
    for token in [key, other] {
        host.destroy_material(TASK, token, Purpose::EncryptionKey)
            .unwrap();
    }
}

fn open_reference(key: &[u8; 32], envelope: &[u8], context: &[u8]) -> Vec<u8> {
    use chacha20poly1305::{
        XChaCha20Poly1305,
        aead::{AeadInOut, KeyInit},
    };
    let nonce: [u8; 24] = envelope[5..29].try_into().unwrap();
    let mut data = b"RVSB\x01".to_vec();
    data.extend_from_slice(&envelope[5..37]);
    data.extend_from_slice(&(context.len() as u32).to_be_bytes());
    data.extend_from_slice(context);
    let mut body = envelope[37..envelope.len() - 16].to_vec();
    let tag: [u8; 16] = envelope[envelope.len() - 16..].try_into().unwrap();
    XChaCha20Poly1305::new_from_slice(key)
        .unwrap()
        .decrypt_inout_detached(
            nonce.as_slice().try_into().unwrap(),
            &data,
            body.as_mut_slice().into(),
            (&tag).into(),
        )
        .unwrap();
    body
}

#[test]
fn password_records_verify_the_same_password_only() {
    let (host, keys, entropy) = keyed_host();
    let password = host
        .protect_bytes(TASK, keys, b"correct horse", &go())
        .unwrap()
        .unwrap();
    let wrong = host
        .protect_bytes(TASK, keys, b"battery staple", &go())
        .unwrap()
        .unwrap();
    let record = host
        .password_record(TASK, password, entropy, &go())
        .unwrap()
        .unwrap();
    assert_eq!(password_record(&record), Ok(()));
    // The verifier is Argon2id of the password with the record's salt.
    let salt: [u8; 16] = record[5..21].try_into().unwrap();
    assert_eq!(
        &*derive_password(b"correct horse", &salt).unwrap(),
        &record[21..]
    );
    let verify = |token| {
        host.verify_password(TASK, token, &record, &go())
            .unwrap()
            .unwrap()
    };
    assert!(verify(password));
    assert!(!verify(wrong));
    for token in [password, wrong] {
        host.destroy_material(TASK, token, Purpose::Secret).unwrap();
    }
}

#[test]
fn budgets_refuse_before_any_work_and_busy_is_not_queued() {
    let mut host = host();
    host.install_fixture_entropy([5; 32]).unwrap();
    let mut request = secrets(vec![], every_create());
    request.maximum_live_handles = 1;
    request.maximum_operations = 3;
    let keys = host.secret_grant_with(request, &[]).unwrap();
    let entropy_grant = host.entropy_grant(entropy(4096, 64)).unwrap();
    let key = host
        .new_key(TASK, keys, entropy_grant, Purpose::AuthenticationKey, &go())
        .unwrap()
        .unwrap();
    // One live handle at most.
    assert_eq!(
        host.protect_bytes(TASK, keys, b"x", &go()).unwrap(),
        Err(SecretIssue::QuotaExceeded)
    );
    assert!(
        host.authenticate_bytes(TASK, key, b"a", b"", &go())
            .unwrap()
            .is_ok()
    );
    // The third operation was the last.
    assert!(
        host.authenticate_bytes(TASK, key, b"a", b"", &go())
            .unwrap()
            .is_ok()
    );
    assert_eq!(
        host.authenticate_bytes(TASK, key, b"a", b"", &go())
            .unwrap(),
        Err(SecurityIssue::SecretFailure(SecretIssue::QuotaExceeded))
    );
    // Destroy spends nothing and frees the handle.
    host.destroy_material(TASK, key, Purpose::AuthenticationKey)
        .unwrap();
    assert_eq!(host.secret_usage(keys), Some((0, 0)));
    // No in-flight capacity is Busy.
    let mut busy = secrets(vec![], every_create());
    busy.name = "busy".into();
    busy.maximum_in_flight = 0;
    let busy = host.secret_grant_with(busy, &[]).unwrap();
    assert_eq!(
        host.protect_bytes(TASK, busy, b"x", &go()).unwrap(),
        Err(SecretIssue::Busy)
    );
    // Too much material is TooLarge before any budget.
    assert_eq!(
        host.protect_bytes(TASK, busy, &vec![0; SECRET_MAX + 1], &go())
            .unwrap(),
        Err(SecretIssue::TooLarge)
    );
    // A missing create record is Denied before the length.
    let mut bare = secrets(vec![], vec![]);
    bare.name = "bare".into();
    let bare = host.secret_grant_with(bare, &[]).unwrap();
    assert_eq!(
        host.protect_bytes(TASK, bare, &vec![0; SECRET_MAX + 1], &go())
            .unwrap(),
        Err(SecretIssue::Denied)
    );
    assert_eq!(
        host.new_key(TASK, bare, entropy_grant, Purpose::SigningKey, &go())
            .unwrap(),
        Err(SecurityIssue::SecretFailure(SecretIssue::Denied))
    );
}

#[test]
fn exports_need_both_authorities_and_a_listed_purpose() {
    let (mut host, keys, entropy) = keyed_host();
    let mut no_export = secrets(vec![], vec![create(Purpose::Secret, &["verify-password"])]);
    no_export.name = "plain".into();
    let plain = host.secret_grant_with(no_export, &[]).unwrap();
    let export = host
        .secret_export_grant(
            SecretExportRequest {
                name: "export".into(),
                from: "keys".into(),
                purposes: vec![Purpose::Secret],
                maximum_bytes: 6,
                maximum_calls: 8,
            },
            keys,
        )
        .unwrap();
    let secret = host
        .protect_bytes(TASK, keys, b"abc", &go())
        .unwrap()
        .unwrap();
    let key = host
        .new_key(TASK, keys, entropy, Purpose::EncryptionKey, &go())
        .unwrap()
        .unwrap();
    let unexportable = host
        .protect_bytes(TASK, plain, b"abc", &go())
        .unwrap()
        .unwrap();
    let export_of = |token, purpose| {
        host.export_material(TASK, token, purpose, export, &go())
            .unwrap()
    };
    assert_eq!(export_of(secret, Purpose::Secret), Ok(b"abc".to_vec()));
    // The purpose is not listed; the origin has no export use.
    assert_eq!(
        export_of(key, Purpose::EncryptionKey),
        Err(SecretIssue::Denied)
    );
    assert_eq!(
        export_of(unexportable, Purpose::Secret),
        Err(SecretIssue::Denied)
    );
    // Six bytes of allowance: the second export of three fits, a third does not.
    assert_eq!(export_of(secret, Purpose::Secret), Ok(b"abc".to_vec()));
    assert_eq!(
        export_of(secret, Purpose::Secret),
        Err(SecretIssue::QuotaExceeded)
    );
    // An export grant names its origin; another grant's export is refused.
    assert!(
        host.secret_export_grant(
            SecretExportRequest {
                name: "wrong".into(),
                from: "keys".into(),
                purposes: vec![],
                maximum_bytes: 0,
                maximum_calls: 0,
            },
            plain,
        )
        .is_err()
    );
    host.destroy_material(TASK, secret, Purpose::Secret)
        .unwrap();
    host.destroy_material(TASK, key, Purpose::EncryptionKey)
        .unwrap();
    host.destroy_material(TASK, unexportable, Purpose::Secret)
        .unwrap();
}

#[test]
fn revocation_wipes_payloads_and_destroy_stays_admitted() {
    let mut host = host();
    host.install_fixture_entropy([6; 32]).unwrap();
    let keys = host
        .secret_grant_with(
            secrets(
                vec![slot("p", Purpose::Secret, "P", Encoding::Utf8, &["export"])],
                every_create(),
            ),
            &[("P".into(), Some(b"hunter2".to_vec()))],
        )
        .unwrap();
    let entropy = host.entropy_grant(entropy(4096, 64)).unwrap();
    let opened = host
        .open_slot(TASK, keys, "p", Purpose::Secret, &go())
        .unwrap()
        .unwrap();
    let key = host
        .new_key(TASK, keys, entropy, Purpose::AuthenticationKey, &go())
        .unwrap()
        .unwrap();
    assert_eq!(host.secret_usage(keys), Some((2, 7 + 7 + 32)));
    host.revoke(keys).unwrap();
    // The snapshot and both payloads are wiped; the handles remain owned.
    assert_eq!(host.secret_usage(keys), Some((2, 0)));
    assert!(matches!(
        host.resource_lock().unwrap().begin_use(opened, TASK),
        Err(Refusal::Revoked)
    ));
    assert_eq!(
        host.authenticate_bytes(TASK, key, b"a", b"", &go())
            .unwrap(),
        Err(SecurityIssue::SecretFailure(SecretIssue::Denied))
    );
    assert_eq!(
        host.open_slot(TASK, keys, "p", Purpose::Secret, &go())
            .unwrap(),
        Err(SecretIssue::Denied)
    );
    host.destroy_material(TASK, opened, Purpose::Secret)
        .unwrap();
    host.destroy_material(TASK, key, Purpose::AuthenticationKey)
        .unwrap();
    assert_eq!(host.secret_usage(keys), Some((0, 0)));
}

#[test]
fn another_task_cannot_use_or_destroy_a_key() {
    let (host, keys, entropy) = keyed_host();
    let key = host
        .new_key(TASK, keys, entropy, Purpose::SigningKey, &go())
        .unwrap()
        .unwrap();
    assert!(matches!(
        host.sign_bytes(TASK + 1, key, b"", b"", &go()),
        Err(SecurityFault::Handle(Refusal::WrongTask))
    ));
    assert!(matches!(
        host.destroy_material(TASK + 1, key, Purpose::SigningKey),
        Err(SecurityFault::Handle(Refusal::WrongTask))
    ));
    // The kind is part of the token.
    assert!(matches!(
        host.destroy_material(TASK, key, Purpose::Secret),
        Err(SecurityFault::Handle(Refusal::WrongKind))
    ));
    host.destroy_material(TASK, key, Purpose::SigningKey)
        .unwrap();
}

#[test]
fn manifests_spell_the_three_requests_with_every_field() {
    let manifest = r#"
[grants.entropy]
kind = "entropy"
maximum_bytes = 4096
maximum_calls = 64

[grants.keys]
kind = "secret"
slots = [{ name = "signing", purpose = "signing-key", credential_env = "APP_SIGNING_KEY", encoding = "base64", uses = ["sign", "verification-key"] }]
create = [{ purpose = "secret", uses = ["password-record", "verify-password"] }]
maximum_live_handles = 8
maximum_live_bytes = 65536
maximum_operations = 1000
maximum_password_operations = 4
maximum_in_flight = 4

[grants.export]
kind = "secret-export"
from = "keys"
purposes = ["secret"]
maximum_bytes = 1024
maximum_calls = 4
"#;
    let parameters = [
        (
            "source".to_string(),
            "Rava.Security.EntropyGrant".to_string(),
        ),
        ("keys".to_string(), "Rava.Security.SecretGrant".to_string()),
        (
            "export".to_string(),
            "Rava.Security.SecretExportGrant".to_string(),
        ),
    ];
    let mappings = [
        "source=entropy".to_string(),
        "keys=keys".to_string(),
        "export=export".to_string(),
    ];
    let selected =
        crate::launch_selections(manifest, Path::new("/"), &mappings, &parameters).unwrap();
    assert_eq!(selected.security.len(), 3);
    match &selected.security["keys"] {
        SecurityRequest::Secret(request) => {
            assert_eq!(request.slots[0].purpose, Purpose::SigningKey);
            assert_eq!(
                request.create[0].uses,
                uses(&["password-record", "verify-password"])
            );
        }
        other => panic!("{other:?}"),
    }
    let mut host = host();
    let grants = host.install_selections(selected.clone()).unwrap();
    assert_eq!(grants.len(), 3);
    // The export grant names the selected secret grant.
    for broken in [
        manifest.replace("maximum_calls = 64\n", ""),
        manifest.replace(
            "maximum_in_flight = 4\n",
            "maximum_in_flight = 4\nextra = 1\n",
        ),
        manifest.replace("from = \"keys\"", "from = \"entropy\""),
        manifest.replace("maximum_bytes = 4096", "maximum_bytes = -1"),
        manifest.replace("purpose = \"signing-key\"", "purpose = \"key\""),
        manifest.replace(
            "uses = [\"sign\", \"verification-key\"]",
            "uses = [\"seal\"]",
        ),
        format!(
            "{manifest}\n[grants.service]\nkind = \"provider\"\ncredential_env = \"APP_SIGNING_KEY\"\n"
        ),
    ] {
        assert!(
            crate::launch_selections(&broken, Path::new("/"), &mappings, &parameters).is_err(),
            "{broken}"
        );
    }
    // Selecting the export grant without its secret grant fails installation.
    let alone = crate::launch_selections(
        manifest,
        Path::new("/"),
        &["export=export".to_string()],
        &parameters[2..],
    )
    .unwrap();
    assert!(host.install_selections(alone).is_err());
}

use std::path::Path;

/// RFC 4231 test case 2: the backend's raw HMAC-SHA256.
#[test]
fn the_mac_backend_is_rfc_4231_hmac_sha256() {
    let key = ring::hmac::Key::new(ring::hmac::HMAC_SHA256, b"Jefe");
    let tag = ring::hmac::sign(&key, b"what do ya want for nothing?");
    let expected: Vec<u8> = (0..32)
        .map(|i| {
            u8::from_str_radix(
                &"5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843"
                    [2 * i..2 * i + 2],
                16,
            )
            .unwrap()
        })
        .collect();
    assert_eq!(tag.as_ref(), expected.as_slice());
    assert!(ring::hmac::verify(&key, b"what do ya want for nothing?", &expected).is_ok());
}

/// A signature whose scalar has the group order added is malleable: strict
/// verification gives `perfect false`, never a refusal.
#[test]
fn malleable_and_small_order_signatures_are_false() {
    use ed25519_dalek::Signer;
    let signing = ed25519_dalek::SigningKey::from_bytes(&[11; 32]);
    let key = signing.verifying_key().to_bytes();
    let framed = frame(SIGNATURE_TAG, b"ctx", b"content").unwrap();
    let signature = signing.sign(&framed).to_bytes();
    assert_eq!(
        verify_signature(&signature, b"content", b"ctx", &key),
        Ok(true)
    );
    // L = 2^252 + 27742317777372353535851937790883648493, little-endian.
    const ORDER: [u8; 32] = [
        0xed, 0xd3, 0xf5, 0x5c, 0x1a, 0x63, 0x12, 0x58, 0xd6, 0x9c, 0xf7, 0xa2, 0xde, 0xf9, 0xde,
        0x14, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0x10,
    ];
    let mut malleable = signature;
    let mut carry = 0u16;
    for (byte, order) in malleable[32..].iter_mut().zip(ORDER) {
        let sum = u16::from(*byte) + u16::from(order) + carry;
        *byte = sum as u8;
        carry = sum >> 8;
    }
    assert_eq!(carry, 0);
    assert_eq!(
        verify_signature(&malleable, b"content", b"ctx", &key),
        Ok(false)
    );
    // An all-zero signature has a small-order R and a zero scalar.
    assert_eq!(
        verify_signature(&[0; 64], b"content", b"ctx", &key),
        Ok(false)
    );
}

#[test]
fn passwords_are_exact_bytes_up_to_1024() {
    let (host, keys, entropy) = keyed_host();
    let long = host
        .protect_bytes(TASK, keys, &[b'a'; PASSWORD_MAX + 1], &go())
        .unwrap()
        .unwrap();
    assert_eq!(
        host.password_record(TASK, long, entropy, &go()).unwrap(),
        Err(SecurityIssue::TooLarge)
    );
    host.destroy_material(TASK, long, Purpose::Secret).unwrap();
    // NUL and non-ASCII bytes are ordinary; canonically equivalent Unicode
    // spellings stay distinct after explicit encoding.
    let salt = [4; 16];
    let precomposed = derive_password("caf\u{e9}\0".as_bytes(), &salt).unwrap();
    let decomposed = derive_password("cafe\u{301}\0".as_bytes(), &salt).unwrap();
    assert_ne!(*precomposed, *decomposed);
    assert_eq!(
        *derive_password(&[b'a'; PASSWORD_MAX], &salt).unwrap(),
        *derive_password(&[b'a'; PASSWORD_MAX], &salt).unwrap()
    );
}

#[test]
fn a_zero_count_asks_no_provider_and_children_share_the_allowance() {
    let mut host = host();
    host.install_fixture_entropy([8; 32]).unwrap();
    let grant = host.entropy_grant(entropy(48, 8)).unwrap();
    assert_eq!(
        host.secure_bytes(grant, Some(0), &go()).unwrap(),
        Ok(vec![])
    );
    // The fixture's first block is still unused.
    let first = host.secure_bytes(grant, Some(32), &go()).unwrap().unwrap();
    let mut context = ring::digest::Context::new(&ring::digest::SHA256);
    context.update(b"RAVA-FIXTURE-ENTROPY");
    context.update(&[8; 32]);
    context.update(&0u64.to_be_bytes());
    assert_eq!(first.as_slice(), context.finish().as_ref());
    // A child task's host spends the same allowance.
    let child = host.fork_task().unwrap();
    assert!(child.secure_bytes(grant, Some(16), &go()).unwrap().is_ok());
    assert_eq!(
        host.secure_bytes(grant, Some(1), &go()).unwrap(),
        Err(EntropyIssue::QuotaExceeded)
    );
}

#[test]
fn keys_nonces_and_salts_draw_their_exact_byte_counts() {
    let mut host = host();
    host.install_fixture_entropy([9; 32]).unwrap();
    let keys = host
        .secret_grant_with(secrets(vec![], every_create()), &[])
        .unwrap();
    // 32 for the key, 24 for one nonce, 16 for one salt: exactly 72.
    let entropy_grant = host.entropy_grant(entropy(72, 8)).unwrap();
    let key = host
        .new_key(TASK, keys, entropy_grant, Purpose::EncryptionKey, &go())
        .unwrap()
        .unwrap();
    assert!(
        host.seal_bytes(TASK, key, entropy_grant, b"x", b"", &go())
            .unwrap()
            .is_ok()
    );
    let password = host
        .protect_bytes(TASK, keys, b"pw", &go())
        .unwrap()
        .unwrap();
    assert!(
        host.password_record(TASK, password, entropy_grant, &go())
            .unwrap()
            .is_ok()
    );
    assert_eq!(
        host.secure_bytes(entropy_grant, Some(1), &go()).unwrap(),
        Err(EntropyIssue::QuotaExceeded)
    );
    assert_eq!(
        host.seal_bytes(TASK, key, entropy_grant, b"x", b"", &go())
            .unwrap(),
        Err(SecurityIssue::EntropyFailure(EntropyIssue::QuotaExceeded))
    );
    // A key origin refuses its 2^32nd seal; the count is never refunded.
    let generated = lock(host.shared_authority().unwrap()).generated;
    let fresh = host.entropy_grant(EntropyRequest {
        name: "fresh".into(),
        maximum_bytes: 1024,
        maximum_calls: 8,
    });
    let fresh = fresh.unwrap();
    lock(host.shared_authority().unwrap())
        .seals
        .insert(Origin::Generated(generated - 1), MAX_SEALS);
    assert_eq!(
        host.seal_bytes(TASK, key, fresh, b"x", b"", &go()).unwrap(),
        Err(SecurityIssue::SecretFailure(SecretIssue::QuotaExceeded))
    );
    host.destroy_material(TASK, key, Purpose::EncryptionKey)
        .unwrap();
    host.destroy_material(TASK, password, Purpose::Secret)
        .unwrap();
}

#[test]
fn native_scratch_beyond_the_launch_ceiling_is_busy() {
    let (host, keys, entropy) = keyed_host();
    let key = host
        .new_key(TASK, keys, entropy, Purpose::AuthenticationKey, &go())
        .unwrap()
        .unwrap();
    lock(host.shared_authority().unwrap()).scratch = rava_source::security::MAX_NATIVE_SCRATCH - 27;
    // The frame of one content byte needs 28 bytes.
    assert_eq!(
        host.authenticate_bytes(TASK, key, b"a", b"", &go())
            .unwrap(),
        Err(SecurityIssue::SecretFailure(SecretIssue::Busy))
    );
    assert!(
        host.authenticate_bytes(TASK, key, b"", b"", &go())
            .unwrap()
            .is_ok()
    );
    lock(host.shared_authority().unwrap()).scratch = 0;
    host.destroy_material(TASK, key, Purpose::AuthenticationKey)
        .unwrap();
}

#[test]
fn two_origins_keep_independent_copies_of_one_credential() {
    let mut host = host();
    let request = |name: &str| SecretRequest {
        name: name.into(),
        ..secrets(
            vec![slot("p", Purpose::Secret, "SHARED", Encoding::Utf8, &[])],
            vec![],
        )
    };
    let values = [("SHARED".to_string(), Some(b"hunter2".to_vec()))];
    let first = host.secret_grant_with(request("first"), &values).unwrap();
    let second = host.secret_grant_with(request("second"), &values).unwrap();
    assert_eq!(host.secret_usage(first), Some((0, 7)));
    assert_eq!(host.secret_usage(second), Some((0, 7)));
    host.revoke(first).unwrap();
    assert_eq!(host.secret_usage(first), Some((0, 0)));
    let opened = host
        .open_slot(TASK, second, "p", Purpose::Secret, &go())
        .unwrap()
        .unwrap();
    assert_eq!(payload(&host, opened), b"hunter2");
    host.destroy_material(TASK, opened, Purpose::Secret)
        .unwrap();
}

#[test]
fn a_decrypt_only_slot_opens_old_envelopes_and_cannot_seal() {
    let mut host = host();
    host.install_fixture_entropy([10; 32]).unwrap();
    let key = base64_of(&[12; 32]);
    let values = [("KEY".to_string(), Some(key.into_bytes()))];
    let rotated = |name: &str, uses_: &[&str]| SecretRequest {
        name: name.into(),
        ..secrets(
            vec![slot(
                "key",
                Purpose::EncryptionKey,
                "KEY",
                Encoding::Base64,
                uses_,
            )],
            vec![],
        )
    };
    let current = host
        .secret_grant_with(rotated("current", &["seal", "open"]), &values)
        .unwrap();
    let retained = host
        .secret_grant_with(rotated("retained", &["open"]), &values)
        .unwrap();
    let entropy = host.entropy_grant(entropy(1024, 8)).unwrap();
    let writer = host
        .open_slot(TASK, current, "key", Purpose::EncryptionKey, &go())
        .unwrap()
        .unwrap();
    let reader = host
        .open_slot(TASK, retained, "key", Purpose::EncryptionKey, &go())
        .unwrap()
        .unwrap();
    let envelope = host
        .seal_bytes(TASK, writer, entropy, b"old data", b"v1", &go())
        .unwrap()
        .unwrap();
    assert_eq!(
        host.open_bytes(TASK, reader, &envelope, b"v1", &go())
            .unwrap(),
        Ok(b"old data".to_vec())
    );
    assert_eq!(
        host.seal_bytes(TASK, reader, entropy, b"new", b"v1", &go())
            .unwrap(),
        Err(SecurityIssue::SecretFailure(SecretIssue::Denied))
    );
    // Revoking the write-capable grant leaves the decrypt-only one working.
    host.revoke(current).unwrap();
    assert_eq!(
        host.seal_bytes(TASK, writer, entropy, b"new", b"v1", &go())
            .unwrap(),
        Err(SecurityIssue::SecretFailure(SecretIssue::Denied))
    );
    assert!(
        host.open_bytes(TASK, reader, &envelope, b"v1", &go())
            .unwrap()
            .is_ok()
    );
    host.destroy_material(TASK, writer, Purpose::EncryptionKey)
        .unwrap();
    host.destroy_material(TASK, reader, Purpose::EncryptionKey)
        .unwrap();
}

/// Password records derive with Argon2id v=0x13 at m = 65,536 KiB, t = 3, p = 4 and 32 bytes; a
/// change of any parameter would leave every stored record unverifiable. The answer was computed
/// independently with OpenSSL 3.6's ARGON2ID (`openssl kdf -keylen 32 -kdfopt
/// pass:"a long and memorable passphrase" -kdfopt hexsalt:000102030405060708090a0b0c0d0e0f
/// -kdfopt iter:3 -kdfopt memcost:65536 -kdfopt lanes:4 -kdfopt version:19 ARGON2ID`).
#[test]
fn argon2id_at_the_production_parameters_matches_an_independent_answer() {
    let salt: [u8; 16] = std::array::from_fn(|index| index as u8);
    let derived = derive_password(b"a long and memorable passphrase", &salt).unwrap();
    let expected: Vec<u8> = (0..64)
        .step_by(2)
        .map(|index| {
            u8::from_str_radix(
                &"8713deeefed90bfec8941fb4068ff47bb52d35cfa504a9594cb1e28ea0a49499"
                    [index..index + 2],
                16,
            )
            .unwrap()
        })
        .collect();
    assert_eq!(derived.as_slice(), expected.as_slice());
}
