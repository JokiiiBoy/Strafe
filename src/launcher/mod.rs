//! The launcher: `strafe --launcher`. The installers' shortcuts open it.
//!
//! It checks GitHub for a newer release, installs it over the current one
//! (keeping files players edit), restarts itself, and then starts the game
//! with the Play button. Without internet it just lets you play.

pub mod update;

use crate::client::widgets::{Gui, ACCENT, DIM, TEXT};
use rust_engine::input::KeyCode;
use rust_engine::ui::Ui;
use rust_engine::{Context, Game};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use update::{Release, CURRENT};

#[derive(Clone)]
enum State {
    Checking,
    /// Nothing to install. The message says why (up to date, offline, ...).
    Ready { msg: String, notes: String, warn: bool },
    Downloading { rel: Release, done: Arc<AtomicU64> },
    Installing { rel: Release },
    /// Installed: restart into the new version.
    Restart { version: String },
    Failed { msg: String },
}

struct Launcher {
    state: Arc<Mutex<State>>,
    /// Version we updated from, when the previous launcher restarted us.
    updated_from: Option<String>,
    install: Option<PathBuf>,
    time: f32,
}

fn worker(state: Arc<Mutex<State>>) {
    let set = |s: State| *state.lock().unwrap() = s;
    let install = match update::install_dir() {
        Ok(d) => d,
        Err(e) => return set(State::Ready { msg: format!("{e}."), notes: String::new(), warn: false }),
    };
    update::cleanup(&install);
    let rel = match update::latest() {
        Ok(r) => r,
        Err(e) => return set(State::Ready { msg: format!("Couldn't check for updates: {e}."), notes: String::new(), warn: true }),
    };
    if !update::is_newer(&rel.version, CURRENT) {
        return set(State::Ready { msg: format!("Up to date (v{CURRENT})."), notes: rel.notes, warn: false });
    }
    let done = Arc::new(AtomicU64::new(0));
    set(State::Downloading { rel: rel.clone(), done: done.clone() });
    let result = (|| -> anyhow::Result<()> {
        let dir = install.join(".update");
        std::fs::create_dir_all(&dir)?;
        let archive = dir.join(&rel.asset);
        update::download(&rel, &archive, &done)?;
        set(State::Installing { rel: rel.clone() });
        let staged = dir.join("files");
        update::extract(&archive, &staged)?;
        update::apply(&staged, &install)?;
        Ok(())
    })();
    match result {
        Ok(()) => set(State::Restart { version: rel.version }),
        Err(e) => {
            let _ = std::fs::remove_dir_all(install.join(".update"));
            set(State::Failed { msg: format!("Update to v{} failed: {e:#}", rel.version) });
        }
    }
}

impl Launcher {
    fn start_check(&self) {
        *self.state.lock().unwrap() = State::Checking;
        let state = self.state.clone();
        std::thread::spawn(move || worker(state));
    }

    fn exe(&self) -> PathBuf {
        std::env::current_exe().unwrap_or_else(|_| PathBuf::from(update::exe_name()))
    }

    fn spawn(&self, args: &[&str]) -> bool {
        let exe = self.install.as_ref().map_or_else(|| self.exe(), |d| d.join(update::exe_name()));
        let mut cmd = std::process::Command::new(exe);
        cmd.args(args);
        if let Some(d) = &self.install {
            cmd.current_dir(d);
        }
        match cmd.spawn() {
            Ok(_) => true,
            Err(e) => {
                *self.state.lock().unwrap() = State::Failed { msg: format!("Couldn't start the game: {e}") };
                false
            }
        }
    }
}

impl Game for Launcher {
    fn init(&mut self, _ctx: &mut Context) {
        self.start_check();
    }

