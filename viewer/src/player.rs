//! Video-/Audio-Wiedergabe: ffmpeg liefert Rohbilder und PCM über Pipes.

use eframe::egui;
use rodio::{OutputStream, OutputStreamHandle, Sink};
use rustyvert_core::media::{self, Info};
use std::io::{BufReader, Read};
use std::path::PathBuf;
use std::process::{Child, ChildStdout, Stdio};
use std::sync::mpsc::{sync_channel, Receiver};
use std::time::{Duration, Instant};

const RATE: u32 = 48_000;

struct Pcm(BufReader<ChildStdout>);

impl Iterator for Pcm {
    type Item = f32;
    fn next(&mut self) -> Option<f32> {
        let mut b = [0; 4];
        self.0.read_exact(&mut b).ok()?;
        Some(f32::from_le_bytes(b))
    }
}

impl rodio::Source for Pcm {
    fn current_frame_len(&self) -> Option<usize> {
        None
    }
    fn channels(&self) -> u16 {
        2
    }
    fn sample_rate(&self) -> u32 {
        RATE
    }
    fn total_duration(&self) -> Option<Duration> {
        None
    }
}

/// Ein laufender ffmpeg-Prozess, der beim Verwerfen beendet wird.
struct Proc(Child);

impl Drop for Proc {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

struct Video {
    // Reihenfolge: erst der Prozess, dann endet der Lese-Thread.
    _proc: Proc,
    frames: Receiver<Vec<u8>>,
    /// Aus dieser Pipe bisher entnommene Bilder.
    taken: u64,
}

pub struct Player {
    path: PathBuf,
    pub info: Info,
    width: u32,
    height: u32,
    fps: f64,
    video: Option<Video>,
    // Feldreihenfolge: ffmpeg zuerst beenden, damit die Sink nicht auf der Pipe wartet.
    audio_proc: Option<Proc>,
    sink: Option<Sink>,
    output: Option<(OutputStream, OutputStreamHandle)>,
    /// Startzeit der laufenden Pipes im Video.
    origin: f64,
    /// Position, als die Uhr zuletzt (an)gehalten wurde.
    held: f64,
    clock: Option<Instant>,
    playing: bool,
    pub looping: bool,
    speed: f32,
    volume: f32,
    muted: bool,
    pub texture: Option<egui::TextureHandle>,
}

impl Player {
    pub fn open(path: PathBuf, ctx: &egui::Context) -> Result<Self, String> {
        let info = media::probe(&path).map_err(|e| e.to_string())?;
        // Vorschau höchstens 1920 px breit und 60 Bilder/s.
        let (mut width, mut height) = (info.width, info.height);
        if width > 1920 {
            height = (height as u64 * 1920 / width as u64) as u32;
            width = 1920;
        }
        let fps = if info.fps > 0.0 { info.fps.min(60.0) } else { 30.0 };
        let has_video = info.video_codec.is_some() && width > 0 && height > 0;
        let output = info.audio_codec.is_some().then(|| OutputStream::try_default().ok()).flatten();
        let mut player = Self {
            path,
            info,
            width: if has_video { width } else { 0 },
            height,
            fps,
            video: None,
            audio_proc: None,
            sink: None,
            output,
            origin: 0.0,
            held: 0.0,
            clock: None,
            playing: true,
            looping: false,
            speed: 1.0,
            volume: 1.0,
            muted: false,
            texture: None,
        };
        player.seek(0.0, ctx);
        Ok(player)
    }

    pub fn has_video(&self) -> bool {
        self.width > 0
    }

    pub fn size(&self) -> (u32, u32) {
        (self.info.width, self.info.height)
    }

    pub fn position(&self) -> f64 {
        let running = self.clock.map_or(0.0, |c| c.elapsed().as_secs_f64() * self.speed as f64);
        (self.held + running).min(self.info.duration.max(0.0))
    }

    pub fn playing(&self) -> bool {
        self.playing
    }

    pub fn speed(&self) -> f32 {
        self.speed
    }

    pub fn volume(&self) -> f32 {
        self.volume
    }

    pub fn muted(&self) -> bool {
        self.muted
    }

    pub fn set_volume(&mut self, volume: f32, muted: bool) {
        self.volume = volume;
        self.muted = muted;
        if let Some(sink) = &self.sink {
            sink.set_volume(if muted { 0.0 } else { volume });
        }
    }

    pub fn set_speed(&mut self, speed: f32, ctx: &egui::Context) {
        let at = self.position();
        self.speed = speed;
        self.seek(at, ctx);
    }

