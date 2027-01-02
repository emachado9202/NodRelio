//! A project terminal has its own protocol. Only the host constructs the command.
use crate::{net::Event, wire};
use anyhow::{Context, Result, bail, ensure};
use iroh::{
    EndpointId,
    endpoint::{RecvStream, SendStream},
};
use portable_pty::{CommandBuilder, PtySize, native_pty_system};
use serde::{Deserialize, Serialize};
use std::{
    env,
    io::{Read, Write},
    path::{Path, PathBuf},
    thread,
    time::Duration,
};
use tokio::{sync::mpsc, time::timeout};

pub const ALPN: &[u8] = b"nodrelio/terminal/1";
pub const INITIAL: (u16, u16) = (28, 96);
pub const MAX_INPUT: usize = 16 * 1024;
const MAX_OUTPUT: usize = 32 * 1024;

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Agent {
    #[default]
    Codex,
    Claude,
}

fn search_dirs() -> Vec<PathBuf> {
    let mut paths: Vec<_> = env::split_paths(&env::var_os("PATH").unwrap_or_default())
        .filter(|p| p.is_absolute())
        .collect();
    // A graphical launcher often has a much shorter PATH than a login shell.
    if let Some(home) = env::home_dir() {
        paths.push(home.join(".local/bin"));
        paths.push(home.join(".npm-global/bin"));
    }
    #[cfg(unix)]
    paths.extend([
        PathBuf::from("/opt/homebrew/bin"),
        PathBuf::from("/usr/local/bin"),
    ]);
    paths
}

