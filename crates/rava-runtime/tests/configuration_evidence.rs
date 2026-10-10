use rava_source::diagnostic::{
    FactValue, Reason,
    configuration::{Origin, Problem},
};
#[test]
fn environment_limits_retain_the_specific_setting_and_representation() {
    let error = rava_media::AudioLimits::from_lookup(|name, default| {
        Ok(if name == "RAVA_MAX_AUDIO_SAMPLE_RATE" {
            u32::MAX as u64 + 1
        } else {
            default
        })
    })
    .unwrap_err();
    assert_eq!(error.name, "RAVA_MAX_AUDIO_SAMPLE_RATE");
    assert_eq!(error.origin, Origin::Environment);
    assert_eq!(
        error.problem,
        Problem::Number {
            minimum: 0,
            maximum: u32::MAX as u64,
            observed: Some(u32::MAX as u64 + 1)
        }
    );
    let native = rava_runtime::RuntimeError::from(error.clone())
        .diagnostic("E_HOST_RUNTIME", "program launch");
    let reference = error.diagnostic("E_CONFIG");
    assert_eq!(native.explanation, reference.explanation);
    assert_eq!(native.message, reference.message);
    assert!(native.labels.is_empty());
    native.explanation.unwrap().validate().unwrap();
}
#[test]
fn stack_minimum_and_service_zero_keep_observed_values_and_defaults() {
    let error = rava_host::tasks::TaskLimits::from_lookup(|name, default| {
        Ok(if name == "RAVA_MAX_TASK_STACK_BYTES" {
            1
        } else {
            default
        })
    })
    .unwrap_err();
    assert_eq!(error.name, "RAVA_MAX_TASK_STACK_BYTES");
    assert_eq!(error.default, Some(4 * 1024 * 1024));
    assert!(matches!(
        error.problem,
        Problem::Number {
            minimum: 1048576,
            observed: Some(1),
            ..
        }
    ));
    let error = rava_services::intelligence::ServiceLimits::from_lookup(|name, default| {
        Ok(if name == "RAVA_MAX_SERVICE_OUTPUT_BYTES" {
            0
        } else {
            default
        })
    })
    .unwrap_err();
    assert_eq!(error.name, "RAVA_MAX_SERVICE_OUTPUT_BYTES");
    let d = error.diagnostic("E_CONFIG");
    assert_eq!(
        d.explanation.as_ref().unwrap().reason,
        Reason::ConfigurationNumber
    );
    assert!(
        d.explanation
            .unwrap()
            .facts
            .iter()
            .any(|f| matches!(&f.value, FactValue::Bounds { observed, .. } if observed == "0"))
    );
    let limits = rava_services::intelligence::ServiceLimits {
        units: 0,
        ..Default::default()
    };
    let error = limits.validate().unwrap_err();
    assert_eq!(error.origin, Origin::RuntimeSetting);
    assert_eq!(error.name, "service.units");
}
