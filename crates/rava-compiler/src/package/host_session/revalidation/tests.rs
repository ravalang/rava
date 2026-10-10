use super::*;
use std::fs;

fn with_session(inspect: impl FnOnce(&HostSession)) {
    super::super::tests::with_session(inspect);
}
fn paths(session: &HostSession) -> [&Path; 3] {
    [
        session.inputs.selected.as_path(),
        session.selection.catalog_file().as_path(),
        session.selection.bindings_file(),
    ]
}

#[test]
fn unchanged_session_records_preserve_exact_catalog_selection_and_retained_receipt() {
    with_session(|session| {
        let catalog = Arc::as_ptr(&session.catalog);
        let receipt = session.metadata_bytes();
        let selected = session.selection.approval().catalog_digest();
        session.revalidate(0).unwrap();
        session.revalidate(8192).unwrap();
        assert_eq!(Arc::as_ptr(&session.catalog), catalog);
        assert!(std::ptr::eq(
            selected,
            session.selection.approval().catalog_digest()
        ));
        assert_eq!(session.metadata_bytes(), receipt);
    });
}

#[test]
fn changed_bytes_in_each_original_host_record_preserve_the_pinned_session() {
    for index in 0..3 {
        with_session(|session| {
            let catalog = Arc::as_ptr(&session.catalog);
            let path = paths(session)[index];
            let mut raw = fs::read(path).unwrap();
            let owner = session.catalog.canonical_bytes();
            raw.push(b'\n');
            fs::write(path, raw).unwrap();
            let error = session.revalidate(4096).unwrap_err();
            assert_eq!(error.code, "E_TOOLCHAIN");
            error.explanation.as_ref().unwrap().validate().unwrap();
            assert_eq!(Arc::as_ptr(&session.catalog), catalog);
            assert!(std::ptr::eq(owner, session.catalog.canonical_bytes()));
        });
    }
}

#[test]
fn identical_bytes_under_a_replacement_or_symlink_request_explicit_refresh() {
    for symlink in [false, true] {
        with_session(|session| {
            let original = session.selection.bindings_file();
            let moved = original.with_file_name("bindings.previous.json");
            let raw = fs::read(original).unwrap();
            let catalog = Arc::as_ptr(&session.catalog);
            fs::rename(original, &moved).unwrap();
            if symlink {
                std::os::unix::fs::symlink(&moved, original).unwrap();
            } else {
                fs::write(original, raw).unwrap();
            }
            let error = session.revalidate(0).unwrap_err();
            assert_eq!(error.code, "E_TOOLCHAIN");
            assert_eq!(Arc::as_ptr(&session.catalog), catalog);
        });
    }
}

#[test]
fn an_earlier_record_changed_during_a_later_stream_refuses_at_final_settlement() {
    with_session(|session| {
        let catalog = Arc::as_ptr(&session.catalog);
        let mut budget =
            LocalMetadataBudget::from_retained(session.metadata_bytes(), None).unwrap();
        let mut visited = 0;
        let error = session
            .inputs
            .check(&session.selection, &mut budget, &mut |index| {
                visited += 1;
                if index == 2 {
                    let path = session.inputs.selected.as_path();
                    let mut raw = fs::read(path).unwrap();
                    raw.push(b'\n');
                    fs::write(path, raw).unwrap();
                }
            })
            .unwrap_err();
        assert_eq!(visited, 3);
        assert_eq!(error.code, "E_TOOLCHAIN");
        assert_eq!(Arc::as_ptr(&session.catalog), catalog);
    });
}

#[test]
fn exact_streaming_workspace_passes_and_one_byte_short_refuses_before_opening_inputs() {
    with_session(|session| {
        let maximum = crate::package::external::MAX_METADATA_BYTES;
        let baseline = maximum - session.metadata_bytes() - WORKSPACE;
        let catalog = Arc::as_ptr(&session.catalog);
        const { assert!(WORKSPACE > READ_BYTES + PATH_WORKSPACE) };
        session.revalidate(baseline).unwrap();
        // Missing input would otherwise return E_TOOLCHAIN. The shared
        // one-byte shortage must refuse before any host file is opened.
        fs::remove_file(session.inputs.selected.as_path()).unwrap();
        let error = session.revalidate(baseline + 1).unwrap_err();
        assert_eq!(error.code, "E_LIMIT");
        assert!(error.explanation.as_ref().unwrap().facts.iter().any(|fact| {
            matches!(fact.value, rava_source::diagnostic::FactValue::Budget { maximum: Some(m), observed: Some(observed), .. } if m == maximum as u64 && observed == maximum as u64 + 1)
        }));
        assert_eq!(session.revalidate(0).unwrap_err().code, "E_TOOLCHAIN");
        assert_eq!(Arc::as_ptr(&session.catalog), catalog);
    });
}
