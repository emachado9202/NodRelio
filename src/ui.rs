use crate::{
    access::{Gate, Secret},
    address,
    background::Background,
    call::{Command, Status, Voice},
    desktop::{Input, Special},
    directory::Target,
    i18n::{LANGUAGES, Language},
    net::{self, Access, Event, Link, Mode},
    presence,
    recent::History,
    settings::Settings,
    star::{self, Star},
    voice::Mic,
};
use eframe::egui::{self, *};
use iroh::EndpointId;
use std::{
    path::PathBuf,
    sync::atomic::Ordering::Relaxed,
    time::{Duration, Instant},
};
use tokio::sync::{mpsc, oneshot, watch};

const INK: Color32 = Color32::from_rgb(25, 40, 62);
const MUTED: Color32 = Color32::from_rgb(79, 98, 119);
const BLUE: Color32 = Color32::from_rgb(38, 74, 207);
const GREEN: Color32 = Color32::from_rgb(0, 118, 94);
const RED: Color32 = Color32::from_rgb(183, 39, 57);
const BG: Color32 = Color32::from_rgb(242, 245, 250);
const FIELD_BORDER: Color32 = Color32::from_rgb(118, 131, 153);

#[derive(Default)]
struct Session {
    host: bool,
    v4: bool,
    stats: std::sync::Arc<crate::desktop::Stats>,
    progress: crate::files::Progress,
    media: Option<crate::media::Panel>,
    clip: Option<String>,
    screens: Vec<(u32, String)>,
    details: bool,
    project: Option<crate::terminal::Project>,
    terminal: Option<crate::terminal_ui::View>,
    code: String,
    checked: bool,
    choose: Option<oneshot::Sender<Option<Secret>>>,
    password: Secret,
    direct: bool,
    access: Access,
    approve: Option<oneshot::Sender<Access>>,
    stop: Option<oneshot::Sender<()>>,
    input: Option<mpsc::Sender<Input>>,
    queue: Option<mpsc::Sender<Option<PathBuf>>>,
    offer: Option<(String, u64, oneshot::Sender<Option<PathBuf>>)>,
    requested: bool,
    frame: Option<TextureHandle>,
    buttons: [bool; 2],
    typing: bool,
    voice: Option<Voice>,
    link: Option<watch::Receiver<Option<Link>>>,
    call: Status,
    call_start: Option<Instant>,
    show_devices: bool,
    since: Option<Instant>,
}

pub struct App {
    id: Option<EndpointId>,
    number: Option<String>,
    persistent: bool,
    history: History,
    monitor: presence::Monitor,
    auto_check: bool,
    editing: Option<(EndpointId, String)>,
    online: bool,
    settings: bool,
    preferences: Settings,
    gate: Gate,
    background: Background,
    language: Language,
    target: String,
    connecting: bool,
    notice: String,
    events: mpsc::Receiver<Event>,
    mode: Mode,
    dial: mpsc::Sender<(Target, Mode)>,
    session: Session,
    retry: Option<(EndpointId, Instant)>,
    star: Star,
}

fn action(ui: &mut Ui, caption: &str, color: Color32) -> Response {
    ui.add(
        Button::new(RichText::new(caption).strong().color(Color32::WHITE))
            .fill(color)
            .corner_radius(8)
            .min_size(vec2(110., 36.)),
    )
}

/// The light theme draws white fields without a border, which disappear on white cards.
pub fn field(ui: &mut Ui, edit: TextEdit<'_>) -> Response {
    ui.scope(|ui| {
        let visuals = ui.visuals_mut();
        visuals.text_edit_bg_color = Some(BG);
        visuals.selection.stroke = Stroke::new(2_f32, BLUE);
        for (state, color) in [
            (&mut visuals.widgets.inactive, FIELD_BORDER),
            (&mut visuals.widgets.hovered, BLUE),
        ] {
            state.bg_stroke = Stroke::new(1_f32, color);
            state.corner_radius = 8.into();
        }
        visuals.widgets.active.corner_radius = 8.into();
        ui.add(edit.margin(10))
    })
    .inner
}

fn card(ui: &mut Ui, draw: impl FnOnce(&mut Ui)) {
    Frame::new()
        .fill(Color32::WHITE)
        .stroke(Stroke::new(1_f32, Color32::from_rgb(217, 225, 236)))
        .inner_margin(22)
        .corner_radius(15)
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 10.;
            draw(ui)
        });
}

fn title(ui: &mut Ui, caption: &str, hint: &str) {
    ui.label(RichText::new(caption).size(22.).strong().color(INK));
    ui.colored_label(MUTED, hint);
}