    pub fn set_playing(&mut self, playing: bool, ctx: &egui::Context) {
        if playing && !self.playing && self.info.duration > 0.0 && self.held >= self.info.duration - 0.05 {
            self.playing = true;
            self.seek(0.0, ctx);
            return;
        }
        if !playing {
            self.held = self.position();
            self.clock = None;
            if let Some(sink) = &self.sink {
                sink.pause();
            }
        }
        self.playing = playing;
        ctx.request_repaint();
    }

    /// Pipes ab `at` neu starten.
    pub fn seek(&mut self, at: f64, ctx: &egui::Context) {
        let at = at.clamp(0.0, (self.info.duration - 0.05).max(0.0));
        self.audio_proc = None;
        self.sink = None;
        self.video = None;
        self.origin = at;
        self.held = at;
        self.clock = None;

        if self.has_video() {
            let mut c = media::command("ffmpeg");
            c.args(["-ss", &format!("{at:.3}")]);
            media::input(&mut c, &self.path);
            c.args(["-an", "-vf", &format!("scale={}:{},fps={}", self.width, self.height, self.fps)]);
            c.args(["-f", "rawvideo", "-pix_fmt", "rgba", "pipe:1"]);
            c.stdout(Stdio::piped()).stderr(Stdio::null());
            if let Ok(mut child) = c.spawn() {
                if let Some(mut out) = child.stdout.take() {
                    let (tx, frames) = sync_channel(3);
                    let (size, ctx) = (self.width as usize * self.height as usize * 4, ctx.clone());
                    std::thread::spawn(move || loop {
                        let mut buf = vec![0; size];
                        if out.read_exact(&mut buf).is_err() || tx.send(buf).is_err() {
                            break;
                        }
                        ctx.request_repaint();
                    });
                    self.video = Some(Video { _proc: Proc(child), frames, taken: 0 });
                }
            }
        }
        if let Some((_, handle)) = &self.output {
            let mut c = media::command("ffmpeg");
            c.args(["-ss", &format!("{at:.3}")]);
            media::input(&mut c, &self.path);
            c.args(["-vn", "-af", &format!("atempo={}", self.speed), "-ac", "2", "-ar", &RATE.to_string()]);
            c.args(["-f", "f32le", "pipe:1"]);
            c.stdout(Stdio::piped()).stderr(Stdio::null());
            if let (Ok(mut child), Ok(sink)) = (c.spawn(), Sink::try_new(handle)) {
                if let Some(out) = child.stdout.take() {
                    sink.pause();
                    sink.set_volume(if self.muted { 0.0 } else { self.volume });
                    sink.append(Pcm(BufReader::new(out)));
                    self.audio_proc = Some(Proc(child));
                    self.sink = Some(sink);
                }
            }
        }
        ctx.request_repaint();
    }

    /// Ein Bild vor oder zurück (pausiert).
    pub fn step(&mut self, forward: bool, ctx: &egui::Context) {
        self.set_playing(false, ctx);
        let at = self.position() + if forward { 1.0 } else { -1.0 } / self.fps;
        self.seek(at, ctx);
    }

    /// Einmal pro Fensterbild aufrufen.
    pub fn update(&mut self, ctx: &egui::Context) {
        let ready = self.video.as_ref().map_or(true, |v| v.taken > 0);
        if self.playing && ready && self.clock.is_none() {
            self.clock = Some(Instant::now());
            if let Some(sink) = &self.sink {
                sink.play();
            }
        }
        let position = self.position();
        let mut latest = None;
        if let Some(v) = &mut self.video {
            // Das erste Bild immer zeigen, danach der Uhr folgen.
            while v.taken == 0 || (self.playing && self.origin + v.taken as f64 / self.fps <= position) {
                let Ok(frame) = v.frames.try_recv() else { break };
                v.taken += 1;
                latest = Some(frame);
            }
        }
        if let Some(frame) = latest {
            let image = egui::ColorImage::from_rgba_unmultiplied([self.width as usize, self.height as usize], &frame);
            match &mut self.texture {
                Some(t) if t.size() == image.size => t.set(image, egui::TextureOptions::LINEAR),
                _ => self.texture = Some(ctx.load_texture("video", image, egui::TextureOptions::LINEAR)),
            }
        }
        if self.playing {
            if self.info.duration > 0.0 && position >= self.info.duration - 0.02 {
                if self.looping {
                    self.seek(0.0, ctx);
                } else {
                    self.set_playing(false, ctx);
                }
            }
            ctx.request_repaint_after(Duration::from_secs_f64(1.0 / self.fps));
        }
    }
}