    fn update(&mut self, ctx: &mut Context) {
        self.time += ctx.time.delta();
        let state = self.state.lock().unwrap().clone();
        if let State::Restart { version } = &state {
            // The new exe is in place: let it take over.
            if self.spawn(&["--launcher", "--updated", CURRENT]) {
                log::info!("updated to {version}, restarting");
                ctx.exit();
            }
            return;
        }
        let input = ctx.input.clone();
        let mut g = Gui::new(&mut ctx.ui, &input);
        let s = g.s;
        let size = g.size();
        g.ui.rect(0.0, 0.0, size.x, size.y, [0.07, 0.05, 0.04, 1.0]);
        g.ui.rect(0.0, 0.0, size.x, 4.0 * s, ACCENT);
        let pad = 36.0 * s;
        g.label(pad, 28.0 * s, 52.0, ACCENT, "STRAFE");
        g.label(pad, 96.0 * s, 14.0, DIM, &format!("launcher  -  installed v{CURRENT}"));

        // Status line and progress bar.
        let y = 150.0 * s;
        let (status, color, progress): (String, _, Option<f32>) = match &state {
            State::Checking => {
                let dots = ".".repeat(1 + (self.time * 3.0) as usize % 3);
                (format!("Checking for updates{dots}"), TEXT, None)
            }
            State::Ready { msg, warn, .. } => {
                let msg = match &self.updated_from {
                    Some(old) if !warn => format!("Updated from v{old} to v{CURRENT}. Have fun!"),
                    _ => msg.clone(),
                };
                (msg, if *warn { [1.0, 0.7, 0.4, 1.0] } else { [0.55, 0.9, 0.55, 1.0] }, None)
            }
            State::Downloading { rel, done } => {
                let d = done.load(Ordering::Relaxed) as f32;
                let mb = |b: f32| b / 1_048_576.0;
                let frac = if rel.size > 0 { d / rel.size as f32 } else { 0.0 };
                (format!("Downloading v{}  -  {:.1} / {:.1} MB", rel.version, mb(d), mb(rel.size as f32)), TEXT, Some(frac))
            }
            State::Installing { rel } => (format!("Installing v{}...", rel.version), TEXT, Some(1.0)),
            State::Restart { .. } => unreachable!(),
            State::Failed { msg } => (msg.clone(), [1.0, 0.45, 0.4, 1.0], None),
        };
        g.label(pad, y, 16.0, color, &status);
        let bar_w = size.x - pad * 2.0;
        if let Some(f) = progress {
            g.ui.rect(pad, y + 30.0 * s, bar_w, 10.0 * s, [0.17, 0.12, 0.08, 1.0]);
            g.ui.rect(pad, y + 30.0 * s, bar_w * f.clamp(0.0, 1.0), 10.0 * s, ACCENT);
        }

        // Release notes.
        let notes = match &state {
            State::Ready { notes, .. } => notes.clone(),
            State::Downloading { rel, .. } | State::Installing { rel } => rel.notes.clone(),
            _ => String::new(),
        };
        let top = y + 60.0 * s;
        let bottom = size.y - 90.0 * s;
        if !notes.trim().is_empty() {
            g.panel(pad, top, bar_w, bottom - top);
            g.label(pad + 16.0 * s, top + 14.0 * s, 13.0, ACCENT, "WHAT'S NEW");
            let text_size = 12.0 * s;
            let max_w = bar_w - 32.0 * s;
            let mut ly = top + 42.0 * s;
            for line in wrap(&notes, text_size, max_w) {
                if ly + text_size > bottom - 12.0 * s {
                    break;
                }
                g.ui.text(pad + 16.0 * s, ly, text_size, TEXT, &line);
                ly += text_size * 1.5;
            }
        }

        // Buttons.
        let busy = matches!(state, State::Checking | State::Downloading { .. } | State::Installing { .. });
        let (bw, bh) = (200.0 * s, 48.0 * s);
        let by = size.y - bh - 24.0 * s;
        let play_label = if matches!(state, State::Failed { .. }) { "PLAY ANYWAY" } else { "PLAY" };
        let play = !busy && (g.button_sel(size.x - pad - bw, by, bw, bh, play_label, true) || g.enter);
        if busy {
            g.ui.rect(size.x - pad - bw, by, bw, bh, [0.12, 0.09, 0.06, 0.95]);
            g.label_centered(size.x - pad - bw * 0.5, by + (bh - 14.0 * s) * 0.5, 14.0, DIM, "PLEASE WAIT");
        }
        let retry = matches!(state, State::Failed { .. } | State::Ready { warn: true, .. }) && g.button(size.x - pad - bw * 2.0 - 16.0 * s, by, bw, bh, "TRY AGAIN");
        let quit = g.button(pad, by, 140.0 * s, bh, "QUIT") || input.key_pressed(KeyCode::Escape);
        if retry {
            self.start_check();
        } else if play {
            if self.spawn(&[]) {
                ctx.exit();
            }
        } else if quit {
            ctx.exit();
        }
    }
}

/// Word-wrap `text` to lines no wider than `max_w` at `size`. Markdown
/// bullets and headings are tidied a little.
fn wrap(text: &str, size: f32, max_w: f32) -> Vec<String> {
    let mut out = Vec::new();
    for raw in text.lines() {
        let line = raw.trim_end();
        let line = line.trim_start_matches('#').trim_start();
        let line = if let Some(rest) = line.strip_prefix("- ").or_else(|| line.strip_prefix("* ")) { format!("- {rest}") } else { line.replace("**", "") };
        let line = line.replace("**", "").replace('`', "");
        let mut cur = String::new();
        for word in line.split(' ') {
            let next = if cur.is_empty() { word.to_string() } else { format!("{cur} {word}") };
            if Ui::text_width(&next, size) > max_w && !cur.is_empty() {
                out.push(std::mem::take(&mut cur));
                cur = format!("  {word}");
            } else {
                cur = next;
            }
        }
        out.push(cur);
    }
    while out.last().is_some_and(|l| l.trim().is_empty()) {
        out.pop();
    }
    out
}

pub fn run(argv: &[String]) -> anyhow::Result<()> {
    let updated_from = argv.iter().position(|a| a == "--updated").and_then(|i| argv.get(i + 1)).cloned();
    let launcher = Launcher { state: Arc::new(Mutex::new(State::Checking)), updated_from, install: update::install_dir().ok(), time: 0.0 };
    let config = rust_engine::EngineConfig {
        title: "STRAFE Launcher".into(),
        width: 900,
        height: 560,
        vsync: true,
        show_stats: false,
        fullscreen: false,
        renderer: rust_engine::renderer::RendererConfig { msaa: false, pixel_art_textures: true, shadow_map_size: 256, texture_size: 16, max_textures: 4 },
    };
    rust_engine::run(config, launcher)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn notes_wrap() {
        let lines = wrap("## New\n- **Overdrive** map with a `hidden` secret\n\n", 12.0, 10_000.0);
        assert_eq!(lines, vec!["New", "- Overdrive map with a hidden secret"]);
        let narrow = wrap("one two three four five six", 12.0, Ui::text_width("one two", 12.0) + 1.0);
        assert!(narrow.len() >= 3, "{narrow:?}");
        assert!(narrow.iter().skip(1).all(|l| l.starts_with("  ")));
    }
}