impl App {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        let language = Language::load(
            &cc.storage
                .and_then(|s| s.get_string("language"))
                .unwrap_or_default(),
        );
        let mut style = Style {
            visuals: Visuals::light(),
            ..Default::default()
        };
        style.visuals.override_text_color = Some(INK);
        style.visuals.selection.bg_fill = Color32::from_rgb(213, 225, 255);
        style
            .text_styles
            .insert(TextStyle::Small, FontId::proportional(13.));
        style.spacing.button_padding = vec2(14., 9.);
        style.spacing.item_spacing = vec2(9., 9.);
        style
            .text_styles
            .insert(TextStyle::Body, FontId::proportional(15.));
        style
            .text_styles
            .insert(TextStyle::Button, FontId::proportional(14.));
        cc.egui_ctx.set_global_style(style);
        let background = Background::new(cc, language);
        let mut preferences = Settings::default();
        preferences.updates.load(cc.storage);
        preferences.sound.load(cc.storage);
        let gate = Gate::default();
        let policy = gate.clone();
        let (ui, mut incoming) = mpsc::channel(8);
        let (forward, events) = mpsc::channel(8);
        let ctx = cc.egui_ctx.clone();
        // Wake the native event loop even when hidden and no repaint timer is running.
        tokio::spawn(async move {
            while let Some(event) = incoming.recv().await {
                if forward.send(event).await.is_err() {
                    break;
                }
                ctx.request_repaint();
            }
        });
        let (dial, dials) = mpsc::channel(1);
        let (monitor, worker) = presence::channel();
        tokio::spawn(async move {
            if let Err(e) = net::run(ui.clone(), dials, worker, policy).await {
                let _ = ui.send(Event::End(e.to_string())).await;
            }
        });
        Self {
            id: None,
            number: None,
            persistent: false,
            history: History::load(cc.storage),
            monitor,
            editing: None,
            auto_check: cc.storage.and_then(|s| s.get_string("presence")).as_deref() != Some("off"),
            online: false,
            settings: false,
            gate,
            background,
            preferences,
            language,
            target: String::new(),
            connecting: false,
            notice: String::new(),
            events,
            mode: Mode::Desktop,
            dial,
            session: Session::default(),
            retry: None,
            star: Star::load(cc.storage),
        }
    }

    fn poll(&mut self, ctx: &Context) {
        for _ in 0..8 {
            let Ok(event) = self.events.try_recv() else {
                break;
            };
            let s = &mut self.session;
            match event {
                Event::Ready(id, persistent) => {
                    self.id = Some(id);
                    self.persistent = persistent;
                }
                Event::Online(online) => self.online = online,
                Event::Number(number) => self.number = Some(number),
                Event::Choose { code, choose, stop } => {
                    self.notice.clear();
                    self.preferences.clear();
                    self.settings = false;
                    self.editing = None;
                    if self.background.hidden {
                        let _ = stop.send(());
                        continue;
                    }
                    *s = Session {
                        code,
                        choose: Some(choose),
                        stop: Some(stop),
                        ..Default::default()
                    };
                    self.background.show(ctx);
                }
                Event::Direct { stop } => {
                    self.notice.clear();
                    self.preferences.clear();
                    self.settings = false;
                    self.editing = None;
                    *s = Session {
                        host: true,
                        direct: true,
                        stop: Some(stop),
                        ..Default::default()
                    };
                    self.background.show(ctx);
                }
                Event::Interrupted(id) => {
                    if !s.host && s.since.is_some() && s.stop.is_some() {
                        self.retry = Some((id, Instant::now() + Duration::from_secs(4)));
                    }
                }
                Event::Verify {
                    v4,
                    project,
                    code,
                    approve,
                    stop,
                } => {
                    if self.background.hidden && approve.is_none() {
                        let _ = stop.send(());
                        continue;
                    }
                    self.preferences.clear();
                    self.notice.clear();
                    self.settings = false;
                    self.editing = None;
                    let terminal_request = project.is_some();
                    *s = Session {
                        project,
                        v4,
                        screens: if approve.is_some() && !terminal_request {
                            crate::desktop::monitors()
                        } else {
                            Vec::new()
                        },
                        host: approve.is_some(),
                        code,
                        approve,
                        stop: Some(stop),
                        ..Default::default()
                    };
                    self.background.show(ctx);
                    if s.host {
                        ctx.send_viewport_cmd(ViewportCommand::WindowLevel(
                            WindowLevel::AlwaysOnTop,
                        ));
                    }
                }
                Event::Terminal {
                    remote,
                    info,
                    input,
                } => {
                    ctx.send_viewport_cmd(ViewportCommand::WindowLevel(WindowLevel::Normal));
                    if !s.host {
                        self.history.remember(remote);
                    }
                    s.since = Some(Instant::now());
                    s.terminal = Some(crate::terminal_ui::View::new(info, input));
                }
                Event::TerminalOutput(data) => {
                    if let Some(term) = &mut s.terminal {
                        term.output(&data);
                    }
                }
                Event::TerminalSize(rows, cols) => {
                    if let Some(term) = &mut s.terminal {
                        term.resize(rows, cols);
                    }
                }
                Event::Active {
                    stats,
                    media,
                    progress,
                    remote,
                    access,
                    input,
                    queue,
                    voice,
                    link,
                } => {
                    ctx.send_viewport_cmd(ViewportCommand::WindowLevel(WindowLevel::Normal));
                    if !s.host {
                        self.history.remember(remote);
                    }
                    s.stats = stats;
                    s.progress = progress;
                    s.v4 = media.is_some();
                    s.media = media;
                    if s.host && s.screens.is_empty() {
                        s.screens = crate::desktop::monitors();
                    }
                    s.access = access;
                    s.input = Some(input);
                    s.queue = Some(queue);
                    s.voice = voice;
                    s.link = Some(link);
                    s.since = Some(Instant::now());
                }
                Event::Call(status) => {
                    s.call = status;
                    s.call_start = (status == Status::Talking).then(Instant::now);
                    s.show_devices = false;
                    let level = if status == Status::Incoming {
                        self.background.show(ctx);
                        WindowLevel::AlwaysOnTop
                    } else {
                        WindowLevel::Normal
                    };
                    ctx.send_viewport_cmd(ViewportCommand::WindowLevel(level));
                }
                Event::Frame(image) => match &mut s.frame {
                    Some(tex) => tex.set(image, TextureOptions::LINEAR),
                    None => {
                        s.frame = Some(ctx.load_texture("desktop", image, TextureOptions::LINEAR))
                    }
                },
                Event::End(msg) => {
                    ctx.send_viewport_cmd(ViewportCommand::WindowLevel(WindowLevel::Normal));
                    self.connecting = false;
                    if s.since.is_some_and(|t| t.elapsed() >= star::USEFUL_SESSION) {
                        self.star.session();
                    }
                    *s = Session::default();
                    self.notice = msg;
                }
                Event::Request => s.requested = true,
                Event::Notice(msg) => self.notice = msg,
                Event::Offer { name, size, reply } => s.offer = Some((name, size, reply)),
            }
        }
    }

    fn header(&mut self, ui: &mut Ui) {
        let l = self.language;
        ui.horizontal(|ui| {
            let (r, _) = ui.allocate_exact_size(vec2(36., 36.), Sense::hover());
            let p = ui.painter();
            p.rect_filled(r, 10, BLUE);
            for delta in [-4., 4.] {
                p.rect_stroke(
                    Rect::from_center_size(r.center() + vec2(delta, -delta), vec2(15., 12.)),
                    3,
                    Stroke::new(2_f32, Color32::WHITE),
                    StrokeKind::Inside,
                );
            }
            ui.label(RichText::new("NodRelio").strong().size(23.));
            if self.gate.permissions().is_some() {
                ui.colored_label(RED, l.text("unattended"));
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if self.session.stop.is_none() && ui.button(l.text("settings")).clicked() {
                    self.settings = !self.settings;
                }
                let color = if self.online { GREEN } else { MUTED };
                ui.colored_label(
                    color,
                    l.text(if self.online { "online" } else { "waiting" }),
                );
                let (dot, _) = ui.allocate_exact_size(vec2(8., 8.), Sense::hover());
                ui.painter().circle_filled(dot.center(), 4., color);
            });
        });
    }

    fn home(&mut self, ui: &mut Ui) {
        let l = self.language;
        card(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new(l.text("share")).strong().size(22.));
                if self.persistent {
                    let project = self.gate.project();
                    let label = match project {
                        Some((p, auto)) => format!(
                            "{} · {} · {}",
                            p.agent.name(),
                            p.folder.file_name().unwrap_or_default().to_string_lossy(),
                            l.text(if auto { "unattended" } else { "manual" })
                        ),
                        None => l.text("terminal_shortcut").to_owned(),
                    };
                    if ui.link(label).clicked() {
                        self.preferences.open_project();
                        self.settings = true;
                    }
                }
            });
            ui.colored_label(MUTED, l.text("share_hint"));
            let addr = self
                .number
                .clone()
                .or_else(|| self.id.map(address::format))
                .unwrap_or_else(|| "…".into());
            Frame::new()
                .fill(BG)
                .inner_margin(12)
                .corner_radius(8)
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.label(
                        RichText::new(&addr)
                            .monospace()
                            .size(if self.number.is_some() { 30. } else { 17. })
                            .color(INK),
                    );
                });
            ui.horizontal_wrapped(|ui| {
                ui.add_enabled_ui(self.id.is_some(), |ui| {
                    if action(ui, l.text("copy"), BLUE).clicked() {
                        ui.ctx().copy_text(addr);
                        self.notice = l.text("copied").into();
                    }
                    if self.number.is_some()
                        && ui.button(l.text("copy_full")).clicked()
                        && let Some(id) = self.id
                    {
                        ui.ctx().copy_text(address::format(id));
                        self.notice = l.text("copied").into();
                    }
                });
                ui.label(
                    RichText::new(l.text(if self.persistent {
                        "persistent"
                    } else {
                        "temporary"
                    }))
                    .size(13.)
                    .color(MUTED),
                );
            });
        });
        ui.add_space(8.);
        card(ui, |ui| {
            ui.label(RichText::new(l.text("connect_title")).strong().size(22.));
            ui.add_enabled_ui(!self.connecting, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.selectable_value(&mut self.mode, Mode::Desktop, l.text("viewing"));
                    ui.selectable_value(&mut self.mode, Mode::Terminal, l.text("terminal"));
                });
            });
            ui.colored_label(
                MUTED,
                l.text(if self.mode == Mode::Terminal {
                    "terminal_hint"
                } else {
                    "connect_hint"
                }),
            );
            ui.horizontal(|ui| {
                let width = (ui.available_width() - 145.).max(120.);
                let input = field(
                    ui,
                    TextEdit::singleline(&mut self.target)
                        .char_limit(140)
                        .desired_width(width)
                        .hint_text(l.text("placeholder")),
                );
                let enter = input.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                let ready = !self.connecting && self.id.is_some();
                let button = ui
                    .add_enabled_ui(ready, |ui| {
                        action(
                            ui,
                            l.text(if self.connecting {
                                "connecting"
                            } else {
                                "connect"
                            }),
                            BLUE,
                        )
                    })
                    .inner;
                if ready && (button.clicked() || enter) {
                    match Target::parse(&self.target) {
                        Ok(id) => self.connect(id),
                        Err(_) => self.notice = l.text("invalid_address").into(),
                    }
                }
            });
        });
    }

    fn connect(&mut self, target: Target) {
        if matches!(target,Target::Key(id) if Some(id)==self.id) {
            self.notice = self.language.text("self").into();
            return;
        }
        if self.id.is_some() && !self.connecting && self.dial.try_send((target, self.mode)).is_ok()
        {
            if let Target::Key(id) = target {
                self.target = address::format(id);
            }
            self.connecting = true;
            self.notice.clear();
        }
    }

    fn recents(&mut self, ui: &mut Ui) {
        use crate::cards::Action;
        let l = self.language;
        let items = self.history.ordered();
        let mut refresh = false;
        let mut choice = None;
        ui.add_space(10.);
        ui.horizontal(|ui| {
            ui.label(RichText::new(l.text("recent")).size(21.).strong());
            if !items.is_empty() && self.mode == Mode::Terminal {
                ui.colored_label(BLUE, l.text("terminal"));
            }
            if !items.is_empty() && self.auto_check {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    refresh = ui
                        .add_enabled(!self.connecting, Button::new(l.text("refresh")))
                        .clicked();
                });
            }
        });
        if items.is_empty() {
            ui.colored_label(MUTED, l.text("empty"));
        } else {
            let gap = 12.;
            let columns = (((ui.available_width() + gap) / 201.) as usize).clamp(1, 4);
            let width = (ui.available_width() - gap * (columns - 1) as f32) / columns as f32;
            let results = self.monitor.results.borrow();
            for row in items.chunks(columns) {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = gap;
                    for item in row {
                        let status = results.get(&item.id).copied();
                        let action = ui
                            .push_id(item.id, |ui| {
                                crate::cards::device(ui, item, width, l, status, self.auto_check)
                            })
                            .inner;
                        if let Some(a) = action {
                            choice = Some((item.id, a));
                        }
                    }
                });
            }
        }
        if let Some((id, action)) = choice {
            match action {
                Action::Connect => self.connect(Target::Key(id)),
                Action::Toggle => {
                    if !self.history.toggle(id) {
                        self.notice = l.text("pin_limit").into()
                    }
                }
                Action::Rename => {
                    if let Some(item) = self.history.get_mut(id) {
                        self.editing = Some((id, item.name.clone()));
                    }
                }
                Action::Copy => {
                    ui.ctx().copy_text(address::format(id));
                    self.notice = l.text("copied").into();
                }
                Action::Forget => {
                    self.history.forget(id);
                    if address::parse(&self.target).ok() == Some(id) {
                        self.target.clear();
                    }
                }
            }
        }
        if refresh {
            self.sync_checks(true);
        }
    }

    fn sync_checks(&self, refresh: bool) {
        let ids = if self.auto_check
            && self.id.is_some()
            && !self.connecting
            && !self.background.hidden
            && self.session.stop.is_none()
            && self.session.since.is_none()
        {
            self.history
                .ordered()
                .into_iter()
                .map(|entry| entry.id)
                .collect()
        } else {
            Vec::new()
        };
        self.monitor.update(ids, refresh);
    }

    fn rename(&mut self, ctx: &Context) {
        let Some((id, name)) = &mut self.editing else {
            return;
        };
        let l = self.language;
        let mut done = false;
        Modal::new(Id::unique("name")).show(ctx, |ui| {
            ui.heading(l.text("rename"));
            ui.label(l.text("name_hint"));
            let input = field(
                ui,
                TextEdit::singleline(name)
                    .char_limit(40)
                    .hint_text(l.text("remote_device")),
            );
            input.request_focus();
            ui.horizontal(|ui| {
                if action(ui, l.text("save_name"), BLUE).clicked()
                    || ui.input(|i| i.key_pressed(Key::Enter))
                {
                    if let Some(item) = self.history.get_mut(*id) {
                        item.name = name.trim().to_owned();
                    }
                    done = true;
                }
                if ui.button(l.text("cancel")).clicked() || ui.input(|i| i.key_pressed(Key::Escape))
                {
                    done = true;
                }
            });
        });
        if done {
            self.editing = None;
        }
    }

    fn verify(&mut self, ui: &mut Ui) {
        let l = self.language;
        let s = &mut self.session;
        let terminal = s.project.is_some() || (!s.host && self.mode == Mode::Terminal);
        card(ui, |ui| {
            if terminal {
                ui.colored_label(BLUE, l.text("terminal"));
            }
            if s.choose.is_some() {
                title(ui, l.text("choose_method"), l.text("choose_hint"));
                let mut manual = ui.button(l.text("request_access")).clicked();
                ui.separator();
                let label = ui.label(l.text("password"));
                let input = field(
                    ui,
                    TextEdit::singleline(&mut *s.password)
                        .password(true)
                        .char_limit(128)
                        .desired_width(340.),
                )
                .labelled_by(label.id);
                let mut direct = false;
                ui.horizontal(|ui| {
                    direct = !s.password.is_empty()
                        && (ui.button(l.text("password_connect")).clicked()
                            || (input.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter))));
                    if s.password.is_empty() {
                        ui.add_enabled(false, Button::new(l.text("password_connect")));
                    }
                    if ui.button(l.text("cancel")).clicked() {
                        s.disconnect();
                        manual = false;
                        direct = false;
                    }
                });
                if (manual || direct)
                    && let Some(choose) = s.choose.take()
                {
                    let password = std::mem::take(&mut s.password);
                    s.direct = direct;
                    let _ = choose.send(direct.then_some(password));
                }
                return;
            }
            if s.direct {
                ui.spinner();
                ui.label(l.text("authenticating"));
                if ui.button(l.text("cancel")).clicked() {
                    s.disconnect();
                }
                return;
            }
            title(
                ui,
                l.text(if s.project.is_some() {
                    "terminal_incoming"
                } else if s.host {
                    "incoming"
                } else {
                    "pending"
                }),
                l.text("verify"),
            );
            ui.label(
                RichText::new(&s.code)
                    .strong()
                    .monospace()
                    .size(36.)
                    .color(BLUE),
            );
            if s.host {
                if let Some(p) = &s.project {
                    ui.strong(p.agent.name());
                    ui.monospace(p.folder.display().to_string());
                    ui.colored_label(RED, l.text("terminal_warning"));
                } else {
                    ui.colored_label(RED, l.text("warning"));
                    ui.checkbox(&mut s.access.control, l.text("control"));
                    ui.checkbox(&mut s.access.files, l.text("files"));
                    s.choose_screen(ui, l, false);
                    if s.v4 {
                        ui.checkbox(&mut s.access.clipboard, l.text("allow_clip"));
                        ui.checkbox(&mut s.access.sound, l.text("allow_sound"));
                    }
                }
                ui.separator();
                ui.checkbox(&mut s.checked, l.text("checked"));
            }
            ui.horizontal(|ui| {
                if s.host
                    && ui
                        .add_enabled_ui(s.checked && s.approve.is_some(), |ui| {
                            action(
                                ui,
                                l.text(if terminal {
                                    "terminal_accept"
                                } else {
                                    "accept"
                                }),
                                GREEN,
                            )
                        })
                        .inner
                        .clicked()
                    && let Some(approve) = s.approve.take()
                {
                    let _ = approve.send(s.access);
                }
                if ui
                    .button(l.text(if s.host { "decline" } else { "stop" }))
                    .clicked()
                {
                    s.disconnect()
                }
            });
        });
    }

    fn terminal(&mut self, ui: &mut Ui) {
        let s = &mut self.session;
        let l = self.language;
        ui.visuals_mut().clone_from(&Visuals::dark());
        ui.horizontal_wrapped(|ui| {
            if action(ui, l.text("stop"), RED).clicked() {
                s.disconnect();
            }
            if s.host {
                ui.strong(l.text("terminal_host"));
            }
            if s.direct {
                ui.colored_label(Color32::LIGHT_RED, l.text("password_session"));
            }
            if let Some(term) = &mut s.terminal {
                term.toolbar(ui, l);
            }
        });
        ui.add_space(6.);
        if let Some(term) = &mut s.terminal {
            term.show(ui, l);
        }
    }

    fn active(&mut self, ui: &mut Ui) {
        let s = &mut self.session;
        let l = self.language;
        ui.horizontal_wrapped(|ui| {
            if action(ui, l.text("stop"), RED).clicked() {
                s.disconnect();
            }
            ui.strong(l.text(if s.host { "hosting" } else { "viewing" }));
            if s.direct {
                ui.colored_label(RED, l.text("password_session"));
            }
            ui.colored_label(
                MUTED,
                l.text(if s.access.control {
                    "control"
                } else {
                    "view_only"
                }),
            );
            if let Some(link) = s.link.as_ref().and_then(|link| *link.borrow()) {
                let (color, name, hint) = if link.relay {
                    (RED, "relayed", "relayed_hint")
                } else {
                    (GREEN, "connected_directly", "connected_directly_hint")
                };
                ui.colored_label(
                    color,
                    format!("{} · {} ms", l.text(name), link.rtt.as_millis()),
                )
                .on_hover_text(l.text(hint));
            }
            if s.access.files {
                let send = ui.button(l.text("send")).clicked();
                let ask = ui.button(l.text("request")).clicked();
                if send || ask {
                    let path = if send {
                        rfd::FileDialog::new().pick_file()
                    } else {
                        None
                    };
                    if (ask || path.is_some())
                        && let Some(queue) = &s.queue
                    {
                        s.requested = false;
                        self.notice = l
                            .text(if queue.try_send(path).is_ok() {
                                "transferring"
                            } else {
                                "busy"
                            })
                            .into();
                    }
                }
            }
        });
        s.tools(ui, l, &mut self.notice);
        s.call_bar(ui, l, &mut self.preferences.sound);
        if s.requested {
            ui.horizontal(|ui| {
                ui.label(l.text("requested"));
                if ui.button(l.text("choose")).clicked() {
                    if let Some(path) = rfd::FileDialog::new().pick_file()
                        && let Some(queue) = &s.queue
                    {
                        self.notice = l
                            .text(if queue.try_send(Some(path)).is_ok() {
                                "transferring"
                            } else {
                                "busy"
                            })
                            .into();
                    }
                    s.requested = false;
                }
                if ui.button(l.text("decline")).clicked() {
                    s.requested = false;
                }
            });
        }
        if let Some((name, size, reply)) = &s.offer {
            let mut done = reply.is_closed();
            let mut folder = None;
            ui.horizontal_wrapped(|ui| {
                ui.strong(l.text("offer"));
                ui.label(format!("{name} · {size} B"));
                if ui.button(l.text("save")).clicked() {
                    folder = rfd::FileDialog::new().pick_folder();
                    done = true;
                }
                if ui.button(l.text("decline")).clicked() {
                    done = true;
                }
            });
            if done && let Some((_, _, reply)) = s.offer.take() {
                let _ = reply.send(folder);
            }
        }
        if !self.notice.is_empty() {
            ui.colored_label(BLUE, &self.notice);
        }
        if s.host {
            ui.add_space(18.);
            card(ui, |ui| {
                title(ui, l.text("details"), l.text("host_hint"));
                for (on, key) in [(s.access.control, "control"), (s.access.files, "files")] {
                    if on {
                        ui.strong(l.text(key));
                    }
                }
            });
        } else if let Some(texture) = &s.frame {
            if s.access.control {
                ui.small(l.text("focus"));
            }
            let size = texture.resolution_vec2();
            let scale = (ui.available_width() / size.x)
                .min(ui.available_height() / size.y)
                .max(0.01);
            let response = ui
                .add(egui::Image::new((texture.id(), size * scale)).sense(Sense::click_and_drag()));
            if s.access.control {
                s.forward(ui, &response);
            }
        } else {
            ui.spinner();
            ui.label(l.text("first_frame"));
        }
    }
}

