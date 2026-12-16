//! Detect slow frames without counting egui's idle time between frames.

use std::io::Write;
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicU64, Ordering},
    mpsc,
};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

#[derive(Default, Clone)]
pub struct FrameInfo {
    pub blocks: usize,
    pub arrows: usize,
    pub snapshot_bytes: usize,
    pub runs: usize,
    pub messages: Vec<&'static str>,
    pub view_ms: f64,
    pub apply_ms: f64,
    pub poll_ms: f64,
    pub snapshot_ms: f64,
}

impl FrameInfo {
    fn describe(&self) -> String {
        format!(
            "view={:.1}ms apply={:.1}ms poll={:.1}ms snapshot={:.1}ms blocks={} arrows={} snapshot_bytes={} runs={} messages={:?}",
            self.view_ms,
            self.apply_ms,
            self.poll_ms,
            self.snapshot_ms,
            self.blocks,
            self.arrows,
            self.snapshot_bytes,
            self.runs,
            self.messages
        )
    }
}

enum Event {
    Warning(String),
    Stop,
}

pub struct Watchdog {
    origin: Instant,
    heartbeat: Arc<AtomicU64>,
    info: Arc<Mutex<FrameInfo>>,
    warn: Duration,
    sender: mpsc::Sender<Event>,
    thread: Option<JoinHandle<()>>,
}

impl Default for Watchdog {
    fn default() -> Self {
        Self::new()
    }
}

impl Watchdog {
    pub fn new() -> Self {
        let origin = Instant::now();
        let heartbeat = Arc::new(AtomicU64::new(0));
        let info = Arc::new(Mutex::new(FrameInfo::default()));
        let warn = threshold("CANVAS_WATCHDOG_WARN_MS", 50);
        let stuck = threshold("CANVAS_WATCHDOG_STUCK_MS", 2000);
        let (sender, receiver) = mpsc::channel();
        let watch_heartbeat = Arc::clone(&heartbeat);
        let watch_info = Arc::clone(&info);
        let thread = thread::Builder::new()
            .name("frame-watchdog".into())
            .spawn(move || {
                loop {
                    match receiver.recv_timeout(Duration::from_millis(100)) {
                        Ok(Event::Warning(message)) => log(&message),
                        Ok(Event::Stop) | Err(mpsc::RecvTimeoutError::Disconnected) => break,
                        Err(mpsc::RecvTimeoutError::Timeout) => {}
                    }
                    let started = watch_heartbeat.load(Ordering::Acquire);
                    if started != 0
                        && origin
                            .elapsed()
                            .as_millis()
                            .saturating_add(1)
                            .saturating_sub(started as u128)
                            >= stuck.as_millis()
                        && watch_heartbeat.load(Ordering::Acquire) == started
                    {
                        let detail = watch_info
                            .lock()
                            .map(|info| info.describe())
                            .unwrap_or_else(|_| "frame details unavailable".into());
                        let message = format!(
                            "canvas frame stuck for over {} ms: {detail}",
                            stuck.as_millis()
                        );
                        log(&message);
                        std::process::exit(1);
                    }
                }
            })
            .expect("could not start frame watchdog");
        Self {
            origin,
            heartbeat,
            info,
            warn,
            sender,
            thread: Some(thread),
        }
    }

    pub fn start(&self, info: FrameInfo) -> Instant {
        let now = Instant::now();
        if let Ok(mut state) = self.info.lock() {
            *state = info;
        }
        self.heartbeat.store(
            self.origin.elapsed().as_millis().min(u64::MAX as u128 - 1) as u64 + 1,
            Ordering::Release,
        );
        now
    }

    pub fn update(&self, info: &FrameInfo) {
        if let Ok(mut state) = self.info.lock() {
            *state = info.clone();
        }
    }

    pub fn finish(&self, start: Instant, info: &FrameInfo) {
        let elapsed = start.elapsed();
        self.heartbeat.store(0, Ordering::Release);
        if elapsed >= self.warn {
            let _ = self.sender.send(Event::Warning(format!(
                "slow canvas frame: {:.1}ms {}",
                elapsed.as_secs_f64() * 1000.0,
                info.describe()
            )));
        }
    }
}

impl Drop for Watchdog {
    fn drop(&mut self) {
        self.heartbeat.store(0, Ordering::Release);
        let _ = self.sender.send(Event::Stop);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

fn threshold(name: &str, default: u64) -> Duration {
    Duration::from_millis(
        std::env::var(name)
            .ok()
            .and_then(|s| s.parse::<u64>().ok())
            .filter(|n| *n > 0)
            .unwrap_or(default),
    )
}

fn log(message: &str) {
    eprintln!("{message}");
    if std::fs::create_dir_all("logs").is_ok()
        && let Ok(mut file) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open("logs/watchdog.log")
    {
        let _ = writeln!(file, "{} {message}", chrono::Utc::now().to_rfc3339());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn watchdog_ignores_idle_time_and_exits_on_stuck_frame() {
        if std::env::var_os("CANVAS_WATCHDOG_TEST_CHILD").is_some() {
            let watchdog = Watchdog::new();
            std::thread::sleep(Duration::from_millis(250));
            watchdog.start(FrameInfo {
                blocks: 7,
                messages: vec!["move_block"],
                ..Default::default()
            });
            std::thread::sleep(Duration::from_secs(2));
            panic!("watchdog did not stop a stuck frame");
        }
        let dir =
            std::env::temp_dir().join(format!("canvas-watchdog-test-{}", uuid::Uuid::now_v7()));
        std::fs::create_dir_all(&dir).unwrap();
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .arg("--exact")
            .arg("watchdog::tests::watchdog_ignores_idle_time_and_exits_on_stuck_frame")
            .env("CANVAS_WATCHDOG_TEST_CHILD", "1")
            .env("CANVAS_WATCHDOG_STUCK_MS", "100")
            .current_dir(&dir)
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(1));
        let log = std::fs::read_to_string(dir.join("logs/watchdog.log")).unwrap();
        assert!(
            log.contains("frame stuck") && log.contains("blocks=7") && log.contains("move_block"),
            "{log}"
        );
        std::fs::remove_dir_all(dir).unwrap();
    }
}
