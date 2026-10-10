//! Synthetic host configuration for native/reference task integration tests.
#[allow(dead_code, unused_imports)]
#[path = "service_host.rs"]
pub mod service_host;
use rava_host::{Grant, Host, Kind, Persistence, Request};
use std::{
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};
pub struct Control {
    done: Arc<AtomicBool>,
    thread: Option<std::thread::JoinHandle<()>>,
}
impl Drop for Control {
    fn drop(&mut self) {
        self.done.store(true, Ordering::Release);
        if let Some(thread) = self.thread.take() {
            thread.join().expect("task control thread");
        }
    }
}
pub fn configured(config: &serde_json::Value) -> (Host, Vec<Grant>, Control) {
    let port = config["port"].as_u64().unwrap_or(0) as u16;
    let (mut host, mut grants) = if config["recordings"] == true {
        service_host::configured_host(
            config["speech_port"].as_u64().unwrap() as u16,
            port,
            Path::new(config["root"].as_str().unwrap()),
            true,
            "complete",
            2_000_000,
            Duration::from_secs(10),
        )
    } else if port == 0 {
        (Host::real(), vec![])
    } else {
        service_host::configured_host(
            0,
            port,
            Path::new("."),
            false,
            "allow-partial",
            1_000_000,
            Duration::from_secs(10),
        )
    };
    let task = host
        .grant(Request {
            file_policy: None,
            name: "workers".into(),
            kind: Kind::TaskAuthority,
            root: None,
            maximum: 3,
            persistence: Persistence::Written,
            provider: None,
        })
        .unwrap();
    grants.push(task);
    let done = Arc::new(AtomicBool::new(false));
    let mut control = Control {
        done: done.clone(),
        thread: None,
    };
    if config["cancel"] == true {
        let authority = host.task_authority(task).unwrap();
        let revoker = host.task_revoker(task).unwrap();
        let marker = config["marker"].as_str().map(std::path::PathBuf::from);
        control.thread = Some(std::thread::spawn(move || {
            let until = Instant::now() + Duration::from_secs(15);
            while !done.load(Ordering::Acquire) {
                let ready = marker
                    .as_ref()
                    .map_or_else(|| authority.active() > 0, |p| p.exists());
                if ready {
                    revoker.revoke();
                    return;
                }
                assert!(Instant::now() < until, "task cancellation trigger missing");
                std::thread::sleep(Duration::from_millis(1));
            }
        }));
    }
    (host, grants, control)
}