impl eframe::App for App {
    fn save(&mut self, storage: &mut dyn eframe::Storage) {
        self.history.save(storage);
        storage.set_string(
            "tray",
            if self.background.enabled() {
                "on"
            } else {
                "off"
            }
            .into(),
        );
        storage.set_string(
            "presence",
            if self.auto_check { "on" } else { "off" }.into(),
        );
        self.preferences.updates.save(storage);
        self.preferences.sound.save(storage);
        self.star.save(storage);
        storage.set_string("language", LANGUAGES[self.language.0].0.into());
    }

    // eframe skips `ui` while the window is hidden, minimized or covered. Handle session
    // events, tray actions and close requests here so the app answers from the background.
    fn logic(&mut self, ctx: &Context, _: &mut eframe::Frame) {
        let l = self.language;
        self.background.poll(ctx, l);
        self.poll(ctx);
        if self.background.hidden
            || self.session.stop.is_some()
            || self.connecting
            || self.settings
            || self.background.quitting
        {
            self.retry = None;
        } else if let Some((id, when)) = self.retry
            && Instant::now() >= when
        {
            self.retry = None;
            self.mode = Mode::Desktop;
            self.connect(Target::Key(id));
        }
        if crate::update::RESTART.get().is_some() {
            self.background.quitting = true;
            ctx.send_viewport_cmd(ViewportCommand::Close);
            return;
        }
        self.preferences.updates.poll(
            ctx,
            !self.connecting && self.session.stop.is_none() && self.session.since.is_none(),
        );
        if self.background.quitting {
            self.session.disconnect();
            return;
        }
        if ctx.input(|i| i.viewport().close_requested()) && self.background.enabled() {
            ctx.send_viewport_cmd(ViewportCommand::CancelClose);
            self.session.disconnect();
            self.preferences.clear();
            self.settings = false;
            self.editing = None;
            self.background.hide(ctx);
        }
        self.sync_checks(false);
    }

