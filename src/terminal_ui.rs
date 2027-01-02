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
            (None, 't', 18) => {
                let (rows, cols) = screen.size();
                self.0.extend(format!("\x1b[8;{rows};{cols}t").bytes());
            }
            (None, 'n', 5) => self.0.extend(b"\x1b[0n"),
            _ => {}
        }
    }

    fn unhandled_osc(&mut self, _: &mut vt100::Screen, params: &[&[u8]]) {
        // Only report our fixed palette, never host data or the clipboard.
        if self.0.len() > MAX_INPUT - 32 {
            return;
        }
        let (tag, color) = match params {
            [b"10", b"?"] => (10, FG),
            [b"11", b"?"] => (11, BG),
            _ => return,
        };
        self.0.extend(
            format!(
                "\x1b]{tag};rgb:{:04x}/{:04x}/{:04x}\x1b\\",
                u16::from(color.r()) * 257,
                u16::from(color.g()) * 257,
                u16::from(color.b()) * 257
            )
            .bytes(),
        );
    }
}

type CellPos = (u16, u16);

pub struct View {
    starting: Option<std::time::Instant>,
    selection: Option<(CellPos, CellPos)>,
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
            starting: Some(std::time::Instant::now()),
            selection: None,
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
        if self.starting.is_some() && !self.parser.screen().contents().trim().is_empty() {
            self.starting = None;
        }
        let reply = std::mem::take(&mut self.parser.callbacks_mut().0);
        if !reply.is_empty() && self.input.is_some() {
            self.send(Input::Keys(reply));
        }
    }

    pub fn resize(&mut self, rows: u16, cols: u16) {
        self.selection = None;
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

    pub fn toolbar(&mut self, ui: &mut Ui, l: Language) {
        ui.strong(self.info.agent.name());
        ui.add(Label::new(RichText::new(&self.info.name).monospace()).truncate())
            .on_hover_text(&self.info.name);
        if self.input.is_none() {
            ui.label(l.text("terminal_preview"));
        }
        let copy = if self.selection.is_some() {
            "terminal_selection"
        } else {
            "terminal_copy"
        };
        if ui
            .button(l.text(copy))
            .on_hover_text(l.text("terminal_select_hint"))
            .clicked()
        {
            ui.ctx().copy_text(self.copy_text());
            self.focus = true;
        }
        if self.input.is_some() {
            if ui.button(l.text("terminal_paste")).clicked() {
                ui.ctx().send_viewport_cmd(ViewportCommand::RequestPaste);
                self.focus = true;
            }
            if ui.button("−").clicked() {
                self.zoom(-1.);
            }
            let (rows, cols) = self.parser.screen().size();
            if ui
                .button(format!("{cols} × {rows}"))
                .on_hover_text(l.text("terminal_size"))
                .clicked()
            {
                self.font_size = 15.;
                self.focus = true;
            }
            if ui.button("+").clicked() {
                self.zoom(1.);
            }
        }
        if self.parser.screen().scrollback() > 0 && ui.button(l.text("terminal_live")).clicked() {
            self.live();
            self.focus = true;
        }
    }

    fn zoom(&mut self, delta: f32) {
        self.font_size = (self.font_size + delta).clamp(11., 24.);
        self.focus = true;
    }

    fn live(&mut self) {
        self.selection = None;
        self.parser.screen_mut().set_scrollback(0);
    }

    pub(crate) fn copy_text(&self) -> String {
        let screen = self.parser.screen();
        match self.selection {
            Some(((row, col), (end_row, end_col))) => {
                screen.contents_between(row, col, end_row, end_col + 1)
            }
            None => screen.contents(),
        }
    }

    fn reports_mouse(&self) -> bool {
        let screen = self.parser.screen();
        self.input.is_some()
            && screen.scrollback() == 0
            && screen.mouse_protocol_mode() != vt100::MouseProtocolMode::None
            && screen.mouse_protocol_encoding() == vt100::MouseProtocolEncoding::Sgr
    }

    fn wheel(&mut self, lines: isize, (row, col): CellPos, local: bool) {
        if !local && self.reports_mouse() {
            let button = if lines > 0 { 64 } else { 65 };
            let sequence = format!("\x1b[<{button};{};{}M", col + 1, row + 1);
            self.send(Input::Keys(
                sequence.repeat(lines.unsigned_abs().min(32)).into_bytes(),
            ));
        } else {
            let offset = self
                .parser
                .screen()
                .scrollback()
                .saturating_add_signed(lines);
            self.parser.screen_mut().set_scrollback(offset);
            self.selection = None;
        }
    }

    pub fn show(&mut self, ui: &mut Ui, l: Language) {
        let interactive = self.input.is_some();
        // A stable ID keeps focus when controls such as "Back to live" appear.
        let rect = ui.available_rect_before_wrap();
        ui.advance_cursor_after_rect(rect);
        let response = ui
            .interact(
                rect,
                ui.scope_id().with("project-pty"),
                Sense::click_and_drag(),
            )
            .on_hover_cursor(CursorIcon::Text);
        let inner = rect.shrink(10.);
        let (rows, cols) = self.parser.screen().size();
        let mut font = FontId::monospace(self.font_size);
        let mut step = ui.fonts_mut(|f| vec2(f.glyph_width(&font, 'M'), f.row_height(&font) + 2.));
        if interactive {
            let size = (
                ((inner.height() / step.y) as u16).clamp(6, 120),
                ((inner.width() / step.x) as u16).clamp(30, 300),
            );
            if size != (rows.get(), cols.get()) && self.send(Input::Resize(size.0, size.1)) {
                self.resize(size.0, size.1);
            }
        } else {
            let factor = (inner.width() / (step.x * cols.get() as f32))
                .min(inner.height() / (step.y * rows.get() as f32))
                .clamp(0.2, 1.);
            font.size *= factor;
            step *= factor;
        }
        if self.focus || response.clicked() || response.drag_started() {
            response.request_focus();
            self.focus = false;
        }
        let (rows, cols) = self.parser.screen().size();
        let cell_at = |p: Pos2| {
            let pos = (p - inner.min) / step;
            (
                (pos.y as u16).min(rows.get() - 1),
                (pos.x as u16).min(cols.get() - 1),
            )
        };
        let shift = ui.input(|i| i.modifiers.shift);
        if response.dragged_by(PointerButton::Primary)
            || response.drag_stopped_by(PointerButton::Primary)
        {
            if let Some((start, end)) =
                ui.input(|i| i.pointer.press_origin().zip(i.pointer.interact_pos()))
            {
                let (a, b) = (cell_at(start), cell_at(end));
                self.selection = Some((a.min(b), a.max(b)));
            }
        } else if response.clicked_by(PointerButton::Primary) {
            self.selection = None;
            if !shift
                && self.reports_mouse()
                && let Some(p) = response
                    .interact_pointer_pos()
                    .filter(|p| inner.contains(*p))
            {
                let (row, col) = cell_at(p);
                let pos = format!("{};{}", col + 1, row + 1);
                self.send(Input::Keys(
                    format!("\x1b[<0;{pos}M\x1b[<0;{pos}m").into_bytes(),
                ));
            }
        }
        if response.hovered()
            && let Some(p) = ui.input(|i| i.pointer.hover_pos())
        {
            self.scroll += ui.input(|i| i.smooth_scroll_delta.y) / step.y;
            let lines = self.scroll.trunc() as isize;
            self.scroll -= lines as f32;
            if lines != 0 {
                self.wheel(lines, cell_at(p), shift);
            }
        }
        if response.has_focus() {
            let copy = ui.input(|i| i.events.iter().any(|e| matches!(e, Event::Copy)));
            if copy && (self.selection.is_some() || !interactive || !ui.input(|i| i.modifiers.ctrl))
            {
                ui.ctx().copy_text(self.copy_text());
            } else if interactive {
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
                let bytes = ui.input(|i| keys(&i.events, self.parser.screen(), i.modifiers));
                if !bytes.is_empty() {
                    self.live();
                    self.busy = bytes.len() > MAX_INPUT || !self.send(Input::Keys(bytes));
                }
            }
        }
        ui.painter().rect_filled(rect, 6, BG);
        let painter = ui.painter_at(inner);
        paint(
            &painter,
            inner.min,
            self.parser.screen(),
            font,
            step,
            self.selection,
        );
        if let Some(since) = self.starting {
            let label = if since.elapsed().as_secs() < 6 {
                format!(
                    "{} {}…",
                    l.text("terminal_starting"),
                    self.info.agent.name()
                )
            } else {
                l.text("terminal_waiting").to_owned()
            };
            painter.text(
                inner.left_top(),
                Align2::LEFT_TOP,
                label,
                FontId::monospace(13.),
                FG,
            );
        } else if interactive && !response.has_focus() {
            painter.text(
                inner.right_top(),
                Align2::RIGHT_TOP,
                l.text("terminal_focus"),
                FontId::proportional(13.),
                Color32::LIGHT_BLUE,
            );
        }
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

fn paint(
    p: &Painter,
    origin: Pos2,
    screen: &vt100::Screen,
    font: FontId,
    step: Vec2,
    selection: Option<(CellPos, CellPos)>,
) {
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
            if selection.is_some_and(|(a, b)| (a..=b).contains(&(row, col))) {
                bg = Color32::from_rgb(47, 80, 142);
                fg = Color32::WHITE;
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

    fn viewer() -> (View, mpsc::Receiver<Input>) {
        let (tx, rx) = mpsc::channel(8);
        (
            View::new(
                Info {
                    name: "Demo".into(),
                    agent: Agent::Codex,
                },
                Some(tx),
            ),
            rx,
        )
    }

    #[test]
    fn startup_answers_palette_and_geometry_without_clipboard_or_window_access() {
        let (mut view, mut rx) = viewer();
        view.output(b"\x1b[?2004h\x1b[?u\x1b[c\x1b[6n\x1b]10;");
        view.output(b"?\x1b\\\x1b]11;?\x07\x1b[18t\x1b]52;c;?\x07\x1b]2;title\x07");
        assert_eq!(
            rx.try_recv().unwrap(),
            Input::Keys(b"\x1b[?1;2c\x1b[1;1R".to_vec())
        );
        assert_eq!(
            rx.try_recv().unwrap(),
            Input::Keys(
                b"\x1b]10;rgb:dddd/e6e6/f4f4\x1b\\\x1b]11;rgb:0f0f/1717/2626\x1b\\\x1b[8;28;96t"
                    .to_vec()
            )
        );
        assert!(rx.try_recv().is_err());
        view.output(b"\x1b[?1049h\x1b[?25l\x1b[1;1H\x1b[J");
        assert!(view.starting.is_some());
        view.output(b"Welcome to Codex");
        assert!(view.starting.is_none());
        view.selection = Some(((0, 11), (0, 15)));
        assert_eq!(view.copy_text(), "Codex");
        view.resize(24, 80);
        assert!(view.selection.is_none());
    }

    #[test]
    fn wheel_events_follow_the_program_mouse_mode_and_shift_stays_local() {
        let (mut view, mut rx) = viewer();
        view.wheel(1, (4, 6), false);
        assert!(rx.try_recv().is_err());
        view.output(b"\x1b[?1003h\x1b[?1006h");
        view.wheel(-2, (4, 6), false);
        assert_eq!(
            rx.try_recv().unwrap(),
            Input::Keys(b"\x1b[<65;7;5M\x1b[<65;7;5M".to_vec())
        );
        view.wheel(2, (4, 6), true);
        assert!(rx.try_recv().is_err());
        view.output(b"\x1b[?1006l");
        view.wheel(1, (4, 6), false);
        assert!(rx.try_recv().is_err());
    }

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
