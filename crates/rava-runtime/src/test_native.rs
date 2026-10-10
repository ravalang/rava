// Included inside the native ABI module, which owns the documented pointer and
// callback boundary. No Runtime is created during preparation.
use crate::test_worker::Worker;
thread_local! {
    static TEST_WORKER: RefCell<Option<Worker>> = const { RefCell::new(None) };
    static TEST_ACTIVE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// # Safety
/// `binding` points to the compiler-owned 64-byte hexadecimal input digest.
#[unsafe(no_mangle)]
pub unsafe extern "C-unwind" fn rava_test_prepare(binding: *const u8, length: u64) -> i32 {
    // SAFETY: this entry has the same static-array contract as the shared helper.
    unsafe { prepare_test_worker(binding, length, None) }
}

#[unsafe(no_mangle)]
pub extern "C-unwind" fn rava_test_host() {
    let result = TEST_WORKER.with(|state| {
        let state = state.borrow();
        let worker = state.as_ref().ok_or(RuntimeError::InvalidKind)?;
        let selected = worker.selections().map_err(|e| {
            RuntimeError::Host(rava_host::HostError::internal(
                "select isolated test grants",
                e.message,
            ))
        })?;
        let mut host = crate::launch::native_host()?;
        let grants = host
            .install_selections(selected)
            .map_err(RuntimeError::Host)?;
        install_host(host, grants, Vec::new())?;
        STATE.with(|state| {
            state
                .borrow_mut()
                .set_execution_cancellation(worker.cancellation.clone())
        })
    });
    if let Err(error) = result {
        fail(error, "E_RUNTIME", 70);
    }
}

#[unsafe(no_mangle)]
pub extern "C-unwind" fn rava_test_execute(
    callback: Option<extern "C-unwind" fn() -> u64>,
    kind: u32,
    assertion: u32,
) -> i32 {
    TEST_ACTIVE.with(|active| active.set(true));
    let result = catch_unwind(AssertUnwindSafe(|| {
        let callback = callback.ok_or(RuntimeError::InvalidKind)?;
        let assertion = match assertion {
            0 => rava_core::entry::Assertion::Bool,
            1 => rava_core::entry::Assertion::Rule,
            2 => rava_core::entry::Assertion::Assessment,
            _ => return Err(RuntimeError::InvalidKind),
        };
        let value = callback();
        TEST_WORKER.with(|worker| {
            let worker = worker.borrow();
            let worker = worker.as_ref().ok_or(RuntimeError::InvalidKind)?;
            let context = crate::evidence::ProjectionContext {
                snapshot: Some(worker.analysis_snapshot()),
                declaration: worker.declaration(),
                operation: None,
            };
            STATE.with(|state| {
                let mut runtime = state.borrow_mut();
                let observation = runtime.observe_test_result(value, kind, assertion, &context)?;
                let settlement = runtime.finish_test(value, kind).err();
                Ok((observation, settlement))
            })
        })
    }));
    TEST_ACTIVE.with(|active| active.set(false));
    if !matches!(&result, Ok(Ok(_))) {
        STATE.with(|state| state.borrow_mut().settle_semantic_work());
    }
    let result = match result {
        Ok(result) => result,
        Err(payload) => Err(match payload.downcast::<RuntimeError>() {
            Ok(error) => *error,
            Err(_) => RuntimeError::Internal(crate::checks::Check::RuntimeOperationPanicked),
        }),
    };
    let mut diagnostics = Vec::new();
    let (assertion, error) = match result {
        Ok((crate::evidence::TestAssertion::Passed, error)) => ("passed", error),
        Ok((crate::evidence::TestAssertion::Failed(diagnostic), error)) => {
            diagnostics.push(*diagnostic);
            ("failed", error)
        }
        Err(error) => ("not_observed", Some(error)),
    };
    // Release host/task/runtime state before the result reaches the parent.
    let runtime = STATE.with(|state| state.replace(Runtime::default()));
    drop(runtime);
    TEST_WORKER.with(|state| {
        let Some(mut worker) = state.borrow_mut().take() else {
            return 70;
        };
        if let Some(error) = error {
            let diagnostic = diagnostics::table()
                .and_then(|table| worker.native_error(&error, table).ok())
                .unwrap_or_else(|| {
                    crate::test_worker::fault("The native test failure source could not be joined.")
                });
            diagnostics.push(diagnostic);
        }
        if worker.result(assertion, &mut diagnostics).is_ok() {
            0
        } else {
            70
        }
    })
}