    fn ui(&mut self, ui: &mut Ui, _: &mut eframe::Frame) {
        if self.background.quitting || self.background.hidden {
            return;
        }
        let l = self.language;
        let ctx = &ui.ctx().clone();
        if ctx.input(|i| i.key_pressed(Key::F12)) {
            self.retry = None;
            self.session.disconnect();
        }
        ctx.request_repaint_after(Duration::from_millis(if self.session.since.is_some() {
            32
        } else {
            150
        }));
        if self.session.terminal.is_some() {
            CentralPanel::default()
                .frame(
                    Frame::new()
                        .fill(Color32::from_rgb(26, 34, 49))
                        .inner_margin(8),
                )
                .show(ui, |ui| self.terminal(ui));
            return;
        }
        Panel::top("header")
            .exact_size(66.)
            .frame(
                Frame::new()
                    .fill(Color32::WHITE)
                    .inner_margin(Margin::symmetric(24, 14)),
            )
            .show(ui, |ui| self.header(ui));
        CentralPanel::default()
            .frame(Frame::new().fill(BG).inner_margin(18))
            .show(ui, |ui| {
                if self.session.stop.is_none()
                    && let Some((_, when)) = self.retry
                {
                    ui.heading(l.text("reconnecting"));
                    ui.label(format!(
                        "{} · {} s",
                        l.text("reauthorize"),
                        when.saturating_duration_since(Instant::now()).as_secs() + 1
                    ));
                    if ui.button(l.text("cancel")).clicked() {
                        self.retry = None;
                    }
                    return;
                }
                if self.session.input.is_some() {
                    self.active(ui);
                    return;
                }
                ScrollArea::vertical().show(ui, |ui| {
                    let width = ui.available_width().min(840.);
                    ui.vertical_centered(|ui| {
                        ui.set_width(width);
                        ui.with_layout(Layout::top_down(Align::Min), |ui| {
                            ui.add_space(12.);
                            if self.session.stop.is_some() {
                                self.verify(ui);
                            } else {
                                if !self.settings {
                                    let update = self.preferences.updates.banner(ui, l);
                                    if !update
                                        && !self.connecting
                                        && let Some(message) = self.star.banner(ui, l)
                                    {
                                        self.notice = message.into();
                                    }
                                }
                                self.home(ui);
                            }
                            if !self.background.error().is_empty() {
                                ui.colored_label(RED, self.background.error());
                            }
                            if !self.notice.is_empty() {
                                ui.colored_label(BLUE, &self.notice);
                            }
                            if self.session.stop.is_none() {
                                self.recents(ui);
                                ui.add_space(8.);
                            }
                            ui.horizontal(|ui| {
                                ui.small(format!("NodRelio  {}", env!("CARGO_PKG_VERSION")));
                                ui.hyperlink_to(
                                    l.text("source"),
                                    "https://github.com/emachado9202/NodRelio",
                                );
                            });
                        });
                    });
                });
            });
        Window::new(l.text("settings"))
            .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
            .id(Id::unique("preferences"))
            .open(&mut self.settings)
            .collapsible(false)
            .resizable(false)
            .show(ctx, |ui| {
                self.preferences.show(
                    ui,
                    &mut self.language,
                    &mut self.auto_check,
                    &mut self.background,
                    &self.gate,
                    self.persistent,
                );
            });
        if !self.settings {
            self.preferences.clear();
        }
        self.rename(ctx);
        self.session.incoming_call(ctx, self.language);
    }
}

