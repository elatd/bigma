//! Live progress for the UI: a shared snapshot, updated by the engine and
//! pushed to a sink a few times per second (never per byte).

use crate::figma::ApiStatsSnapshot;
use crate::util::now_ms;
use serde::Serialize;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

#[derive(Debug, Clone, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct CurrentFile {
    pub key: String,
    pub name: String,
    pub path_label: String,
    pub step: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub thumbnail_url: Option<String>,
    pub started_ms: u64,
}

#[derive(Debug, Clone, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct RecentFile {
    pub key: String,
    pub name: String,
    pub path_label: String,
    pub status: String,
    /// Absolute path of a small local cover image, when there is one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cover: Option<String>,
    pub screens: usize,
    pub unchanged: bool,
}

#[derive(Debug, Clone, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct Waiting {
    pub reason: String,
    pub until_ms: u64,
}

#[derive(Debug, Clone, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct Progress {
    /// preparing | archiving | finishing | verifying | done
    pub phase: String,
    pub files_total: usize,
    pub files_done: usize,
    pub files_complete: usize,
    pub files_partial: usize,
    pub files_failed: usize,
    pub files_unchanged: usize,
    pub screens_found: usize,
    pub screens_done: usize,
    pub images_done: usize,
    pub bytes_written: u64,
    pub percent: f64,
    pub current: Vec<CurrentFile>,
    pub recent: Vec<RecentFile>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub waiting: Option<Waiting>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub eta_secs: Option<u64>,
    pub started_at_ms: u64,
    pub api: ApiStatsSnapshot,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    /// Per-file (weight, fraction complete), for the overall percentage.
    #[serde(skip)]
    pub work: HashMap<String, (f64, f64)>,
}

impl Progress {
    fn recompute(&mut self) {
        let total: f64 = self.work.values().map(|(w, _)| *w).sum();
        let done: f64 = self.work.values().map(|(w, f)| w * f.clamp(0.0, 1.0)).sum();
        self.percent = if total > 0.0 { (done / total * 100.0).clamp(0.0, 100.0) } else { 0.0 };
        let elapsed = now_ms().saturating_sub(self.started_at_ms) as f64 / 1000.0;
        self.eta_secs = if done >= 0.5 && elapsed > 15.0 && total > done {
            let speed = done / elapsed;
            Some(((total - done) / speed).round() as u64)
        } else {
            None
        };
    }
}

pub type ProgressSink = Arc<dyn Fn(&Progress) + Send + Sync>;

pub struct ProgressTracker {
    state: Mutex<Progress>,
    dirty: AtomicBool,
    sink: Option<ProgressSink>,
}

impl ProgressTracker {
    pub fn new(sink: Option<ProgressSink>) -> Arc<Self> {
        Arc::new(ProgressTracker {
            state: Mutex::new(Progress { phase: "preparing".into(), started_at_ms: now_ms(), ..Default::default() }),
            dirty: AtomicBool::new(true),
            sink,
        })
    }

    pub fn update(&self, f: impl FnOnce(&mut Progress)) {
        let mut g = self.state.lock().unwrap();
        f(&mut g);
        g.recompute();
        self.dirty.store(true, Ordering::Release);
    }

    pub fn set_work(&self, key: &str, weight: f64, fraction: f64) {
        self.update(|p| {
            p.work.insert(key.to_string(), (weight, fraction));
        });
    }

    pub fn set_step(&self, key: &str, step: &str, fraction: f64) {
        self.update(|p| {
            if let Some(c) = p.current.iter_mut().find(|c| c.key == key) {
                c.step = step.to_string();
            }
            if let Some(w) = p.work.get_mut(key) {
                w.1 = w.1.max(fraction);
            }
        });
    }

    pub fn snapshot(&self) -> Progress {
        self.state.lock().unwrap().clone()
    }

    pub fn flush(&self) {
        if self.dirty.swap(false, Ordering::AcqRel) {
            if let Some(s) = &self.sink {
                let snap = self.snapshot();
                s(&snap);
            }
        }
    }

    /// Push snapshots to the sink every 250 ms until `stop` is cancelled.
    pub fn spawn_ticker(self: &Arc<Self>, stop: tokio_util::sync::CancellationToken) -> tokio::task::JoinHandle<()> {
        let me = self.clone();
        tokio::spawn(async move {
            loop {
                tokio::select! {
                    _ = tokio::time::sleep(Duration::from_millis(250)) => me.flush(),
                    _ = stop.cancelled() => { me.flush(); break; }
                }
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn percent_weights_unchanged_files_lightly() {
        let t = ProgressTracker::new(None);
        t.set_work("a", 1.0, 1.0);
        t.set_work("b", 1.0, 0.0);
        t.set_work("c", 0.05, 1.0);
        let p = t.snapshot();
        assert!((p.percent - (1.05 / 2.05 * 100.0)).abs() < 0.01);
    }
}
