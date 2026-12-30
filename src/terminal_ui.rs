//! Local project authorization and a VT display. Escape sequences never access
//! the viewer's clipboard, window title, filesystem or URL handler.
use crate::{
    access::Gate,
    i18n::Language,
    terminal::{Agent, INITIAL, Info, Input, MAX_INPUT, Project},
};
use eframe::egui::*;
use std::path::PathBuf;
use tokio::sync::mpsc;

pub struct Setup {
    project: Project,
    automatic: bool,
    error: String,
}

impl Setup {
    pub fn new(gate: &Gate) -> Self {
        let (project, automatic) = gate.project().unwrap_or_else(|| {
            let agent = Agent::Codex;
            (
                Project {
                    folder: PathBuf::new(),
                    agent,
                    executable: agent.find().unwrap_or_default(),
                },
                false,
            )
        });
        Self {
            project,
            automatic,
            error: String::new(),
        }
    }

    pub fn show(&mut self, ui: &mut Ui, l: Language, gate: &Gate) {
        let current = gate.project();
        ui.horizontal_wrapped(|ui| {
            ui.strong(l.text("terminal"));
            if current.is_some() {
                ui.colored_label(Color32::DARK_GREEN, l.text("terminal_on"));
                if ui.button(l.text("terminal_disable")).clicked() {
                    match gate.set_project(None, false) {
                        Ok(()) => *self = Self::new(gate),
                        Err(e) => self.error = e.to_string(),
                    }
                }
            } else {
                ui.label(l.text("terminal_off"));
            }
        });
        ui.small(l.text("terminal_setup"));
        let p = &mut self.project;
        ui.horizontal_wrapped(|ui| {
            for agent in [Agent::Codex, Agent::Claude] {
                if ui
                    .selectable_value(&mut p.agent, agent, agent.name())
                    .changed()
                {
                    p.executable = agent.find().unwrap_or_default();
                    self.automatic = false;
                    self.error.clear();
                }
            }
        });
        ui.horizontal_wrapped(|ui| {
            if ui.button(l.text("terminal_locate")).clicked()
                && let Some(file) = rfd::FileDialog::new().pick_file()
            {
                p.executable = file;
                self.automatic = false;
                self.error.clear();
            }
            if p.executable.as_os_str().is_empty() {
                ui.colored_label(Color32::DARK_RED, l.text("terminal_missing"));
            } else {
                ui.small(p.executable.display().to_string());
            }
        });
        ui.separator();
        if ui.button(l.text("terminal_folder")).clicked()
            && let Some(folder) = rfd::FileDialog::new().pick_folder()
        {
            p.folder = folder.canonicalize().unwrap_or(folder);
            self.automatic = false;
            self.error.clear();
        }
        if !p.folder.as_os_str().is_empty() {
            ui.monospace(p.folder.display().to_string());
        }
        ui.colored_label(Color32::DARK_RED, l.text("terminal_warning"));
        if gate.permissions().is_some() {
            ui.checkbox(&mut self.automatic, l.text("terminal_password"));
        } else {
            ui.small(l.text("terminal_manual"));
        }
        let changed = current
            .as_ref()
            .is_none_or(|(saved, auto)| saved != p || *auto != self.automatic);
        let ready =
            changed && !p.folder.as_os_str().is_empty() && !p.executable.as_os_str().is_empty();
        if ui
            .add_enabled(
                ready,
                Button::new(l.text(if current.is_some() {
                    "terminal_save"
                } else {
                    "terminal_enable"
                })),
            )
            .clicked()
        {
            self.error = match gate.set_project(Some(p.clone()), self.automatic) {
                Ok(()) => String::new(),
                Err(e) => e.to_string(),
            };
        }
        if !self.error.is_empty() {
            ui.colored_label(Color32::DARK_RED, &self.error);
        }
    }
}

// Interactive CLIs probe the cursor and device before drawing their prompts.
#[derive(Default)]
struct Replies(Vec<u8>);
impl vt100::Callbacks for Replies {
    fn unhandled_csi(
        &mut self,
        screen: &mut vt100::Screen,
        prefix: Option<u8>,
        _: Option<u8>,
        params: &[&[u16]],
        c: char,
    ) {
        if self.0.len() > MAX_INPUT - 32 {
            return;
        }
        match (
            prefix,
            c,
            params.first().and_then(|p| p.first()).copied().unwrap_or(0),
        ) {
            (None, 'n', 6) => {
                let (y, x) = screen.cursor_position();
                self.0.extend(format!("\x1b[{};{}R", y + 1, x + 1).bytes());
            }
            (None, 'c', 0) => self.0.extend(b"\x1b[?1;2c"),
            (None, 'n', 5) => self.0.extend(b"\x1b[0n"),
            _ => {}
        }
    }
}

