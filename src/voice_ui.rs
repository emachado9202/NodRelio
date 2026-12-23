//! Device selection shared by Settings and the session view.
use crate::{
    audio::{self, Device, Devices},
    i18n::Language,
    voice::Choice,
};
use eframe::egui::{self, Ui};
use std::sync::mpsc;

#[derive(Default)]
pub struct Sound {
    pub choice: Choice,
    devices: Option<Devices>,
    loading: Option<mpsc::Receiver<Devices>>,
}

impl Sound {
    pub fn load(&mut self, storage: Option<&dyn eframe::Storage>) {
        let get = |key| {
            storage
                .and_then(|s| s.get_string(key))
                .filter(|v| !v.is_empty())
        };
        self.choice = Choice {
            input: get("microphone"),
            output: get("speaker"),
        };
    }

    pub fn save(&self, storage: &mut dyn eframe::Storage) {
        for (key, value) in [
            ("microphone", &self.choice.input),
            ("speaker", &self.choice.output),
        ] {
            storage.set_string(key, value.clone().unwrap_or_default());
        }
    }

    /// Look for devices again the next time the list is shown.
    pub fn refresh(&mut self) {
        self.devices = None;
    }

    // Listing devices can take a while, so it never runs on the interface thread.
    fn poll(&mut self, ctx: &egui::Context) {
        if let Some(rx) = &self.loading {
            match rx.try_recv() {
                Ok(found) => self.devices = Some(found),
                Err(mpsc::TryRecvError::Empty) => return,
                Err(_) => self.devices = Some(Devices::default()),
            }
            self.loading = None;
        } else if self.devices.is_none() {
            let (tx, rx) = mpsc::channel();
            let ctx = ctx.clone();
            self.loading = Some(rx);
            std::thread::spawn(move || {
                let _ = tx.send(audio::devices());
                ctx.request_repaint();
            });
        }
    }

    pub fn show(&mut self, ui: &mut Ui, l: Language) {
        self.poll(ui.ctx());
        let empty = Devices::default();
        let found = self.devices.as_ref().unwrap_or(&empty);
        for (key, list, choice) in [
            ("microphone", &found.inputs, &mut self.choice.input),
            ("speaker", &found.outputs, &mut self.choice.output),
        ] {
            select(ui, l, key, list, choice);
        }
        if self.devices.is_none() {
            ui.spinner();
        } else if ui.button(l.text("refresh")).clicked() {
            self.refresh();
        }
    }
}

fn select(
    ui: &mut Ui,
    l: Language,
    key: &'static str,
    list: &[Device],
    choice: &mut Option<String>,
) {
    let name = match choice {
        None => l.text("default_device"),
        Some(id) => list
            .iter()
            .find(|d| d.id == *id)
            .map_or(l.text("missing_device"), |d| &d.name),
    };
    ui.horizontal(|ui| {
        egui::ComboBox::from_id_salt(key)
            .selected_text(name)
            .width(230.)
            .truncate()
            .show_ui(ui, |ui| {
                ui.selectable_value(choice, None, l.text("default_device"));
                for device in list {
                    ui.selectable_value(choice, Some(device.id.clone()), &device.name);
                }
            });
        ui.label(l.text(key));
    });
}