impl Session {
    fn choose_screen(&mut self, ui: &mut Ui, l: Language, active: bool) {
        if self.screens.len() < 2 {
            return;
        }
        let selected = self.access.monitor;
        let name = self
            .screens
            .iter()
            .find(|(i, _)| Some(*i) == selected)
            .map(|(_, name)| name.as_str())
            .unwrap_or(l.text("primary_monitor"));
        let mut change = None;
        egui::ComboBox::from_id_salt("shared monitor")
            .selected_text(name)
            .show_ui(ui, |ui| {
                for (id, name) in &self.screens {
                    if ui.selectable_label(selected == Some(*id), name).clicked() {
                        change = Some(*id);
                    }
                }
            });
        if let Some(id) = change {
            self.access.monitor = Some(id);
            if active {
                if self.access.control {
                    self.stats.paused.store(true, Relaxed);
                }
                *self.stats.monitor.lock().unwrap() = Some(id);
            }
        }
    }

    fn tools(&mut self, ui: &mut Ui, l: Language, notice: &mut String) {
        ui.horizontal_wrapped(|ui| {
            if self.host {
                self.choose_screen(ui, l, true);
                if self.access.control {
                    let paused = self.stats.paused.load(Relaxed);
                    if ui
                        .button(l.text(if paused {
                            "resume_control"
                        } else {
                            "pause_control"
                        }))
                        .clicked()
                    {
                        self.stats.paused.store(!paused, Relaxed);
                    }
                }
                if self.media.is_some() && !self.stats.fallback.load(Relaxed) {
                    let mut jpeg = self.stats.jpeg.load(Relaxed);
                    if ui.checkbox(&mut jpeg, l.text("jpeg_mode")).changed() {
                        self.stats.jpeg.store(jpeg, Relaxed);
                    }
                }
            }
            if let Some(panel) = &mut self.media {
                if self.access.sound {
                    let mut enabled = panel.audible.load(Relaxed);
                    if ui
                        .checkbox(&mut enabled, l.text("computer_sound"))
                        .changed()
                    {
                        panel.audible.store(enabled, Relaxed);
                    }
                    if self.call != Status::Idle {
                        ui.small(l.text("sound_paused"));
                    }
                }
                if self.access.clipboard {
                    if ui.button(l.text("send_clip")).clicked() {
                        *notice = match arboard::Clipboard::new().and_then(|mut c| c.get_text()) {
                            Ok(text)
                                if !text.is_empty() && text.len() <= crate::media::TEXT_LIMIT =>
                            {
                                if panel.send.try_send(text).is_ok() {
                                    l.text("clip_sent")
                                } else {
                                    l.text("busy")
                                }
                            }
                            _ => l.text("clip_limit"),
                        }
                        .into();
                    }
                    if panel.received.has_changed().unwrap_or(false) {
                        self.clip = panel.received.borrow_and_update().clone();
                    }
                }
            }
            if self.v4
                && !self.host
                && self.access.control
                && let Some(tx) = &self.input
            {
                ui.menu_button(l.text("shortcuts"), |ui| {
                    for (label, key, primary, alt, shift) in [
                        (l.text("shortcut_copy"), 'c', true, false, false),
                        (l.text("shortcut_paste"), 'v', true, false, false),
                        (l.text("shortcut_all"), 'a', true, false, false),
                        (l.text("shortcut_undo"), 'z', true, false, false),
                        (l.text("shortcut_save"), 's', true, false, false),
                        ("Alt + Tab", '\t', false, true, false),
                        ("Shift + Tab", '\t', false, false, true),
                    ] {
                        if ui.button(label).clicked() {
                            if tx
                                .try_send(Input::Shortcut {
                                    key,
                                    primary,
                                    alt,
                                    shift,
                                })
                                .is_err()
                            {
                                *notice = l.text("busy").into();
                            }
                            ui.close();
                        }
                    }
                });
            }
            ui.toggle_value(&mut self.details, l.text("diagnostics"));
        });
        if self.details
            && let Some(link) = self.link.as_ref().and_then(|rx| *rx.borrow())
        {
            let codec = match self.stats.codec.load(Relaxed) {
                1 => "H.264 CPU",
                2 => "H.264 HW",
                _ => "JPEG",
            };
            ui.horizontal_wrapped(|ui| {
                ui.strong(codec);
                if let Some(image) = &self.frame {
                    let [w, h] = image.resolution();
                    ui.label(format!("{w}×{h}"));
                }
                ui.label(format!(
                    "{} FPS · {} KiB/s · {:.1}% {} · {} {}",
                    link.fps,
                    link.bytes_per_second / 1024,
                    link.loss,
                    l.text("packet_loss"),
                    link.switches,
                    l.text("switches")
                ));
                ui.label(format!(
                    "{} {} ms",
                    l.text(if self.host { "encode" } else { "decode" }),
                    self.stats.work_ms.load(Relaxed)
                ));
                if self.host {
                    ui.label(format!(
                        "{} {} ms",
                        l.text("send"),
                        self.stats.send_ms.load(Relaxed)
                    ));
                }
            });
        }
        if let Some(text) = self.clip.as_ref() {
            let mut close = false;
            ui.horizontal_wrapped(|ui| {
                ui.label(format!("{} · {} B", l.text("clip_offer"), text.len()));
                if ui.button(l.text("clip_use")).clicked() {
                    ui.ctx().copy_text(text.clone());
                    close = true;
                }
                if ui.button(l.text("decline")).clicked() {
                    close = true;
                }
            });
            if close {
                self.clip = None;
            }
        }
        for meter in [&self.progress.send, &self.progress.receive] {
            if let Some(task) = meter.status() {
                ui.horizontal_wrapped(|ui| {
                    ui.label(l.text(task.phase));
                    if task.size > 0 {
                        ui.add(
                            ProgressBar::new(task.done as f32 / task.size as f32)
                                .desired_width(140.)
                                .show_percentage(),
                        );
                        ui.small(format!(
                            "{} / {} KiB",
                            task.done.div_ceil(1024),
                            task.size.div_ceil(1024)
                        ));
                    }
                    if let Some(speed) = task.speed() {
                        ui.small(format!("{} KiB/s", speed / 1024));
                    }
                    if task.phase != "confirming" && ui.button(l.text("cancel")).clicked() {
                        task.cancel.send_replace(true);
                    }
                });
            }
        }
    }

