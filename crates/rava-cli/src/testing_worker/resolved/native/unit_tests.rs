use super::*;

#[test]
fn native_mapping_retains_registered_explanations_and_partial_settlement() {
    use test_artifact::Failure;
    for failure in [
        Failure::Invalid("The destination needs one file component."),
        Failure::Changed,
        Failure::Cancelled,
        Failure::Allocation,
        Failure::Limit {
            maximum: 512,
            observed: 513,
        },
        Failure::Io(std::io::Error::from(std::io::ErrorKind::PermissionDenied)),
    ] {
        let diagnostics = artifact_failure(test_artifact::Error {
            stage: "copy executable",
            failure,
            partial_retained: true,
        });
        assert_eq!(diagnostics.len(), 1);
        diagnostics[0]
            .explanation
            .as_ref()
            .unwrap()
            .validate()
            .unwrap();
        assert!(
            diagnostics[0]
                .notes
                .iter()
                .any(|note| note.contains("partial artifact"))
        );
    }
    for error in [
        capsule::Error::Invalid("selected binding"),
        capsule::Error::Allocation,
        capsule::Error::Limit("resolved capsule metadata"),
        capsule::Error::Io(std::io::Error::from(std::io::ErrorKind::PermissionDenied)),
    ] {
        let diagnostics = capsule_failure(error);
        diagnostics[0]
            .explanation
            .as_ref()
            .unwrap()
            .validate()
            .unwrap();
    }
    active(&AtomicBool::new(true)).unwrap_err()[0]
        .explanation
        .as_ref()
        .unwrap()
        .validate()
        .unwrap();
}

#[test]
fn native_sibling_path_has_one_fixed_metadata_reservation() {
    let source = Path::new("/private/café/output");
    let path = compiled_path(source).unwrap();
    assert_eq!(path, Path::new("/private/café/output.compiled"));
    assert!(path.capacity() <= 4096);
    let exact = format!("/{}", "a".repeat(4096 - 1 - ".compiled".len()));
    assert_eq!(
        compiled_path(Path::new(&exact))
            .unwrap()
            .as_os_str()
            .as_bytes()
            .len(),
        4096
    );
    let short = format!("{exact}a");
    let failure = compiled_path(Path::new(&short)).unwrap_err();
    failure[0].explanation.as_ref().unwrap().validate().unwrap();
}
