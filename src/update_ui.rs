use crate::{
    i18n::Language,
    update::{self, Release, Staged},
};
use eframe::egui::{self, Color32, RichText, Ui};
use std::{
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
        mpsc,
    },
    time::{Duration, Instant},
};

enum Message {
    Checked(Option<Release>),
    Ready(Staged),
    Failed(&'static str),
}
#[derive(Default)]
enum State {
    #[default]
    Idle,
    Checking,
    Current,
    Available,
    Downloading,
    Ready(Staged),
    Failed(&'static str),
}
#[derive(Default)]
pub struct Updates {
    auto: bool,
    last: Option<Instant>,
    release: Option<Release>,
    state: State,
    rx: Option<mpsc::Receiver<Message>>,
    bytes: Arc<AtomicU64>,
    dismissed: bool,
    idle: bool,
}

impl Updates {
    pub fn load(&mut self, storage: Option<&dyn eframe::Storage>) {
        self.auto = storage
            .and_then(|s| s.get_string("updates"))
            .map(|v| v == "on")
            .unwrap_or(update::OFFICIAL);
    }
    pub fn save(&self, storage: &mut dyn eframe::Storage) {
        storage.set_string("updates", if self.auto { "on" } else { "off" }.into());
    }
    fn job(&mut self, ctx: &egui::Context, task: impl Future<Output = Message> + Send + 'static) {
        let (tx, rx) = mpsc::channel();
        let ctx = ctx.clone();
        self.rx = Some(rx);
        tokio::spawn(async move {
            let _ = tx.send(task.await);
            ctx.request_repaint();
        });
    }
    fn check(&mut self, ctx: &egui::Context) {
        self.last = Some(Instant::now());
        self.state = State::Checking;
        self.release = None;
        self.job(ctx, async {
            match update::check().await {
                Ok(next) => Message::Checked(next),
                Err(_) => Message::Failed("update_check_error"),
            }
        });
    }
    pub fn poll(&mut self, ctx: &egui::Context, idle: bool) {
        self.idle = idle;
        if self.auto && idle {
            ctx.request_repaint_after(Duration::from_secs(3600));
        }
        if let Some(rx) = &self.rx {
            let msg = match rx.try_recv() {
                Ok(msg) => msg,
                Err(mpsc::TryRecvError::Empty) => return,
                Err(_) => Message::Failed("update_error"),
            };
            self.rx = None;
            self.state = match msg {
                Message::Checked(Some(release)) => {
                    self.release = Some(release);
                    self.dismissed = false;
                    State::Available
                }
                Message::Checked(None) => State::Current,
                Message::Ready(staged) => {
                    self.dismissed = false;
                    State::Ready(staged)
                }
                Message::Failed(key) => State::Failed(key),
            }
        }
        if self.auto
            && idle
            && !matches!(self.state, State::Ready(_))
            && self
                .last
                .is_none_or(|time| time.elapsed() >= Duration::from_secs(6 * 3600))
        {
            self.check(ctx);
        }
    }
    /// Reports whether an update is shown.
    pub fn banner(&mut self, ui: &mut Ui, l: Language) -> bool {
        if !self.idle || self.release.is_none() || self.dismissed {
            return false;
        }
        egui::Frame::new()
            .fill(Color32::from_rgb(235, 241, 255))
            .stroke(egui::Stroke::new(1_f32, Color32::from_rgb(190, 207, 255)))
            .corner_radius(15)
            .inner_margin(18)
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                self.content(ui, l);
            });
        ui.add_space(8.);
        true
    }
    pub fn settings(&mut self, ui: &mut Ui, l: Language) {
        ui.strong(format!("NodRelio  {}", update::CURRENT));
        ui.checkbox(&mut self.auto, l.text("update_auto"));
        ui.small(l.text("update_privacy"));
        ui.separator();
        self.content(ui, l);
        if !matches!(
            self.state,
            State::Checking | State::Downloading | State::Ready(_)
        ) && ui.button(l.text("update_check")).clicked()
        {
            self.check(ui.ctx());
        }
    }
    fn content(&mut self, ui: &mut Ui, l: Language) {
        const BLUE: Color32 = Color32::from_rgb(38, 74, 207);
        match &self.state {
            State::Idle => return,
            State::Checking => {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(l.text("update_checking"));
                });
                return;
            }
            State::Current => {
                ui.colored_label(Color32::from_rgb(0, 104, 79), l.text("update_current"));
                return;
            }
            State::Failed(key) => {
                ui.colored_label(Color32::DARK_RED, l.text(key));
                ui.hyperlink_to(
                    l.text("update_manual"),
                    "https://github.com/emachado9202/NodRelio/releases",
                );
            }
            _ => {}
        }
        let Some(release) = self.release.clone() else {
            return;
        };
        let ready = matches!(self.state, State::Ready(_));
        ui.horizontal_wrapped(|ui| {
            let (rect, _) = ui.allocate_exact_size(egui::vec2(34., 34.), egui::Sense::hover());
            let pen = ui.painter();
            pen.circle_filled(rect.center(), 16., BLUE);
            let c = rect.center();
            let stroke = egui::Stroke::new(2_f32, Color32::WHITE);
            for (a, b) in [
                ((0., -8.), (0., 4.)),
                ((-5., -1.), (0., 4.)),
                ((5., -1.), (0., 4.)),
                ((-7., 8.), (7., 8.)),
            ] {
                pen.line_segment([c + egui::vec2(a.0, a.1), c + egui::vec2(b.0, b.1)], stroke);
            }
            ui.label(
                RichText::new(l.text(if ready {
                    "update_ready"
                } else {
                    "update_available"
                }))
                .size(20.)
                .strong(),
            );
            ui.label(
                RichText::new(format!(
                    "v{}  ·  {:.1} MB",
                    release.version,
                    release.size() as f64 / 1e6
                ))
                .color(BLUE)
                .strong(),
            );
        });
        if matches!(self.state, State::Downloading) {
            let progress = self.bytes.load(Ordering::Relaxed) as f32 / release.size() as f32;
            ui.label(l.text(if progress >= 1. {
                "update_verifying"
            } else {
                "update_downloading"
            }));
            ui.add(
                egui::ProgressBar::new(progress)
                    .show_percentage()
                    .fill(BLUE),
            );
            return;
        }
        ui.small(l.text(if ready {
            "update_restart_hint"
        } else {
            "update_hint"
        }));
        ui.horizontal_wrapped(|ui| {
            let label = l.text(if ready {
                "update_install"
            } else {
                "update_download"
            });
            let button = egui::Button::new(RichText::new(label).strong().color(Color32::WHITE))
                .min_size(egui::vec2(146., 35.))
                .corner_radius(9)
                .fill(BLUE);
            if update::OFFICIAL && ui.add_enabled(self.idle, button).clicked() {
                if ready {
                    if let State::Ready(staged) = std::mem::take(&mut self.state) {
                        match staged.install() {
                            Ok(executable) => {
                                let _ = update::RESTART.set(executable);
                                ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
                            }
                            Err(_) => self.state = State::Failed("update_install_error"),
                        }
                    }
                } else {
                    self.dismissed = false;
                    self.state = State::Downloading;
                    let bytes = self.bytes.clone();
                    bytes.store(0, Ordering::Relaxed);
                    let target = release.clone();
                    self.job(ui.ctx(), async move {
                        let Ok(data) =
                            update::download(&target, |n| bytes.store(n, Ordering::Relaxed)).await
                        else {
                            return Message::Failed("update_error");
                        };
                        match tokio::task::spawn_blocking(move || Staged::prepare(&target, &data))
                            .await
                        {
                            Ok(Ok(staged)) => Message::Ready(staged),
                            _ => Message::Failed("update_install_error"),
                        }
                    });
                }
            }
            if !update::OFFICIAL {
                ui.hyperlink_to(l.text("update_manual"), release.notes());
            }
            if !self.dismissed && ui.button(l.text("update_later")).clicked() {
                self.dismissed = true;
            }
            ui.hyperlink_to(l.text("update_notes"), release.notes());
        });
    }
}