    fn disconnect(&mut self) {
        if let Some(stop) = self.stop.take() {
            let _ = stop.send(());
        }
    }

    fn command(&self, command: Command) {
        if let Some(voice) = &self.voice {
            let _ = voice.commands.try_send(command);
        }
    }

    fn call_bar(&mut self, ui: &mut Ui, l: Language, sound: &mut crate::voice_ui::Sound) {
        let Some(voice) = self.voice.clone() else {
            return;
        };
        voice.shared.choose(&sound.choice);
        ui.horizontal_wrapped(|ui| match self.call {
            Status::Idle | Status::Incoming => {
                if ui.button(l.text("call")).clicked() {
                    self.command(Command::Call);
                }
            }
            Status::Outgoing => {
                ui.spinner();
                ui.strong(l.text("calling"));
                if ui.button(l.text("cancel_call")).clicked() {
                    self.command(Command::HangUp);
                }
            }
            Status::Talking => {
                if action(ui, l.text("hang_up"), RED).clicked() {
                    self.command(Command::HangUp);
                }
                let muted = voice.shared.muted.load(Relaxed);
                if ui
                    .button(l.text(if muted { "unmute" } else { "mute" }))
                    .clicked()
                {
                    voice.shared.muted.store(!muted, Relaxed);
                }
                if ui
                    .selectable_label(self.show_devices, l.text("sound"))
                    .clicked()
                {
                    self.show_devices = !self.show_devices;
                    sound.refresh();
                }
                let time = self.call_start.map_or(0, |t| t.elapsed().as_secs());
                ui.colored_label(
                    GREEN,
                    format!("{}  {}:{:02}", l.text("in_call"), time / 60, time % 60),
                );
                let [own, other] = voice.shared.levels();
                for (key, level) in [("you", own), ("them", other)] {
                    ui.small(l.text(key));
                    let (r, _) = ui.allocate_exact_size(vec2(54., 8.), Sense::hover());
                    ui.painter().rect_filled(r, 4, Color32::from_gray(214));
                    let filled = r.with_max_x(r.left() + r.width() * level.sqrt());
                    ui.painter().rect_filled(filled, 4, GREEN);
                }
                if muted {
                    ui.colored_label(RED, l.text("muted"));
                }
            }
        });
        if self.call == Status::Talking {
            if self.show_devices {
                sound.show(ui, l);
            }
            let warning = match voice.shared.mic() {
                Mic::Failed => Some("mic_failed"),
                Mic::Silent => Some("mic_silent"),
                Mic::Open | Mic::Closed => None,
            };
            for key in warning
                .into_iter()
                .chain(voice.shared.speaker_failed().then_some("speaker_failed"))
            {
                ui.colored_label(RED, l.text(key));
            }
        }
    }

