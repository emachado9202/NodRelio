use crate::{
    address,
    desktop::{Input, Special},
    i18n::{LANGUAGES, Language},
    net::{self, Access, Event},
};
use eframe::egui::{self, *};
use iroh::EndpointId;
use std::{path::PathBuf, time::Duration};
use tokio::sync::{mpsc, oneshot};

const INK: Color32 = Color32::from_rgb(25, 40, 62);
const MUTED: Color32 = Color32::from_rgb(79, 98, 119);
const BLUE: Color32 = Color32::from_rgb(38, 74, 207);
const GREEN: Color32 = Color32::from_rgb(0, 118, 94);
const RED: Color32 = Color32::from_rgb(183, 39, 57);
const BG: Color32 = Color32::from_rgb(242, 245, 250);

#[derive(Default)]
struct Session {
    host: bool,
    code: String,
    checked: bool,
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
}

pub struct App {
    id: Option<EndpointId>,
    online: bool,
    settings: bool,
    language: Language,
    target: String,
    connecting: bool,
    notice: String,
    events: mpsc::Receiver<Event>,
    dial: mpsc::Sender<EndpointId>,
    session: Session,
}

fn action(ui: &mut Ui, caption: &str, color: Color32) -> Response {
    ui.add(
        Button::new(RichText::new(caption).strong().color(Color32::WHITE))
            .fill(color)
            .corner_radius(8)
            .min_size(vec2(110., 36.)),
    )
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
        style.visuals.selection.bg_fill = BLUE;
        style.spacing.button_padding = vec2(14., 9.);
        style.spacing.item_spacing = vec2(9., 9.);
        style
            .text_styles
            .insert(TextStyle::Body, FontId::proportional(15.));
        style
            .text_styles
            .insert(TextStyle::Button, FontId::proportional(14.));
        cc.egui_ctx.set_style(style);
        let (ui, events) = mpsc::channel(8);
        let (dial, dials) = mpsc::channel(1);
        tokio::spawn(async move {
            if let Err(e) = net::run(ui.clone(), dials).await {
                let _ = ui.send(Event::End(e.to_string())).await;
            }
        });
        Self {
            id: None,
            online: false,
            settings: false,
            language,
            target: String::new(),
            connecting: false,
            notice: String::new(),
            events,
            dial,
            session: Session::default(),
        }
    }

    fn poll(&mut self, ctx: &Context) {
        for _ in 0..8 {
            let Ok(event) = self.events.try_recv() else {
                break;
            };
            let s = &mut self.session;
            match event {
                Event::Ready(id) => self.id = Some(id),
                Event::Online => self.online = true,
                Event::Verify {
                    code,
                    approve,
                    stop,
                } => {
                    self.notice.clear();
                    self.settings = false;
                    *s = Session {
                        host: approve.is_some(),
                        code,
                        approve,
                        stop: Some(stop),
                        ..Default::default()
                    };
                    ctx.send_viewport_cmd(ViewportCommand::RequestUserAttention(
                        UserAttentionType::Informational,
                    ));
                }
                Event::Active {
                    access,
                    input,
                    queue,
                } => {
                    s.access = access;
                    s.input = Some(input);
                    s.queue = Some(queue);
                }
                Event::Frame(image) => match &mut s.frame {
                    Some(tex) => tex.set(image, TextureOptions::LINEAR),
                    None => {
                        s.frame = Some(ctx.load_texture("desktop", image, TextureOptions::LINEAR))
                    }
                },
                Event::End(msg) => {
                    self.connecting = false;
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
            title(ui, l.text("share"), l.text("share_hint"));
            let addr = self.id.map(address::format).unwrap_or_else(|| "…".into());
            Frame::new()
                .fill(BG)
                .inner_margin(12)
                .corner_radius(8)
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.label(RichText::new(&addr).monospace().size(17.).color(INK));
                });
            ui.horizontal_wrapped(|ui| {
                ui.add_enabled_ui(self.id.is_some(), |ui| {
                    if action(ui, l.text("copy"), BLUE).clicked() {
                        ui.ctx().copy_text(addr);
                        self.notice = l.text("copied").into();
                    }
                });
                ui.label(RichText::new(l.text("temporary")).size(13.).color(MUTED));
            });
        });
        ui.add_space(8.);
        card(ui, |ui| {
            title(ui, l.text("connect_title"), l.text("connect_hint"));
            ui.horizontal(|ui| {
                let width = (ui.available_width() - 145.).max(120.);
                let field = ui.add(
                    TextEdit::singleline(&mut self.target)
                        .background_color(BG)
                        .char_limit(140)
                        .desired_width(width)
                        .margin(10)
                        .hint_text(l.text("placeholder")),
                );
                let enter = field.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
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
                    match address::parse(&self.target) {
                        Ok(id) if Some(id) == self.id => self.notice = l.text("self").into(),
                        Ok(id) => {
                            if self.dial.try_send(id).is_ok() {
                                self.connecting = true;
                                self.notice.clear();
                            }
                        }
                        Err(e) => self.notice = e.to_string(),
                    }
                }
            });
        });
    }

    fn verify(&mut self, ui: &mut Ui) {
        let l = self.language;
        let s = &mut self.session;
        card(ui, |ui| {
            title(
                ui,
                l.text(if s.host { "incoming" } else { "pending" }),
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
                ui.colored_label(RED, l.text("warning"));
                ui.checkbox(&mut s.access.control, l.text("control"));
                ui.checkbox(&mut s.access.files, l.text("files"));
                ui.separator();
                ui.checkbox(&mut s.checked, l.text("checked"));
            }
            ui.horizontal(|ui| {
                if s.host
                    && ui
                        .add_enabled_ui(s.checked && s.approve.is_some(), |ui| {
                            action(ui, l.text("accept"), GREEN)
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

    fn active(&mut self, ui: &mut Ui) {
        let s = &mut self.session;
        let l = self.language;
        ui.horizontal_wrapped(|ui| {
            if action(ui, l.text("stop"), RED).clicked() {
                s.disconnect();
            }
            ui.strong(l.text(if s.host { "hosting" } else { "viewing" }));
            ui.colored_label(
                MUTED,
                l.text(if s.access.control {
                    "control"
                } else {
                    "view_only"
                }),
            );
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
            let size = texture.size_vec2();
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
        storage.set_string("language", LANGUAGES[self.language.0].0.into());
    }

    fn update(&mut self, ctx: &Context, _: &mut eframe::Frame) {
        self.poll(ctx);
        let l = self.language;
        if ctx.input(|i| i.key_pressed(Key::F12)) {
            self.session.disconnect();
        }
        ctx.request_repaint_after(Duration::from_millis(if self.session.input.is_some() {
            32
        } else {
            150
        }));
        TopBottomPanel::top("header")
            .exact_height(66.)
            .frame(
                Frame::new()
                    .fill(Color32::WHITE)
                    .inner_margin(Margin::symmetric(24, 14)),
            )
            .show(ctx, |ui| self.header(ui));
        CentralPanel::default()
            .frame(Frame::new().fill(BG).inner_margin(18))
            .show(ctx, |ui| {
                if self.session.input.is_some() {
                    self.active(ui);
                    return;
                }
                ScrollArea::vertical().show(ui, |ui| {
                    let width = ui.available_width().min(660.);
                    ui.vertical_centered(|ui| {
                        ui.set_width(width);
                        ui.with_layout(Layout::top_down(Align::Min), |ui| {
                            ui.add_space(12.);
                            if self.session.stop.is_some() {
                                self.verify(ui);
                            } else {
                                self.home(ui);
                            }
                            if !self.notice.is_empty() {
                                ui.colored_label(BLUE, &self.notice);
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
            .id(Id::new("preferences"))
            .open(&mut self.settings)
            .collapsible(false)
            .resizable(false)
            .show(ctx, |ui| {
                ComboBox::from_label(l.text("language"))
                    .selected_text(LANGUAGES[l.0].1)
                    .show_ui(ui, |ui| {
                        for (i, (_, name, _)) in LANGUAGES.iter().enumerate() {
                            ui.selectable_value(&mut self.language.0, i, *name);
                        }
                    });
            });
    }
}

impl Session {
    fn disconnect(&mut self) {
        if let Some(stop) = self.stop.take() {
            let _ = stop.send(());
        }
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
                    egui::Event::Text(text)
                        if self.typing
                            && text.len() <= 512
                            && !text.chars().any(char::is_control) =>
                    {
                        messages.push(Input::Text(text.clone()))
                    }
                    egui::Event::Key {
                        key, pressed: true, ..
                    } if self.typing => {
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
