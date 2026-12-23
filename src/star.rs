//! Asks once in a while for a GitHub star. Nothing runs and nothing is sent before a click.
use crate::i18n::Language;
use eframe::egui::{self, Color32, RichText, Ui};
use serde::{Deserialize, Serialize};
use std::{
    path::{Path, PathBuf},
    process::Stdio,
    sync::mpsc,
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use tokio::{process::Command, time::timeout};

const REPO: &str = "emachado9202/NodRelio";
const DAY: u64 = 24 * 60 * 60;
const FIRST_WAIT: u64 = 3 * DAY;
const LATER_WAIT: u64 = 14 * DAY;
/// Shorter sessions are often a wrong address or a failed attempt.
pub const USEFUL_SESSION: Duration = Duration::from_secs(60);

#[derive(Clone, Serialize, Deserialize, Debug, PartialEq)]
struct Plan {
    sessions: u32,
    goal: u32,
    after: u64,
    done: bool,
}

impl Plan {
    fn new(now: u64) -> Self {
        Self {
            sessions: 0,
            goal: 3,
            after: now + FIRST_WAIT,
            done: false,
        }
    }
    fn due(&self, now: u64) -> bool {
        !self.done && self.sessions >= self.goal && now >= self.after
    }
    fn later(&mut self, now: u64) {
        self.goal = self.sessions.saturating_add(self.goal);
        self.after = now + LATER_WAIT;
    }
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |t| t.as_secs())
}

pub struct Star {
    plan: Plan,
    pending: Option<mpsc::Receiver<bool>>,
}

impl Star {
    pub fn load(storage: Option<&dyn eframe::Storage>) -> Self {
        Self {
            plan: storage
                .and_then(|s| s.get_string("star.v1"))
                .and_then(|json| serde_json::from_str(&json).ok())
                .unwrap_or_else(|| Plan::new(now())),
            pending: None,
        }
    }

    pub fn save(&self, storage: &mut dyn eframe::Storage) {
        if let Ok(value) = serde_json::to_string(&self.plan) {
            storage.set_string("star.v1", value);
        }
    }

    pub fn session(&mut self) {
        self.plan.sessions = self.plan.sessions.saturating_add(1);
    }

    /// Returns a message when the request finishes.
    pub fn banner(&mut self, ui: &mut Ui, l: Language) -> Option<&'static str> {
        if let Some(rx) = &self.pending {
            let starred = match rx.try_recv() {
                Err(mpsc::TryRecvError::Empty) => None,
                result => Some(result.unwrap_or(false)),
            };
            if let Some(starred) = starred {
                self.pending = None;
                // Opening the page counts too. Asking again could bother someone who did it.
                self.plan.done = true;
                if starred {
                    return Some(l.text("star_thanks"));
                }
                let url = format!("https://github.com/{REPO}");
                ui.ctx().open_url(egui::OpenUrl::new_tab(url));
                return Some(l.text("star_browser"));
            }
        } else if !self.plan.due(now()) {
            return None;
        }
        egui::Frame::new()
            .fill(Color32::from_rgb(255, 249, 232))
            .stroke(egui::Stroke::new(1_f32, Color32::from_rgb(240, 214, 140)))
            .corner_radius(15)
            .inner_margin(18)
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.label(RichText::new(l.text("star_title")).size(20.).strong());
                ui.label(l.text("star_hint"));
                ui.small(l.text("star_privacy"));
                ui.add_enabled_ui(self.pending.is_none(), |ui| {
                    ui.horizontal_wrapped(|ui| {
                        let key = if self.pending.is_some() {
                            "star_sending"
                        } else {
                            "star_give"
                        };
                        let caption = RichText::new(l.text(key)).strong().color(Color32::WHITE);
                        let button = egui::Button::new(caption)
                            .min_size(egui::vec2(146., 35.))
                            .corner_radius(9)
                            .fill(Color32::from_rgb(38, 74, 207));
                        if ui.add(button).clicked() {
                            self.give(ui.ctx());
                        }
                        if ui.button(l.text("star_later")).clicked() {
                            self.plan.later(now());
                        }
                        if ui.button(l.text("star_never")).clicked() {
                            self.plan.done = true;
                        }
                    });
                });
            });
        ui.add_space(8.);
        None
    }

    fn give(&mut self, ctx: &egui::Context) {
        let (tx, rx) = mpsc::channel();
        let ctx = ctx.clone();
        self.pending = Some(rx);
        tokio::spawn(async move {
            let starred = match github_cli() {
                Some(cli) => give_with(&cli).await,
                None => false,
            };
            let _ = tx.send(starred);
            ctx.request_repaint();
        });
    }
}