impl Agent {
    pub fn name(self) -> &'static str {
        match self {
            Self::Codex => "Codex",
            Self::Claude => "Claude Code",
        }
    }

    fn filename(self) -> &'static str {
        match (self, cfg!(windows)) {
            (Self::Codex, true) => "codex.exe",
            (Self::Claude, true) => "claude.exe",
            (Self::Codex, false) => "codex",
            (Self::Claude, false) => "claude",
        }
    }

    fn accepts(self, path: &Path) -> bool {
        if !path.is_absolute()
            || path.file_name() != Some(self.filename().as_ref())
            || !path.is_file()
        {
            return false;
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            path.metadata()
                .is_ok_and(|m| m.permissions().mode() & 0o111 != 0)
        }
        #[cfg(not(unix))]
        true
    }

    pub fn find(self) -> Option<PathBuf> {
        search_dirs()
            .iter()
            .map(|p| p.join(self.filename()))
            .find(|p| self.accepts(p))
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Project {
    pub folder: PathBuf,
    pub agent: Agent,
    pub executable: PathBuf,
}

impl Project {
    pub fn validate(&self) -> Result<()> {
        ensure!(
            self.folder.is_absolute()
                && self.folder.is_dir()
                && self.folder.canonicalize()? == self.folder
                && self.folder.file_name().is_some(),
            "Choose an existing project folder"
        );
        ensure!(
            self.agent.accepts(&self.executable),
            "Choose the installed {} executable ({})",
            self.agent.name(),
            self.agent.filename()
        );
        Ok(())
    }

    fn info(&self) -> Info {
        Info {
            name: self
                .folder
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .chars()
                .filter(|c| !c.is_control())
                .take(100)
                .collect(),
            agent: self.agent,
        }
    }
}

#[derive(Serialize, Deserialize)]
pub struct Info {
    pub name: String,
    pub agent: Agent,
}

#[derive(Debug, PartialEq)]
pub enum Input {
    Keys(Vec<u8>),
    Resize(u16, u16),
}

impl Input {
    fn encode(self) -> Vec<u8> {
        match self {
            Self::Keys(mut data) => {
                data.insert(0, 0);
                data
            }
            Self::Resize(rows, cols) => {
                let [a, b] = rows.to_be_bytes();
                let [c, d] = cols.to_be_bytes();
                vec![1, a, b, c, d]
            }
        }
    }

    fn decode(data: &[u8]) -> Result<Self> {
        match data {
            [0, keys @ ..] if (1..=MAX_INPUT).contains(&keys.len()) => {
                Ok(Self::Keys(keys.to_vec()))
            }
            [1, a, b, c, d] => {
                let rows = u16::from_be_bytes([*a, *b]);
                let cols = u16::from_be_bytes([*c, *d]);
                ensure!(
                    (6..=120).contains(&rows) && (30..=300).contains(&cols),
                    "Invalid terminal size"
                );
                Ok(Self::Resize(rows, cols))
            }
            _ => bail!("Invalid terminal input"),
        }
    }
}

fn size((rows, cols): (u16, u16)) -> PtySize {
    PtySize {
        rows,
        cols,
        pixel_width: 0,
        pixel_height: 0,
    }
}

struct Process(Box<dyn portable_pty::Child + Send + Sync>);
impl Drop for Process {
    fn drop(&mut self) {
        if !matches!(self.0.try_wait(), Ok(Some(_))) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
}

struct Terminal {
    _process: Process,
    input: mpsc::Sender<Input>,
    output: mpsc::Receiver<Vec<u8>>,
}

impl Terminal {
    fn open(project: &Project) -> Result<Self> {
        let pair = native_pty_system().openpty(size(INITIAL))?;
        let mut reader = pair.master.try_clone_reader()?;
        let mut writer = pair.master.take_writer()?;
        let mut cmd = CommandBuilder::new(&project.executable);
        // The interactive updater can leave a newly connected PTY blank for
        // several seconds. Keep the override local to this Codex process.
        if project.agent == Agent::Codex {
            cmd.args(["-c", "check_for_update_on_startup=false"]);
        }
        cmd.cwd(&project.folder);
        cmd.env("PWD", &project.folder);
        cmd.env("TERM", "xterm-256color");
        cmd.env("COLORTERM", "truecolor");
        cmd.env("PATH", env::join_paths(search_dirs())?);
        project.validate()?;
        let process = Process(pair.slave.spawn_command(cmd)?);
        drop(pair.slave);
        let (send, output) = mpsc::channel(8);
        let (input, mut receive) = mpsc::channel(16);
        // Blocking PTY I/O must not hold up QUIC or the disconnect action.
        thread::Builder::new()
            .name("terminal-output".into())
            .spawn(move || {
                let mut buf = [0; MAX_OUTPUT];
                while let Ok(n) = reader.read(&mut buf) {
                    if n == 0 || send.blocking_send(buf[..n].to_vec()).is_err() {
                        break;
                    }
                }
            })?;
        thread::Builder::new()
            .name("terminal-input".into())
            .spawn(move || {
                while let Some(event) = receive.blocking_recv() {
                    let failed = match event {
                        Input::Keys(bytes) => writer
                            .write_all(&bytes)
                            .and_then(|_| writer.flush())
                            .is_err(),
                        Input::Resize(rows, cols) => {
                            pair.master.resize(size((rows, cols))).is_err()
                        }
                    };
                    if failed {
                        break;
                    }
                }
            })?;
        Ok(Self {
            _process: process,
            input,
            output,
        })
    }
}

type Ui = mpsc::Sender<Event>;

// Give the requester time to receive a terminal failure before closing QUIC.
pub async fn unavailable(tx: &mut SendStream) -> Result<()> {
    wire::send(tx, &()).await?;
    tx.finish()?;
    let _ = timeout(Duration::from_secs(2), tx.stopped()).await;
    Ok(())
}

pub async fn host(
    project: Project,
    mut tx: SendStream,
    mut rx: RecvStream,
    ui: &Ui,
    remote: EndpointId,
) -> Result<()> {
    let info = project.info();
    let launch = tokio::task::spawn_blocking(move || Terminal::open(&project)).await?;
    let mut term = match launch {
        Ok(t) => t,
        Err(e) => {
            unavailable(&mut tx).await?;
            return Err(e.context(
                "Could not start the agent. Check the project folder and CLI in Settings.",
            ));
        }
    };
    wire::send(&mut tx, &info).await?;
    ui.send(Event::Terminal {
        remote,
        info,
        input: None,
    })
    .await?;
    let output = async {
        while let Some(data) = term.output.recv().await {
            wire::write(&mut tx, &data).await?;
            ui.send(Event::TerminalOutput(data)).await?;
        }
        Ok(())
    };
    let input = async {
        loop {
            let event = Input::decode(&wire::read(&mut rx, MAX_INPUT + 1).await?)?;
            if let Input::Resize(rows, cols) = event {
                ui.send(Event::TerminalSize(rows, cols)).await?;
            }
            term.input.send(event).await?;
        }
    };
    tokio::select! {
        result = output => result,
        result = input => result,
        _ = term.input.closed() => bail!("Terminal input closed"),
    }
}

pub async fn viewer(
    mut tx: SendStream,
    mut rx: RecvStream,
    ui: &Ui,
    remote: EndpointId,
) -> Result<()> {
    let info = timeout(
        Duration::from_secs(100),
        wire::recv::<Option<Info>>(&mut rx),
    )
    .await??
    .context("The host could not start the agent. Check its project and CLI settings.")?;
    ensure!(
        info.name.chars().count() <= 100 && !info.name.contains(char::is_control),
        "Invalid project name"
    );
    let (input, mut commands) = mpsc::channel::<Input>(64);
    ui.send(Event::Terminal {
        remote,
        info,
        input: Some(input),
    })
    .await?;
    let output = async {
        loop {
            let data = wire::read(&mut rx, MAX_OUTPUT).await?;
            ensure!(!data.is_empty(), "Empty terminal frame");
            ui.send(Event::TerminalOutput(data)).await?;
        }
    };
    let input = async {
        while let Some(event) = commands.recv().await {
            wire::write(&mut tx, &event.encode()).await?;
        }
        Ok(())
    };
    tokio::select! {
        result = output => result,
        result = input => result,
    }
}

#[cfg(all(test, unix))]
pub fn test_project(root: &Path) -> Result<Project> {
    use std::{fs, os::unix::fs::PermissionsExt};
    let root = root.canonicalize()?;
    let folder = root.join("Demo project");
    let executable = root.join("codex");
    fs::create_dir(&folder)?;
    fs::write(
        &executable,
        r#"#!/bin/sh
test -t 0 && test -t 1 || exit 2
echo $$ > agent.pid
echo "ready $(pwd)"
while read -r line; do
    echo "answer=$line size=$(stty size)"
done
"#,
    )?;
    fs::set_permissions(&executable, fs::Permissions::from_mode(0o700))?;
    Ok(Project {
        folder,
        agent: Agent::Codex,
        executable,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_keys_and_bounded_sizes_are_accepted() {
        for invalid in [
            &[][..],
            &[0],
            &[1, 0, 0, 0, 80],
            &[1, 0, 24, 1, 45],
            &[2, 0],
            b"codex /tmp",
        ] {
            assert!(Input::decode(invalid).is_err());
        }
        assert!(Input::decode(&vec![0; MAX_INPUT + 2]).is_err());
        assert_eq!(
            Input::decode(&Input::Resize(24, 80).encode()).unwrap(),
            Input::Resize(24, 80)
        );
    }

    #[cfg(unix)]
    #[test]
    fn project_rejects_changed_folder_and_unexpected_cli() -> Result<()> {
        use std::os::unix::fs::symlink;
        let root = tempfile::tempdir()?;
        let mut p = test_project(root.path())?;
        p.validate()?;
        p.agent = Agent::Claude;
        assert!(p.validate().is_err());
        p.agent = Agent::Codex;
        std::fs::remove_dir(&p.folder)?;
        assert!(p.validate().is_err());
        symlink(root.path(), &p.folder)?;
        assert!(p.validate().is_err());
        Ok(())
    }
}