    fn incoming_call(&mut self, ctx: &Context, l: Language) {
        if self.call != Status::Incoming {
            return;
        }
        Modal::new(Id::unique("incoming_call")).show(ctx, |ui| {
            ui.set_width(340.);
            title(ui, l.text("incoming_call"), l.text("incoming_call_hint"));
            ui.add_space(8.);
            ui.horizontal(|ui| {
                if action(ui, l.text("accept_call"), GREEN).clicked() {
                    self.command(Command::Accept);
                }
                if action(ui, l.text("decline"), RED).clicked() {
                    self.command(Command::HangUp);
                }
            });
        });
    }

    fn forward(&mut self, ui: &mut Ui, response: &Response) {
        let rect = response.rect;
        let mut messages = Vec::new();
        let pos = |point: Pos2| {
            let p = (point - rect.min) / rect.size();
            Input::Move((p.x * 65535.) as u16, (p.y * 65535.) as u16)
        };
        ui.input(|i| {
            for event in &i.events {
                match event {
                    egui::Event::PointerMoved(p)
                        if rect.contains(*p) && response.contains_pointer() =>
                    {
                        messages.push(pos(*p))
                    }
                    egui::Event::PointerButton {
                        pos: p,
                        button,
                        pressed,
                        ..
                    } => {
                        let index = match button {
                            PointerButton::Primary => 0,
                            PointerButton::Secondary => 1,
                            _ => continue,
                        };
                        if *pressed {
                            self.typing = rect.contains(*p) && response.contains_pointer();
                            if !self.typing {
                                continue;
                            }
                            messages.push(pos(*p));
                        } else if !self.buttons[index] {
                            continue;
                        }
                        self.buttons[index] = *pressed;
                        messages.push(Input::Button {
                            right: index == 1,
                            down: *pressed,
                        });
                    }
                    egui::Event::MouseWheel { delta, .. }
                        if response.contains_pointer() && delta.y != 0. =>
                    {
                        messages.push(Input::Scroll(-delta.y.signum() as i8))
                    }
                    egui::Event::Copy
                    | egui::Event::Cut
                    | egui::Event::Paste(_)
                    | egui::Event::PasteImage(_)
                        if self.v4 && self.typing =>
                    {
                        // Forward the shortcut only. Never insert the viewer's local clipboard.
                        let key = match event {
                            egui::Event::Copy => 'c',
                            egui::Event::Cut => 'x',
                            _ => 'v',
                        };
                        messages.push(Input::Shortcut {
                            key,
                            primary: true,
                            alt: false,
                            shift: false,
                        });
                    }
                    egui::Event::Text(text)
                        if self.typing
                            && text.len() <= 512
                            && !text.chars().any(char::is_control) =>
                    {
                        messages.push(Input::Text(text.clone()))
                    }
                    egui::Event::Key {
                        key,
                        pressed: true,
                        modifiers,
                        ..
                    } if self.typing => {
                        if self.v4
                            && (modifiers.command
                                || modifiers.ctrl
                                || modifiers.alt
                                || modifiers.shift && *key == Key::Tab)
                        {
                            let name = key.name();
                            let letter = if *key == Key::Tab {
                                Some('\t')
                            } else if name.len() == 1 && name.as_bytes()[0].is_ascii_alphanumeric()
                            {
                                name.to_ascii_lowercase().chars().next()
                            } else {
                                None
                            };
                            if let Some(key) = letter {
                                messages.push(Input::Shortcut {
                                    key,
                                    primary: modifiers.command || modifiers.ctrl,
                                    alt: modifiers.alt,
                                    shift: modifiers.shift,
                                });
                                continue;
                            }
                        }
                        let special = match key {
                            Key::ArrowUp => Special::Up,
                            Key::ArrowDown => Special::Down,
                            Key::ArrowLeft => Special::Left,
                            Key::ArrowRight => Special::Right,
                            Key::Enter => Special::Enter,
                            Key::Tab => Special::Tab,
                            Key::Backspace => Special::Backspace,
                            Key::Escape => Special::Escape,
                            Key::Home => Special::Home,
                            Key::End => Special::End,
                            Key::Delete => Special::Delete,
                            Key::PageUp => Special::PageUp,
                            Key::PageDown => Special::PageDown,
                            _ => continue,
                        };
                        messages.push(Input::Special(special));
                    }
                    egui::Event::WindowFocused(false) => {
                        self.typing = false;
                        for (index, held) in self.buttons.iter_mut().enumerate() {
                            if *held {
                                messages.push(Input::Button {
                                    right: index == 1,
                                    down: false,
                                });
                                *held = false;
                            }
                        }
                    }
                    _ => {}
                }
            }
        });
        for message in messages {
            if let Some(input) = &self.input
                && input.try_send(message).is_err()
            {
                self.disconnect();
                break;
            }
        }
    }
}