pub struct View {
    info: Info,
    input: Option<mpsc::Sender<Input>>,
    parser: vt100::Parser<Replies>,
    focus: bool,
    busy: bool,
    font_size: f32,
    scroll: f32,
}

impl View {
    pub fn new(info: Info, input: Option<mpsc::Sender<Input>>) -> Self {
        Self {
            info,
            input,
            parser: vt100::Parser::new_with_callbacks(
                INITIAL.0.try_into().unwrap(),
                INITIAL.1.try_into().unwrap(),
                1000,
                Replies::default(),
            ),
            focus: true,
            busy: false,
            font_size: 15.,
            scroll: 0.,
        }
    }

    pub fn output(&mut self, data: &[u8]) {
        self.parser.process(data);
        let reply = std::mem::take(&mut self.parser.callbacks_mut().0);
        if !reply.is_empty() && self.input.is_some() {
            self.send(Input::Keys(reply));
        }
    }

    pub fn resize(&mut self, rows: u16, cols: u16) {
        self.parser
            .set_size(rows.try_into().unwrap(), cols.try_into().unwrap());
    }

    fn send(&mut self, event: Input) -> bool {
        let accepted = self
            .input
            .as_ref()
            .is_some_and(|s| s.try_send(event).is_ok());
        if !accepted {
            self.busy = true;
        }
        accepted
    }

    pub fn show(&mut self, ui: &mut Ui, l: Language) {
        let interactive = self.input.is_some();
        ui.horizontal_wrapped(|ui| {
            ui.strong(self.info.agent.name());
            ui.monospace(&self.info.name);
            if ui.button(l.text("terminal_copy")).clicked() {
                ui.ctx().copy_text(self.parser.screen().contents());
                self.focus = true;
            }
            if interactive {
                if ui.button(l.text("terminal_paste")).clicked() {
                    ui.ctx().send_viewport_cmd(ViewportCommand::RequestPaste);
                    self.focus = true;
                }
                for (label, delta) in [("−", -1.), ("+", 1.)] {
                    if ui.button(label).clicked() {
                        self.font_size = (self.font_size + delta).clamp(11., 24.);
                        self.focus = true;
                    }
                }
            } else {
                ui.label(l.text("terminal_preview"));
            }
            if self.parser.screen().scrollback() > 0 && ui.button(l.text("terminal_live")).clicked()
            {
                self.parser.screen_mut().set_scrollback(0);
                self.focus = true;
            }
        });
        let (rect, response) = ui.allocate_exact_size(ui.available_size(), Sense::click());
        let inner = rect.shrink(12.);
        let (rows, cols) = self.parser.screen().size();
        let mut font = FontId::monospace(self.font_size);
        let mut step = ui.fonts_mut(|f| vec2(f.glyph_width(&font, 'M'), f.row_height(&font) + 2.));
        if interactive {
            let size = (
                (inner.height() / step.y) as u16,
                (inner.width() / step.x) as u16,
            );
            let size = (size.0.clamp(6, 120), size.1.clamp(30, 300));
            if size != (rows.get(), cols.get()) && self.send(Input::Resize(size.0, size.1)) {
                self.resize(size.0, size.1);
            }
            if self.focus || response.clicked() {
                response.request_focus();
                self.focus = false;
            }
            ui.memory_mut(|m| {
                m.set_focus_lock_filter(
                    response.id,
                    EventFilter {
                        tab: true,
                        horizontal_arrows: true,
                        vertical_arrows: true,
                        escape: true,
                    },
                )
            });
            if response.has_focus() {
                let bytes = ui.input(|i| keys(&i.events, self.parser.screen(), i.modifiers));
                if !bytes.is_empty() {
                    self.parser.screen_mut().set_scrollback(0);
                    self.busy = bytes.len() > MAX_INPUT || !self.send(Input::Keys(bytes));
                }
            }
        } else {
            let factor = (inner.width() / (step.x * cols.get() as f32))
                .min(inner.height() / (step.y * rows.get() as f32))
                .clamp(0.2, 1.);
            font.size *= factor;
            step *= factor;
        }
        if response.hovered() {
            self.scroll += ui.input(|i| i.smooth_scroll_delta.y) / step.y;
            let lines = self.scroll.trunc() as isize;
            self.scroll -= lines as f32;
            if lines != 0 {
                let offset = self
                    .parser
                    .screen()
                    .scrollback()
                    .saturating_add_signed(lines);
                self.parser.screen_mut().set_scrollback(offset);
            }
        }
        ui.painter().rect_filled(rect, 10, BG);
        if interactive && response.has_focus() {
            ui.painter().rect_stroke(
                rect,
                10,
                Stroke::new(2., Color32::from_rgb(78, 125, 235)),
                StrokeKind::Inside,
            );
        }
        paint(
            &ui.painter_at(inner),
            inner.min,
            self.parser.screen(),
            font,
            step,
        );
        if self.busy {
            let banner = Rect::from_min_size(rect.min, vec2(rect.width(), 30.));
            ui.painter().rect_filled(banner, 6, Color32::DARK_RED);
            ui.painter().text(
                banner.center(),
                Align2::CENTER_CENTER,
                l.text("terminal_busy"),
                FontId::proportional(13.),
                Color32::WHITE,
            );
        }
    }
}

