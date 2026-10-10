use super::*;
use crate::configuration_fixture;
fn fixture() -> (Capture2, CheckedConfiguration) {
    let selected = configuration_fixture::configuration(hash);
    let text = "# Café 😀\r\ndomain App\r\ndef main() ret Int =\r\n  return 42\r\n";
    let capture = Capture2 {
        schema: "rava.compiler-input".into(),
        version: 2,
        identity_profile: "resolved-v2".into(),
        root: b"/captured/encoding".to_vec(),
        configuration: Configuration {
            canonical: std::str::from_utf8(selected.canonical_bytes())
                .unwrap()
                .into(),
            digest: selected.digest().as_str().into(),
            catalog_digest: selected.catalog().digest().as_str().into(),
        },
        sources: vec![Original {
            id: 0,
            original: OriginalId {
                file: 71,
                revision: 9,
            },
            name: "/captured/encoding/main.rava".into(),
            text: text.into(),
            digest: hash(text.as_bytes()),
        }],
        project: None,
        standalone: Some(Standalone {
            source: 0,
            domain: Some("App".into()),
        }),
        standard: vec![],
        bundle_digest: rava_stdlib::BUNDLE_DIGEST.into(),
        compiler_digest: rava_stdlib::COMPILER_DIGEST.into(),
    };
    (capture, selected)
}
#[test]
fn retained_encoding_preserves_complete_source_bytes_and_the_ordinary_wire() {
    let (capture, selected) = fixture();
    let expected = serde_json::to_vec(&capture).unwrap();
    let encoded = capture.encode_with_retained(&selected, 8192).unwrap();
    assert_eq!(encoded, expected);
    assert_eq!(capture.encode(&selected).unwrap(), expected);
    let restored = Capture2::decode(&encoded, &selected, 4096).unwrap();
    assert_eq!(
        restored.sources[0].original,
        OriginalId {
            file: 71,
            revision: 9
        }
    );
    assert_eq!(restored.sources[0].text, capture.sources[0].text);
    let source = &capture.sources[0];
    let own = size_of::<Capture2>()
        + capture.root.capacity()
        + capture.sources.capacity() * size_of::<Original>()
        + [
            &capture.schema,
            &capture.identity_profile,
            &capture.compiler_digest,
            &capture.bundle_digest,
            &capture.configuration.canonical,
            &capture.configuration.digest,
            &capture.configuration.catalog_digest,
            &source.name,
            &source.digest,
            capture
                .standalone
                .as_ref()
                .unwrap()
                .domain
                .as_ref()
                .unwrap(),
        ]
        .iter()
        .map(|text| text.capacity())
        .sum::<usize>();
    assert_eq!(capture.metadata_bytes(&selected).unwrap(), own);
}
#[test]
fn encoding_admits_complete_live_peak_and_one_short_preserves_the_capture() {
    let (capture, selected) = fixture();
    let pointer = capture.sources[0].text.as_ptr();
    let source = capture.sources[0].text.clone();
    let mut low = 0;
    let mut high = MAX_METADATA;
    while low < high {
        let middle = low + (high - low).div_ceil(2);
        if capture.encode_with_retained(&selected, middle).is_ok() {
            low = middle;
        } else {
            high = middle - 1;
        }
    }
    assert!(low > 8192 && low < MAX_METADATA);
    let accepted = capture.encode_with_retained(&selected, low).unwrap();
    assert_eq!(accepted, serde_json::to_vec(&capture).unwrap());
    let errors = capture
        .encode_with_retained(&selected, low + 1)
        .unwrap_err();
    assert_eq!(errors[0].code, "E_METADATA");
    errors[0].explanation.as_ref().unwrap().validate().unwrap();
    assert_eq!(capture.sources[0].text.as_ptr(), pointer);
    assert_eq!(capture.sources[0].text, source);
}

#[test]
fn capture_producer_admits_other_live_owners_before_copies_and_preserves_originals() {
    let selected = Arc::new(configuration_fixture::configuration(hash));
    let original = rava_source::SourceStore::default()
        .add(
            "/captured-only/retained.rava",
            b"# Caf\xc3\xa9\r\ndef main() ret Int =\r\n  return 42\r\n",
            rava_source::SourceLimit::default(),
        )
        .unwrap();
    let package =
        Package::from_immutable_standalone(original.clone(), None, vec![], selected.clone(), 0)
            .unwrap();
    let baseline = package.metadata_bytes();
    let pointer = original.text().as_ptr();
    let expected = package
        .capture_resolved()
        .unwrap()
        .encode(&selected)
        .unwrap();
    let mut low = 0;
    let mut high = MAX_METADATA - baseline;
    while low < high {
        let middle = low + (high - low).div_ceil(2);
        if package.capture_resolved_with_retained(middle).is_ok() {
            low = middle;
        } else {
            high = middle - 1;
        }
    }
    assert!(low > 8192 && low < MAX_METADATA - baseline);
    let exact = package.capture_resolved_with_retained(low).unwrap();
    assert_eq!(exact.encode(&selected).unwrap(), expected);
    let errors = package
        .capture_resolved_with_retained(low + 1)
        .err()
        .unwrap();
    assert_eq!(errors[0].code, "E_METADATA");
    errors[0].explanation.as_ref().unwrap().validate().unwrap();
    assert_eq!(original.text().as_ptr(), pointer);
    assert_eq!(package.metadata_bytes(), baseline);
    assert_eq!(
        original.text().as_bytes(),
        b"# Caf\xc3\xa9\r\ndef main() ret Int =\r\n  return 42\r\n"
    );
}