#[test]
fn incoming_call_is_answered_from_the_popup() {
    use crate::call;
    let (commands, mut sent) = mpsc::channel(4);
    let mut session = Session {
        voice: Some(Voice {
            commands,
            shared: Default::default(),
        }),
        ..Default::default()
    };
    let l = Language::default();
    let ctx = Context::default();
    let mut sound = crate::voice_ui::Sound::default();
    let mut frame = |session: &mut Session, events| {
        let input = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(560., 540.))),
            events,
            ..Default::default()
        };
        let output = ctx.run_ui(input, |ui| {
            session.call_bar(ui, l, &mut sound);
            session.incoming_call(ui.ctx(), l);
        });
        let labels: Vec<_> = output
            .shapes
            .iter()
            .filter_map(|s| match &s.shape {
                Shape::Text(t) => Some((
                    t.galley.text().to_owned(),
                    t.visual_bounding_rect().center(),
                )),
                _ => None,
            })
            .collect();
        output.drop_without_applying_deltas();
        labels
    };
    let mut click = |session: &mut Session, label: &str| {
        frame(session, vec![]);
        frame(session, vec![]);
        let labels = frame(session, vec![]);
        let pos = labels
            .iter()
            .find(|(text, _)| text == label)
            .unwrap_or_else(|| panic!("{label} is missing from {labels:?}"))
            .1;
        assert!(Rect::from_min_size(Pos2::ZERO, vec2(560., 540.)).contains(pos));
        let button = |pressed| egui::Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        frame(session, vec![egui::Event::PointerMoved(pos)]);
        frame(session, vec![button(true)]);
        frame(session, vec![button(false)]);
    };
    click(&mut session, "Call");
    assert!(matches!(sent.try_recv(), Ok(call::Command::Call)));
    session.call = Status::Incoming;
    click(&mut session, "Accept");
    assert!(matches!(sent.try_recv(), Ok(call::Command::Accept)));
    click(&mut session, "Decline");
    assert!(matches!(sent.try_recv(), Ok(call::Command::HangUp)));
    session.call = Status::Talking;
    click(&mut session, "Mute");
    let voice = session.voice.clone().unwrap();
    assert!(voice.shared.muted.load(Relaxed));
    click(&mut session, "Sound");
    click(&mut session, "Hang up");
    assert!(matches!(sent.try_recv(), Ok(call::Command::HangUp)));
}

#[test]
fn remote_paste_forwards_only_the_shortcut() {
    let ctx = Context::default();
    let (tx, mut rx) = mpsc::channel(4);
    let mut s = Session {
        v4: true,
        typing: true,
        input: Some(tx),
        ..Default::default()
    };
    let frame = ctx.run_ui(
        RawInput {
            events: vec![egui::Event::Paste("local text must stay local".into())],
            ..Default::default()
        },
        |ui| {
            let response = ui.label("Remote desktop");
            s.forward(ui, &response);
        },
    );
    frame.drop_without_applying_deltas();
    assert!(matches!(
        rx.try_recv(),
        Ok(Input::Shortcut {
            key: 'v',
            primary: true,
            alt: false,
            shift: false
        })
    ));
    assert!(rx.try_recv().is_err());
}
