//! Off-screen rendering for visual checks, with a clock we control.
//!
//! `RUSTY_DARTS_HEADLESS=<w>x<h>` (with `RUSTY_DARTS_SCREEN`) renders the
//! window with Slint's software renderer instead of opening it on the
//! desktop. Time only moves when we step it, so frames in the middle of an
//! animation can be captured at exact moments:
//!
//! - `RUSTY_DARTS_KEYS="1 8 0 enter"`: game keys pressed at
//!   `RUSTY_DARTS_KEYS_AT` ms (default 500). Steps are separated by spaces;
//!   `enter`, `esc`, `bs`, `space` and key names such as `end` or `insert`
//!   are understood, anything else is sent as typed. A step `wait:<ms>`
//!   pauses before the next key.
//! - `RUSTY_DARTS_REAL_KEYS=1`: send the keys through the window as key
//!   events instead of calling the game's key handler directly.
//! - `RUSTY_DARTS_FRAMES="0,100,300"`: capture times in ms after the last
//!   key (default: one frame 1500 ms after start, or 1000 ms after keys).
//! - `RUSTY_DARTS_SNAPSHOT=<file.ppm>`: output. With several frames, each
//!   file gets `-<ms>` before the extension.
//!
//! Not a user feature. The software renderer anti-aliases a little
//! differently from the GPU renderer, but layout, sizes and motion match.

use std::cell::Cell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;

use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType};
use slint::platform::{Platform, WindowAdapter};
use slint::{ComponentHandle, PhysicalSize, PlatformError, Rgb8Pixel};

use crate::AppWindow;
use crate::app::{self, Shared};

/// Time step of the simulated clock, about one 120 Hz frame.
const STEP_MS: u64 = 8;

struct HeadlessPlatform {
    window: Rc<MinimalSoftwareWindow>,
    now: Rc<Cell<Duration>>,
}

impl Platform for HeadlessPlatform {
    fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, PlatformError> {
        Ok(self.window.clone())
    }

    fn duration_since_start(&self) -> Duration {
        self.now.get()
    }
}

pub struct Headless {
    width: u32,
    height: u32,
    window: Rc<MinimalSoftwareWindow>,
    now: Rc<Cell<Duration>>,
}

/// Reads `RUSTY_DARTS_HEADLESS`; `None` when unset or malformed.
pub fn from_env() -> Option<Headless> {
    let v = std::env::var("RUSTY_DARTS_HEADLESS").ok()?;
    let (w, h) = v.split_once('x')?;
    let (width, height) = (w.trim().parse().ok()?, h.trim().parse().ok()?);
    Some(Headless {
        width,
        height,
        window: MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer),
        now: Rc::new(Cell::new(Duration::ZERO)),
    })
}

/// A headless window of the given size, for tests that need a real
/// `AppWindow` (Slint globals, tokens) without a display.
#[cfg(test)]
pub fn for_tests(width: u32, height: u32) -> Headless {
    Headless {
        width,
        height,
        window: MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer),
        now: Rc::new(Cell::new(Duration::ZERO)),
    }
}

/// The key a script word stands for, as the game screen receives it.
pub fn key_text(word: &str) -> String {
    use slint::platform::Key;
    let named = |k: Key| slint::SharedString::from(k).to_string();
    match word {
        "enter" => "\n".into(),
        "tab" => named(Key::Tab),
        "esc" => named(Key::Escape),
        "bs" => named(Key::Backspace),
        "space" => " ".into(),
        "insert" => named(Key::Insert),
        "delete" => named(Key::Delete),
        "home" => named(Key::Home),
        "end" => named(Key::End),
        "pageup" => named(Key::PageUp),
        "pagedown" => named(Key::PageDown),
        "up" => named(Key::UpArrow),
        "down" => named(Key::DownArrow),
        "left" => named(Key::LeftArrow),
        "right" => named(Key::RightArrow),
        other => other.into(),
    }
}

fn frame_path(base: &Path, ms: u64, several: bool) -> PathBuf {
    if !several {
        return base.to_path_buf();
    }
    let stem = base.file_stem().unwrap_or_default().to_string_lossy();
    let ext = base
        .extension()
        .map_or_else(|| "ppm".into(), |e| e.to_string_lossy());
    base.with_file_name(format!("{stem}-{ms:04}.{ext}"))
}

