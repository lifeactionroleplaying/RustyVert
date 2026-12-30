//! Stapel-Konvertierung in Worker-Threads.

use eframe::egui;
use rustyvert_core as core;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::mpsc::{channel, Receiver, TryRecvError};
use std::sync::Arc;

pub struct Batch {
    pub total: usize,
    pub errors: Vec<String>,
    finished: usize,
    open: bool,
    cancel: Arc<AtomicBool>,
    results: Receiver<Option<String>>,
    /// Fortschritt der laufenden Dateien in Tausendsteln.
    partial: Arc<Vec<AtomicU32>>,
}

impl Batch {
    pub fn start<J>(files: Vec<PathBuf>, jobs: usize, ctx: &egui::Context, job: J) -> Self
    where
        J: Fn(&Path, &AtomicBool, &(dyn Fn(f32) + Sync)) -> core::Result<PathBuf> + Send + Sync + 'static,
    {
        let (tx, results) = channel();
        let cancel = Arc::new(AtomicBool::new(false));
        let total = files.len();
        let (flag, ctx) = (cancel.clone(), ctx.clone());
        let partial: Arc<Vec<AtomicU32>> = Arc::new((0..total).map(|_| AtomicU32::new(0)).collect());
        let parts = partial.clone();
        std::thread::spawn(move || {
            let pool = match rayon::ThreadPoolBuilder::new().num_threads(jobs.max(1)).build() {
                Ok(p) => p,
                Err(e) => {
                    let _ = tx.send(Some(e.to_string()));
                    return;
                }
            };
            pool.scope_fifo(|scope| {
                for (file, part) in files.into_iter().zip(parts.iter()) {
                    let (tx, flag, ctx, job) = (tx.clone(), flag.as_ref(), &ctx, &job);
                    scope.spawn_fifo(move |_| {
                        if flag.load(Ordering::Relaxed) {
                            return;
                        }
                        // Ein defektes Bild darf den Stapel nicht abreißen.
                        let progress = |f: f32| {
                            part.store((f * 1000.0) as u32, Ordering::Relaxed);
                            ctx.request_repaint();
                        };
                        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                            job(&file, flag, &progress)
                        }));
                        part.store(0, Ordering::Relaxed);
                        let error = match result {
                            Ok(Ok(_)) | Ok(Err(core::Error::Cancelled)) => None,
                            Ok(Err(e)) => Some(format!("{}: {e}", file.display())),
                            Err(_) => Some(format!("{}: Absturz im Decoder", file.display())),
                        };
                        let _ = tx.send(error);
                        ctx.request_repaint();
                    });
                }
            });
            drop(tx);
            ctx.request_repaint();
        });
        Self { total, errors: Vec::new(), finished: 0, open: true, cancel, results, partial }
    }

    pub fn poll(&mut self) {
        loop {
            match self.results.try_recv() {
                Ok(error) => {
                    self.finished += 1;
                    self.errors.extend(error);
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    self.open = false;
                    break;
                }
            }
        }
    }

    pub fn done(&self) -> usize {
        self.finished.min(self.total)
    }

    /// Gesamtfortschritt 0–1.
    pub fn fraction(&self) -> f32 {
        let running: u32 = self.partial.iter().map(|p| p.load(Ordering::Relaxed)).sum();
        ((self.done() as f32 + running as f32 / 1000.0) / self.total.max(1) as f32).min(1.0)
    }

    pub fn running(&self) -> bool {
        self.open
    }

    /// Laufende Bilder werden noch fertig, Video/Audio bricht sofort ab, der Rest wird übersprungen.
    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}