fn keys(events: &[Event], screen: &vt100::Screen, modifiers: Modifiers) -> Vec<u8> {
    let mut out = Vec::new();
    for event in events {
        match event {
            Event::Text(text) | Event::Ime(ImeEvent::Commit(text)) => out.extend(text.as_bytes()),
            Event::Copy if modifiers.ctrl => out.push(3),
            Event::Cut if modifiers.ctrl => out.push(24),
            Event::Paste(text) => {
                if screen.bracketed_paste() {
                    out.extend(b"\x1b[200~");
                }
                for c in text.chars() {
                    if !c.is_control() || matches!(c, '\n' | '\t') {
                        out.extend(c.encode_utf8(&mut [0; 4]).as_bytes());
                    }
                }
                if screen.bracketed_paste() {
                    out.extend(b"\x1b[201~");
                }
            }
            Event::Key {
                key,
                pressed: true,
                modifiers: m,
                ..
            } => {
                if m.ctrl && (Key::A as u8..=Key::Z as u8).contains(&(*key as u8)) {
                    out.push(*key as u8 - Key::A as u8 + 1);
                    continue;
                }
                let sequence = match key {
                    Key::Enter if m.shift || m.alt => "\x1b\r",
                    Key::Enter => "\r",
                    Key::Tab if m.shift => "\x1b[Z",
                    Key::Tab => "\t",
                    Key::Escape => "\x1b",
                    Key::Backspace if m.ctrl => "\x17",
                    Key::Backspace => "\x7f",
                    Key::Delete => "\x1b[3~",
                    Key::PageUp => "\x1b[5~",
                    Key::PageDown => "\x1b[6~",
                    Key::Home => "\x1b[H",
                    Key::End => "\x1b[F",
                    Key::ArrowLeft if m.ctrl || m.alt => "\x1b[1;5D",
                    Key::ArrowRight if m.ctrl || m.alt => "\x1b[1;5C",
                    Key::ArrowUp if screen.application_cursor() => "\x1bOA",
                    Key::ArrowDown if screen.application_cursor() => "\x1bOB",
                    Key::ArrowRight if screen.application_cursor() => "\x1bOC",
                    Key::ArrowLeft if screen.application_cursor() => "\x1bOD",
                    Key::ArrowUp => "\x1b[A",
                    Key::ArrowDown => "\x1b[B",
                    Key::ArrowRight => "\x1b[C",
                    Key::ArrowLeft => "\x1b[D",
                    _ => continue,
                };
                out.extend(sequence.as_bytes());
            }
            _ => {}
        }
    }
    out
}

const BG: Color32 = Color32::from_rgb(15, 23, 38);
const FG: Color32 = Color32::from_rgb(221, 230, 244);