impl Headless {
    pub fn install(&self) -> anyhow::Result<()> {
        slint::platform::set_platform(Box::new(HeadlessPlatform {
            window: self.window.clone(),
            now: self.now.clone(),
        }))
        .map_err(|e| anyhow::anyhow!("headless platform: {e}"))
    }

    /// Steps the clock like a display would: timers, animations, then a
    /// frame whenever something changed. Rendering matters: Slint starts an
    /// animated binding only from a value that was evaluated before.
    pub(crate) fn advance_to(&self, ms: u64) {
        let (w, h) = (self.width as usize, self.height as usize);
        let mut scratch = vec![Rgb8Pixel::new(0, 0, 0); w * h];
        let mut t = self.now.get().as_millis() as u64;
        while t < ms {
            t = (t + STEP_MS).min(ms);
            self.now.set(Duration::from_millis(t));
            slint::platform::update_timers_and_animations();
            self.window.draw_if_needed(|r| {
                r.render(&mut scratch, w);
            });
        }
        let _ = h;
    }

    /// The simulated time, ms since start.
    #[cfg(test)]
    pub fn now_ms(&self) -> u64 {
        self.now.get().as_millis() as u64
    }

    fn capture(&self, path: &Path) -> anyhow::Result<()> {
        let (w, h) = (self.width as usize, self.height as usize);
        let mut buf = vec![Rgb8Pixel::new(0, 0, 0); w * h];
        self.window.request_redraw();
        self.window.draw_if_needed(|r| {
            r.render(&mut buf, w);
        });
        let mut out = format!("P6\n{w} {h}\n255\n").into_bytes();
        for px in &buf {
            out.extend_from_slice(&[px.r, px.g, px.b]);
        }
        std::fs::write(path, out)?;
        Ok(())
    }

    /// Runs the scripted keys and writes the frames, then returns.
    pub fn run(&self, ui: &AppWindow, shared: &Shared) -> anyhow::Result<()> {
        self.window
            .set_size(PhysicalSize::new(self.width, self.height));
        ui.show()?;
        let keys = std::env::var("RUSTY_DARTS_KEYS").unwrap_or_default();
        let keys_at: u64 = std::env::var("RUSTY_DARTS_KEYS_AT")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(500);
        let frames: Vec<u64> = std::env::var("RUSTY_DARTS_FRAMES")
            .ok()
            .map(|v| v.split(',').filter_map(|s| s.trim().parse().ok()).collect())
            .unwrap_or_default();
        let real_keys = std::env::var_os("RUSTY_DARTS_REAL_KEYS").is_some();
        let out = std::env::var_os("RUSTY_DARTS_SNAPSHOT")
            .map(PathBuf::from)
            .ok_or_else(|| anyhow::anyhow!("set RUSTY_DARTS_SNAPSHOT"))?;

        self.advance_to(1);
        let mut base = 0;
        if !keys.trim().is_empty() {
            self.advance_to(keys_at);
            for word in keys.split_whitespace() {
                if let Some(ms) = word.strip_prefix("wait:") {
                    let ms: u64 = ms.parse().unwrap_or(0);
                    let t = self.now.get().as_millis() as u64;
                    self.advance_to(t + ms);
                    continue;
                }
                let text = key_text(word);
                if real_keys {
                    // Through the window, as a keyboard would: focus and
                    // Slint's own key handling (Tab) take part.
                    use slint::platform::WindowEvent;
                    let w = ui.window();
                    w.dispatch_event(WindowEvent::KeyPressed {
                        text: text.clone().into(),
                    });
                    w.dispatch_event(WindowEvent::KeyReleased { text: text.into() });
                } else {
                    app::game_key(ui, shared, &text);
                }
                // A real key press comes with a frame of its own.
                let t = self.now.get().as_millis() as u64;
                self.advance_to(t + STEP_MS);
            }
            base = self.now.get().as_millis() as u64;
        }
        let frames = if frames.is_empty() {
            vec![if base == 0 { 1500 } else { 1000 }]
        } else {
            frames
        };
        let several = frames.len() > 1;
        for ms in frames {
            self.advance_to(base + ms);
            self.capture(&frame_path(&out, ms, several))?;
        }
        Ok(())
    }
}