// Apps opened from the desktop often miss the folders that a terminal adds to PATH.
fn github_cli() -> Option<PathBuf> {
    // Tests must never act on the developer's account.
    if cfg!(test) {
        return None;
    }
    let name = format!("gh{}", std::env::consts::EXE_SUFFIX);
    let path = std::env::var_os("PATH").unwrap_or_default();
    let mut folders: Vec<_> = std::env::split_paths(&path).collect();
    if cfg!(windows) {
        folders.extend(
            std::env::var_os("ProgramFiles").map(|root| PathBuf::from(root).join("GitHub CLI")),
        );
    } else {
        folders.extend(
            [
                "/opt/homebrew/bin",
                "/usr/local/bin",
                "/usr/bin",
                "/home/linuxbrew/.linuxbrew/bin",
            ]
            .map(PathBuf::from),
        );
    }
    folders
        .into_iter()
        .filter(|folder| folder.is_absolute())
        .map(|folder| folder.join(&name))
        .find(|file| file.is_file())
}

async fn give_with(cli: &Path) -> bool {
    let mut command = Command::new(cli);
    command
        .args(["api", "--hostname", "github.com", "--method", "PUT"])
        .arg(format!("user/starred/{REPO}"))
        .env("GH_PROMPT_DISABLED", "1")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    // CREATE_NO_WINDOW keeps a console from flashing.
    #[cfg(windows)]
    command.creation_flags(0x0800_0000);
    matches!(
        timeout(Duration::from_secs(15), command.status()).await,
        Ok(Ok(status)) if status.success()
    )
}

#[test]
fn asks_after_real_use_and_backs_off() {
    let mut plan = Plan::new(1_000);
    let later = 1_000 + FIRST_WAIT;
    assert!(!plan.due(later));
    plan.sessions = 3;
    assert!(!plan.due(later - 1));
    assert!(plan.due(later));
    plan.later(later);
    assert!(!plan.due(later + LATER_WAIT));
    plan.sessions = 6;
    assert!(!plan.due(later + LATER_WAIT - 1));
    assert!(plan.due(later + LATER_WAIT));
    plan.later(later + LATER_WAIT);
    assert_eq!(plan.goal, 12);
    plan.done = true;
    plan.sessions = 100;
    assert!(!plan.due(u64::MAX));
    let json = serde_json::to_string(&plan).unwrap();
    assert_eq!(serde_json::from_str::<Plan>(&json).unwrap(), plan);
}

#[cfg(unix)]
#[tokio::test]
async fn uses_the_signed_in_cli_and_reports_failure() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let script = |name: &str, code: u8| {
        let file = dir.path().join(name);
        let log = dir.path().join("args");
        let text = format!(
            "#!/bin/sh\necho \"$@\" > '{}'\nexit {code}\n",
            log.display()
        );
        std::fs::write(&file, text).unwrap();
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o700)).unwrap();
        file
    };
    assert!(give_with(&script("works", 0)).await);
    assert_eq!(
        std::fs::read_to_string(dir.path().join("args")).unwrap(),
        "api --hostname github.com --method PUT user/starred/emachado9202/NodRelio\n"
    );
    assert!(!give_with(&script("signed-out", 4)).await);
    assert!(!give_with(&dir.path().join("missing")).await);
}

#[tokio::test]
async fn acts_only_on_a_click() {
    let ctx = egui::Context::default();
    let mut star = Star::load(None);
    let l = Language::default();
    let mut message = None;
    let mut frame = |star: &mut Star, events| {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(560., 540.),
            )),
            events,
            ..Default::default()
        };
        let output = ctx.run_ui(input, |ui| message = star.banner(ui, l).or(message));
        let labels: Vec<_> = output
            .shapes
            .iter()
            .filter_map(|s| match &s.shape {
                egui::Shape::Text(t) => Some((
                    t.galley.text().to_owned(),
                    t.visual_bounding_rect().center(),
                )),
                _ => None,
            })
            .collect();
        let opened = output
            .platform_output
            .commands
            .iter()
            .any(|c| matches!(c, egui::OutputCommand::OpenUrl(_)));
        output.drop_without_applying_deltas();
        (labels, opened)
    };
    let mut click = |star: &mut Star, label: &str| {
        frame(star, vec![]);
        let (labels, _) = frame(star, vec![]);
        let pos = labels.iter().find(|(text, _)| text == label).unwrap().1;
        let button = |pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        frame(star, vec![egui::Event::PointerMoved(pos)]);
        frame(star, vec![button(true)]);
        frame(star, vec![button(false)]);
        frame(star, vec![])
    };
    let due = Plan {
        sessions: 3,
        goal: 3,
        after: 0,
        done: false,
    };
    star.plan = due.clone();
    let (labels, _) = click(&mut star, "Later");
    assert!(labels.is_empty() && star.pending.is_none() && !star.plan.done);
    star.plan = due.clone();
    click(&mut star, "Don’t ask again");
    assert!(star.plan.done && star.pending.is_none());

    // Without GitHub CLI the project page opens instead.
    star.plan = due;
    click(&mut star, "Star on GitHub");
    assert!(star.pending.is_some());
    tokio::time::sleep(Duration::from_millis(50)).await;
    let (_, opened) = frame(&mut star, vec![]);
    assert!(opened && star.plan.done && star.pending.is_none());
    assert_eq!(message, Some(l.text("star_browser")));
}
