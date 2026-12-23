//! The tray is always visible while the window can be dismissed to the background.
use crate::i18n::Language;
use anyhow::Result;
use eframe::egui::Context;
use std::sync::mpsc;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Action {
    Show,
    Quit,
    #[cfg(target_os = "linux")]
    Lost,
}

#[derive(Clone)]
struct Signals {
    sender: mpsc::Sender<Action>,
    ctx: Context,
}
impl Signals {
    fn send(&self, action: Action) {
        if self.sender.send(action).is_ok() {
            self.ctx.request_repaint();
        }
    }
}

pub struct Tray {
    events: mpsc::Receiver<Action>,
    _handle: platform::Handle,
}
impl Tray {
    pub fn new(ctx: &Context, l: Language) -> Result<Self> {
        let (sender, events) = mpsc::channel();
        let signals = Signals {
            sender,
            ctx: ctx.clone(),
        };
        let handle = platform::create(signals, l)?;
        Ok(Self {
            events,
            _handle: handle,
        })
    }
    pub fn next(&self) -> Option<Action> {
        self.events.try_recv().ok()
    }
}

fn pixels() -> Vec<u8> {
    let mut data = Vec::with_capacity(32 * 32 * 4);
    for y in 0..32i32 {
        for x in 0..32i32 {
            let edge = |left: i32, top: i32| {
                let (u, v) = (x - left, y - top);
                (0..15).contains(&u)
                    && (0..12).contains(&v)
                    && (!(2..13).contains(&u) || !(2..10).contains(&v))
            };
            let outside = (x - x.clamp(7, 24)).pow(2) + (y - y.clamp(7, 24)).pow(2) > 49;
            data.extend_from_slice(if outside {
                &[0, 0, 0, 0]
            } else if edge(5, 15) || edge(12, 5) {
                &[255, 255, 255, 255]
            } else {
                &[38, 74, 207, 255]
            });
        }
    }
    data
}

#[cfg(any(windows, target_os = "macos"))]
mod platform {
    use super::*;
    use tray_icon::{
        Icon, TrayIconBuilder,
        menu::{Menu, MenuEvent, MenuItem},
    };
    pub type Handle = tray_icon::TrayIcon;

    pub(super) fn create(signals: Signals, l: Language) -> Result<Handle> {
        let menu = Menu::new();
        let open = MenuItem::new(l.text("tray_show"), true, None);
        let quit = MenuItem::new(l.text("tray_quit"), true, None);
        menu.append(&open)?;
        menu.append(&quit)?;
        let handle = TrayIconBuilder::new()
            .with_menu(Box::new(menu))
            .with_tooltip("NodRelio")
            .with_icon(Icon::from_rgba(pixels(), 32, 32)?)
            .with_menu_on_left_click(true)
            .build()?;
        let show_id = open.id().clone();
        let quit_id = quit.id().clone();
        MenuEvent::set_event_handler(Some(std::sync::Arc::new(move |event| {
            if event.id == show_id {
                signals.send(Action::Show);
            }
            if event.id == quit_id {
                signals.send(Action::Quit);
            }
        })));
        Ok(handle)
    }
}

#[cfg(target_os = "linux")]
mod platform {
    use super::*;
    use ksni::TrayMethods;
    pub struct Item(Signals, Language);
    pub type Handle = ksni::Handle<Item>;
    impl ksni::Tray for Item {
        fn id(&self) -> String {
            "nodrelio".into()
        }
        fn title(&self) -> String {
            "NodRelio".into()
        }
        fn icon_pixmap(&self) -> Vec<ksni::Icon> {
            let mut data = pixels();
            for pixel in data.chunks_exact_mut(4) {
                pixel.rotate_right(1);
            }
            vec![ksni::Icon {
                width: 32,
                height: 32,
                data,
            }]
        }
        fn activate(&mut self, _: i32, _: i32) {
            self.0.send(Action::Show);
        }
        fn watcher_offline(&self, _: ksni::OfflineReason) -> bool {
            self.0.send(Action::Lost);
            false
        }
        fn menu(&self) -> Vec<ksni::MenuItem<Self>> {
            [("tray_show", Action::Show), ("tray_quit", Action::Quit)]
                .into_iter()
                .map(|(key, action)| {
                    ksni::menu::StandardItem {
                        label: self.1.text(key).into(),
                        activate: Box::new(move |item: &mut Self| item.0.send(action)),
                        ..Default::default()
                    }
                    .into()
                })
                .collect()
        }
    }

    pub(super) fn create(signals: Signals, l: Language) -> Result<Handle> {
        // Fail visibly when there is no desktop tray or D-Bus watcher.
        let handle = tokio::task::block_in_place(|| {
            tokio::runtime::Handle::current().block_on(async {
                tokio::time::timeout(std::time::Duration::from_secs(3), Item(signals, l).spawn())
                    .await
            })
        })??;
        Ok(handle)
    }
}
