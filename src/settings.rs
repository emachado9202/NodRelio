use crate::{
    access::{Gate, Secret},
    background::Background,
    i18n::{LANGUAGES, Language},
    net::Access,
    permissions::Permissions,
    ui::field,
};
use eframe::egui::{self, Color32, TextEdit, Ui};

#[derive(Default, PartialEq, Copy, Clone)]
enum Tab {
    #[default]
    General,
    Access,
    Project,
    Sound,
    Permissions,
    Updates,
}

#[derive(Default)]
pub struct Settings {
    tab: Tab,
    #[cfg(target_os = "linux")]
    launcher_status: Option<bool>,
    pub updates: crate::update_ui::Updates,
    pub sound: crate::voice_ui::Sound,
    permissions: Permissions,
    project: Option<crate::terminal_ui::Setup>,
    form: Option<Form>,
    feedback: String,
}

#[derive(Default)]
struct Form {
    password: Secret,
    confirmation: Secret,
    access: Access,
}

impl Settings {
    pub fn open_project(&mut self) {
        self.clear();
        self.tab = Tab::Project;
    }

    pub fn clear(&mut self) {
        self.project = None;
        self.form = None;
        self.feedback.clear();
    }

    pub fn show(
        &mut self,
        ui: &mut Ui,
        lang: &mut Language,
        checks: &mut bool,
        background: &mut Background,
        gate: &Gate,
        persistent: bool,
    ) {
        let l = *lang;
        ui.set_width(416.);
        ui.horizontal_wrapped(|ui| {
            for (tab, key) in [
                (Tab::General, "general"),
                (Tab::Access, "access"),
                (Tab::Project, "project"),
                (Tab::Sound, "sound"),
                (Tab::Permissions, "permissions"),
                (Tab::Updates, "updates"),
            ] {
                if ui
                    .selectable_value(&mut self.tab, tab, l.text(key))
                    .changed()
                {
                    self.clear();
                }
            }
        });
        ui.separator();
        egui::ScrollArea::vertical()
            .max_height(385.)
            .auto_shrink([false, true])
            .show(ui, |ui| match self.tab {
                Tab::General => {
                    background.settings(ui, l);
                    #[cfg(target_os = "linux")]
                    {
                        ui.separator();
                        if ui.button(l.text("install_launcher")).clicked() {
                            self.launcher_status = Some(crate::launcher::install().is_ok());
                        }
                        if let Some(ok) = self.launcher_status {
                            ui.small(l.text(if ok { "launcher_ok" } else { "launcher_failed" }));
                        }
                    }
                    ui.separator();
                    ui.checkbox(checks, l.text("auto_check"));
                    ui.small(l.text("auto_hint"));
                    ui.separator();
                    egui::ComboBox::from_label(l.text("language"))
                        .selected_text(LANGUAGES[l.0].1)
                        .show_ui(ui, |ui| {
                            for (i, (_, name, _)) in LANGUAGES.iter().enumerate() {
                                ui.selectable_value(&mut lang.0, i, *name);
                            }
                        });
                }
                Tab::Sound => {
                    ui.strong(l.text("voice_calls"));
                    ui.small(l.text("sound_hint"));
                    ui.add_space(5.);
                    self.sound.show(ui, l);
                }
                Tab::Updates => self.updates.settings(ui, l),
                Tab::Permissions => self.permissions.show(ui, l),
                Tab::Project => {
                    if persistent {
                        self.project
                            .get_or_insert_with(|| crate::terminal_ui::Setup::new(gate))
                            .show(ui, l, gate);
                    } else {
                        ui.label(l.text("terminal_identity"));
                    }
                }
                Tab::Access => self.access(ui, l, gate, persistent),
            });
    }

    fn access(&mut self, ui: &mut Ui, l: Language, gate: &Gate, persistent: bool) {
        let current = gate.permissions();
        ui.horizontal_wrapped(|ui| {
            ui.label(l.text("current_mode"));
            ui.strong(l.text(if current.is_some() {
                "unattended"
            } else {
                "manual"
            }));
        });
        ui.small(l.text("manual_hint"));
        if !persistent {
            ui.label(l.text("identity_required"));
            return;
        }
        if let Some(access) = current {
            ui.horizontal_wrapped(|ui| {
                ui.label(l.text("screen_permission"));
                if access.control {
                    ui.label(l.text("control"));
                }
                if access.files {
                    ui.label(l.text("files"));
                }
            });
            if ui.button(l.text("manual_reset")).clicked() {
                self.clear();
                if let Err(e) = gate.manual() {
                    self.feedback = e.to_string();
                }
                return;
            }
        }
        ui.separator();
        ui.label(l.text("unattended_hint"));
        if let Some(form) = &mut self.form {
            ui.small(l.text("password_rules"));
            field(
                ui,
                TextEdit::singleline(&mut *form.password)
                    .password(true)
                    .char_limit(128)
                    .hint_text(l.text("new_password"))
                    .desired_width(f32::INFINITY),
            );
            field(
                ui,
                TextEdit::singleline(&mut *form.confirmation)
                    .password(true)
                    .char_limit(128)
                    .hint_text(l.text("confirm_password"))
                    .desired_width(f32::INFINITY),
            );
            ui.checkbox(&mut form.access.control, l.text("control"));
            ui.checkbox(&mut form.access.files, l.text("files"));
            let mut save = false;
            let mut cancel = false;
            ui.horizontal(|ui| {
                save = ui.button(l.text("save_unattended")).clicked();
                cancel = ui.button(l.text("cancel")).clicked();
            });
            if save {
                if form.password != form.confirmation {
                    self.feedback = l.text("password_mismatch").into();
                } else {
                    match gate.configure(&form.password, form.access) {
                        Ok(()) => self.clear(),
                        Err(e) => self.feedback = e.to_string(),
                    }
                }
            } else if cancel {
                self.clear();
            }
        } else if ui
            .button(l.text(if current.is_some() {
                "change_password"
            } else {
                "setup_unattended"
            }))
            .clicked()
        {
            self.feedback.clear();
            self.form = Some(Form {
                access: current.unwrap_or_default(),
                ..Default::default()
            });
        }
        if !self.feedback.is_empty() {
            ui.colored_label(Color32::DARK_RED, &self.feedback);
        }
    }
}