fn color(color: vt100::Color, default: Color32) -> Color32 {
    match color {
        vt100::Color::Default => default,
        vt100::Color::Rgb(r, g, b) => Color32::from_rgb(r, g, b),
        vt100::Color::Idx(i @ 0..=15) => {
            let rgb = [
                0x20293a, 0xf57886, 0x6ddca4, 0xf0c777, 0x729ffa, 0xc799ee, 0x65d4df, 0xc8d4e8,
                0x687891, 0xff99a3, 0x9cf5bc, 0xffde93, 0x98c4ff, 0xdfb3ff, 0x99f2ff, 0xffffff,
            ][i as usize];
            Color32::from_rgb((rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8)
        }
        vt100::Color::Idx(i @ 232..) => Color32::from_gray(8 + (i - 232) * 10),
        vt100::Color::Idx(i) => {
            let channel = |n: u8| [0, 95, 135, 175, 215, 255][(n % 6) as usize];
            Color32::from_rgb(
                channel((i - 16) / 36),
                channel((i - 16) / 6),
                channel(i - 16),
            )
        }
    }
}

fn paint(p: &Painter, origin: Pos2, screen: &vt100::Screen, font: FontId, step: Vec2) {
    let (rows, cols) = screen.size();
    let cursor =
        (!screen.hide_cursor() && screen.scrollback() == 0).then(|| screen.cursor_position());
    for row in 0..rows.get() {
        for col in 0..cols.get() {
            let Some(cell) = screen.cell(row, col) else {
                continue;
            };
            let pos = origin + step * vec2(col as f32, row as f32);
            let rect = Rect::from_min_size(pos, step);
            let mut fg = color(cell.fgcolor(), FG);
            let mut bg = color(cell.bgcolor(), BG);
            if cell.inverse() {
                std::mem::swap(&mut fg, &mut bg);
            }
            if cell.dim() {
                fg = fg.gamma_multiply(0.65);
            }
            if cell.bold() {
                fg = fg.lerp_to_gamma(Color32::WHITE, 0.22);
            }
            if bg != BG {
                p.rect_filled(rect, 0, bg);
            }
            if cell.has_contents() && cell.contents() != " " {
                p.text(
                    rect.left_center(),
                    Align2::LEFT_CENTER,
                    cell.contents(),
                    font.clone(),
                    fg,
                );
            }
            if cell.underline() {
                p.hline(rect.x_range(), rect.bottom(), Stroke::new(1., fg));
            }
            if cursor == Some((row, col)) {
                p.vline(rect.left(), rect.y_range(), Stroke::new(2., FG));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn terminal_renders_split_utf8_and_answers_only_device_queries() {
        let (tx, mut rx) = mpsc::channel(4);
        let mut view = View::new(
            Info {
                name: "Demo".into(),
                agent: Agent::Claude,
            },
            Some(tx),
        );
        view.output(b"\x1b[2J\x1b[3;5H\x1b[32m\xc3");
        view.output(b"\xb1\x1b[6n\x1b[?2004h\x1b]52;c;?\x07");
        let cell = view.parser.screen().cell(2, 4).unwrap();
        assert_eq!(cell.contents(), "ñ");
        assert_eq!(cell.fgcolor(), vt100::Color::Idx(2));
        assert_eq!(rx.try_recv().unwrap(), Input::Keys(b"\x1b[3;6R".to_vec()));
        assert!(rx.try_recv().is_err());
        let paste = keys(
            &[Event::Paste("hola\nmundo".into())],
            view.parser.screen(),
            Modifiers::NONE,
        );
        assert_eq!(paste, b"\x1b[200~hola\nmundo\x1b[201~");
    }

    #[test]
    fn terminal_focus_sends_keys_only_from_viewer() {
        let ctx = Context::default();
        let (tx, mut rx) = mpsc::channel(16);
        let mut view = View::new(
            Info {
                name: "Demo".into(),
                agent: Agent::Codex,
            },
            Some(tx),
        );
        for events in [
            vec![],
            vec![
                Event::Text("¡Hola!".into()),
                Event::Key {
                    key: Key::Enter,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: Modifiers::NONE,
                },
            ],
        ] {
            ctx.run_ui(
                RawInput {
                    events,
                    ..Default::default()
                },
                |ui| {
                    CentralPanel::default().show(ui, |ui| view.show(ui, Language::default()));
                },
            )
            .drop_without_applying_deltas();
        }
        assert!(matches!(rx.try_recv(), Ok(Input::Resize(..))));
        assert_eq!(
            rx.try_recv().unwrap(),
            Input::Keys("¡Hola!\r".as_bytes().to_vec())
        );
        assert!(rx.try_recv().is_err());
    }
}
