use super::*;
use std::cell::RefCell;
use std::sync::mpsc;
thread_local! {
    static BEFORE_LOCK: RefCell<Option<Box<dyn FnOnce()>>> = RefCell::new(None);
}
pub(super) fn before_lock() {
    BEFORE_LOCK.with(|slot| {
        if let Some(hook) = slot.borrow_mut().take() {
            hook();
        }
    });
}
#[test]
fn queued_save_rechecks_revocation_without_writing_or_charging() {
    check_queued_write(None);
}
#[test]
fn queued_replace_rechecks_revocation_and_preserves_existing_bytes() {
    check_queued_write(Some(b"original"));
}
fn check_queued_write(original: Option<&[u8]>) {
    let mut parent = Host::memory();
    let grant = parent
        .grant(Request {
            file_policy: None,
            name: "output".into(),
            kind: Kind::FileWrite,
            root: Some("reports".into()),
            maximum: 1024,
            persistence: Persistence::Written,
            provider: None,
        })
        .unwrap();
    if let Some(original) = original {
        parent.seed(grant, "result", original.to_vec()).unwrap();
    }
    let expected = original.map(hash);
    let mut child = parent.fork_task().unwrap();
    let quota = parent.entries[grant.index].written.clone();
    let guard = quota.lock().unwrap();
    let (entered, ready) = mpsc::sync_channel(0);
    let writer = std::thread::spawn(move || {
        BEFORE_LOCK
            .with(|slot| *slot.borrow_mut() = Some(Box::new(move || entered.send(()).unwrap())));
        child.save(grant, "result", b"replacement", expected.as_deref())
    });
    // The hook runs after the first grant check and before the held mutex.
    ready
        .recv_timeout(std::time::Duration::from_secs(5))
        .unwrap();
    parent.revoke(grant).unwrap();
    drop(guard);
    assert_eq!(writer.join().unwrap().unwrap_err(), WriteIssue::Denied);
    assert_eq!(*quota.lock().unwrap(), 0);
    let storage = parent.files.lock().unwrap();
    assert_eq!(
        storage
            .get(&PathBuf::from("reports/result"))
            .map(|b| b.as_slice()),
        original
    );
}
#[test]
fn queued_task_cancellation_retains_file_authority_and_no_write_state() {
    use tasks::{Completion, Policy, Stop, TaskAuthority, TaskLimits};
    let mut parent = Host::memory();
    let grant = parent
        .grant(Request {
            file_policy: None,
            name: "output".into(),
            kind: Kind::FileWrite,
            root: Some("reports".into()),
            maximum: 1024,
            persistence: Persistence::Written,
            provider: None,
        })
        .unwrap();
    let child = Mutex::new(parent.fork_task().unwrap());
    let quota = parent.entries[grant.index].written.clone();
    let guard = quota.lock().unwrap();
    let authority = TaskAuthority::new(1).unwrap();
    let worker_authority = authority.clone();
    let (entered, ready) = mpsc::sync_channel(0);
    let worker = std::thread::spawn(move || {
        tasks::run(
            worker_authority,
            1,
            1,
            Policy::CollectAll,
            TaskLimits::default(),
            None,
            |_, context| {
                let entered = entered.clone();
                BEFORE_LOCK.with(|slot| {
                    *slot.borrow_mut() = Some(Box::new(move || entered.send(()).unwrap()))
                });
                let result = child.lock().unwrap().save_in_task(
                    grant,
                    "result",
                    b"payload",
                    None,
                    Some(&context),
                );
                Completion::Settled {
                    value: (result, context.may_have_external_effects()),
                    imperfect: true,
                }
            },
        )
    });
    ready
        .recv_timeout(std::time::Duration::from_secs(5))
        .unwrap();
    authority.revoke();
    drop(guard);
    let batch = worker.join().unwrap();
    assert_eq!(batch.stop, Stop::Cancelled);
    assert!(matches!(
        &batch.results[0],
        Some(Completion::Settled {
            value: (Err(WriteIssue::Interrupted(WriteState::NoWrite)), false),
            imperfect: true
        })
    ));
    assert!(parent.validate(grant, Kind::FileWrite).is_ok());
    assert_eq!(*quota.lock().unwrap(), 0);
    assert!(parent.files.lock().unwrap().is_empty());
}
