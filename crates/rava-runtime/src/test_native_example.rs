// Included in the documented native ABI module alongside test_native.rs.
thread_local! {
    static TEST_PREPARED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}
fn reserve_test_preparation() -> Result<(), String> {
    if TEST_PREPARED.with(|prepared| prepared.replace(true)) {
        Err("test worker prepared twice".into())
    } else {
        Ok(())
    }
}

/// # Safety
/// `binding` and `table` point to the compiler-owned static arrays with the
/// supplied lengths. Their contents are checked before accepting START.
#[unsafe(no_mangle)]
pub unsafe extern "C-unwind" fn rava_test_prepare_example_v1(
    binding: *const u8,
    binding_length: u64,
    table: *const u8,
    table_length: u64,
) -> i32 {
    // SAFETY: this entry has the same static-array contract as the shared helper.
    unsafe { prepare_test_worker(binding, binding_length, Some((table, table_length))) }
}

/// Shared transaction for both native test preparation entry points.
///
/// # Safety
/// Pointer arguments name the compiler-emitted static arrays and lengths.
unsafe fn prepare_test_worker(
    binding: *const u8,
    binding_length: u64,
    example: Option<(*const u8, u64)>,
) -> i32 {
    let prepare = || -> Result<i32, String> {
        reserve_test_preparation()?;
        if binding.is_null() || binding_length != 64 {
            return Err("invalid test input binding".into());
        }
        // SAFETY: the paired generated entry passes its static 64-byte array.
        let bytes = unsafe { std::slice::from_raw_parts(binding, 64) };
        let binding = std::str::from_utf8(bytes).map_err(|_| "invalid test input digest")?;
        if !rava_source::identity::valid_digest(binding) {
            return Err("invalid test input digest".into());
        }
        let example = example
            .map(|(pointer, length)| {
                let length = usize::try_from(length).map_err(|_| "invalid example table length")?;
                if pointer.is_null()
                    || length == 0
                    || length > rava_core::example_evidence::MAX_BYTES
                {
                    return Err("invalid example table length");
                }
                // SAFETY: the compiler emits one static array of this bounded length.
                Ok(unsafe { std::slice::from_raw_parts(pointer, length) })
            })
            .transpose()?;
        let table = diagnostics::table().ok_or("native diagnostic table is absent")?;
        let mut worker = Worker::inherit(rava_host::test_capsule::Engine::Native, Some(binding))?;
        worker
            .sources
            .bind_native(table)
            .map_err(|e| format!("{e:?}"))?;
        match example {
            Some(bytes) => worker.prepare_native_example(bytes, table)?,
            None if worker.requires_example_evidence() => {
                return Err("The selected example requires its compiled identity context.".into());
            }
            None => {}
        }
        if !worker.start()? {
            return Ok(1);
        }
        TEST_WORKER.with(|state| {
            *state.borrow_mut() = Some(worker);
        });
        Ok(0)
    };
    match catch_unwind(AssertUnwindSafe(prepare)) {
        Ok(Ok(status)) => status,
        _ => 70,
    }
}

#[cfg(test)]
mod example_preparation_tests {
    use super::*;
    #[test]
    fn preparation_is_reserved_once_before_native_channels_are_acquired() {
        std::thread::spawn(|| {
            assert!(reserve_test_preparation().is_ok());
            assert!(reserve_test_preparation().is_err());
            assert!(TEST_WORKER.with(|worker| worker.borrow().is_none()));
        })
        .join()
        .unwrap();
        std::thread::spawn(|| {
            let binding = [b'a'; 64];
            // SAFETY: the static-array input is valid; its wrong declared length
            // exercises rejection before reading it or acquiring any channels.
            assert_eq!(unsafe { rava_test_prepare(binding.as_ptr(), 63) }, 70);
            assert!(reserve_test_preparation().is_err());
            assert!(TEST_WORKER.with(|worker| worker.borrow().is_none()));
        })
        .join()
        .unwrap();
    }
}
