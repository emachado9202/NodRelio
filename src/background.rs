use crate::{
    i18n::Language,
    tray::{Action, Tray},
};
use anyhow::{Context as _, Result, ensure};
use auto_launch::{AutoLaunch, AutoLaunchBuilder, WindowsEnableMode};
use eframe::egui::{self, Context, ViewportCommand as Cmd};

const FLAG: &str = "--background";

fn login() -> Result<AutoLaunch> {
    let path = std::env::current_exe()?;
    let path = path.to_str().context("Invalid application path")?;
    ensure!(!path.contains(['\r', '\n']), "Invalid application path");
    let mut builder = AutoLaunchBuilder::new();
    builder
        .set_app_name("NodRelio")
        .set_app_path(path)
        .set_args(&[FLAG])
        .set_windows_enable_mode(WindowsEnableMode::CurrentUser);
    #[cfg(target_os = "macos")]
    builder.set_bundle_identifiers(&["io.github.emachado9202.nodrelio"]);
    Ok(builder.build()?)
}

#[derive(Default)]
pub struct Background {
    tray: Option<Tray>,
    pub hidden: bool,
    pub quitting: bool,
    installed: bool,
    error: String,
}

impl Background {
    pub fn new(cc: &eframe::CreationContext<'_>, l: Language) -> Self {
        let mut state = Self::default();
        match login().and_then(|a| Ok(a.is_enabled()?)) {
            Ok(value) => state.installed = value,
            Err(e) => state.error = e.to_string(),
        }
        let saved = cc.storage.and_then(|s| s.get_string("tray")).as_deref() == Some("on");
        if state.installed || saved {
            match Tray::new(&cc.egui_ctx, l) {
                Ok(icon) => {
                    state.tray = Some(icon);
                    if state.installed && std::env::args_os().any(|v| v == FLAG) {
                        state.hide(&cc.egui_ctx);
                    }
                }
                Err(e) => state.error = format!("{} {e}", l.text("tray_failed")),
            }
        }
        state
    }
    pub fn enabled(&self) -> bool {
        self.tray.is_some()
    }
    pub fn error(&self) -> &str {
        &self.error
    }

    pub fn show(&mut self, ctx: &Context) {
        self.hidden = false;
        for command in [
            Cmd::Visible(true),
            Cmd::Minimized(false),
            Cmd::Focus,
            Cmd::RequestUserAttention(egui::UserAttentionType::Informational),
        ] {
            ctx.send_viewport_cmd(command);
        }
        ctx.request_repaint();
    }

    pub fn hide(&mut self, ctx: &Context) {
        if self.enabled() && !self.quitting {
            self.hidden = true;
            ctx.send_viewport_cmd(Cmd::Visible(false));
        }
    }

    pub fn poll(&mut self, ctx: &Context, _l: Language) {
        while let Some(event) = self.tray.as_ref().and_then(Tray::next) {
            match event {
                Action::Show => self.show(ctx),
                Action::Quit => {
                    self.quitting = true;
                    ctx.send_viewport_cmd(Cmd::Close);
                    return;
                }
                #[cfg(target_os = "linux")]
                Action::Lost => {
                    self.tray = None;
                    self.error = _l.text("tray_failed").into();
                    self.show(ctx);
                }
            }
        }
    }

    fn change(&mut self, ctx: &Context, l: Language, enabled: bool, install: bool) -> Result<()> {
        if enabled && !self.enabled() {
            self.tray = Some(Tray::new(ctx, l)?);
        }
        if install != self.installed {
            let entry = login()?;
            if install {
                #[cfg(target_os = "macos")]
                ensure!(
                    !entry.get_app_path().contains("/AppTranslocation/"),
                    "Move NodRelio to Applications and open it again."
                );
                entry.enable()?;
            } else {
                entry.disable()?;
            }
            self.installed = entry.is_enabled()?;
            ensure!(self.installed == install, "Could not update login settings");
        }
        if !enabled {
            self.tray = None;
        }
        Ok(())
    }

    pub fn settings(&mut self, ui: &mut egui::Ui, l: Language) {
        ui.strong(l.text("background"));
        let mut tray = self.enabled();
        let mut installed = self.installed;
        let toggle = ui.checkbox(&mut tray, l.text("tray_enable")).changed();
        ui.small(l.text("tray_hint"));
        ui.add_space(5.);
        let startup = ui.checkbox(&mut installed, l.text("login")).changed();
        ui.small(l.text("login_hint"));
        if toggle || startup {
            if toggle && !tray {
                installed = false;
            }
            if startup && installed {
                tray = true;
            }
            self.error = match self.change(ui.ctx(), l, tray, installed) {
                Ok(()) => String::new(),
                Err(err) => format!("{} {err}", l.text("background_error")),
            };
        }
        if !self.error.is_empty() {
            ui.colored_label(egui::Color32::DARK_RED, &self.error);
        }
    }
}

// Run only in an isolated temporary profile. No system services are started by this test.
#[cfg(all(test, any(target_os = "macos", target_os = "linux")))]
#[test]
fn login_registration_roundtrip() -> Result<()> {
    let marker = "NODRELIO_TEST_PROFILE";
    if let Some(root) = std::env::var_os(marker) {
        ensure!(
            std::env::var_os("HOME").as_ref() == Some(&root),
            "Wrong home directory"
        );
        let root = std::path::PathBuf::from(root);
        ensure!(
            root.join("isolated.profile").is_file(),
            "Missing test marker"
        );
        let entry = login()?;
        assert!(!entry.is_enabled()?);
        entry.enable()?;
        #[cfg(target_os = "macos")]
        let file = root.join("Library/LaunchAgents/NodRelio.plist");
        #[cfg(target_os = "linux")]
        let file = root.join(".config/autostart/NodRelio.desktop");
        assert!(entry.is_enabled()?);
        assert!(std::fs::read_to_string(&file)?.contains(FLAG));
        entry.disable()?;
        assert!(!entry.is_enabled()?);
        assert!(!file.exists());
    } else {
        let temp = tempfile::tempdir()?;
        std::fs::create_dir(temp.path().join("Library"))?;
        std::fs::write(temp.path().join("isolated.profile"), "")?;
        let result = std::process::Command::new(std::env::current_exe()?)
            .args(["--exact", "background::login_registration_roundtrip"])
            .env(marker, temp.path())
            .env("HOME", temp.path())
            .env("XDG_CONFIG_HOME", temp.path().join(".config"))
            .output()?;
        ensure!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stdout)
        );
    }
    Ok(())
}
