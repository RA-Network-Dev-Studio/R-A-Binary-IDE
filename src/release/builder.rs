use std::{
    collections::BTreeMap,
    env, fs,
    io::{BufRead, BufReader},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::mpsc::{self, Receiver, Sender},
    thread,
};

use serde_json::Value;

use super::{IDE_EXE, PORTABLE_EXE, UNINSTALL_EXE};

const TARGETS: [(&str, &str); 4] = [
    ("ra-binary-ide-setup", "ra-binary-ide-setup.exe"),
    ("ra-binary-ide-portable", PORTABLE_EXE),
    ("uninstall", UNINSTALL_EXE),
    ("ra-binary-ide", IDE_EXE),
];

#[derive(Debug)]
pub enum BuildEvent {
    Line(String),
    Artifact { name: String, bytes: u64 },
    Finished(Result<PathBuf, String>),
}

#[derive(Default)]
pub struct ReleaseBuild {
    receiver: Option<Receiver<BuildEvent>>,
}

impl ReleaseBuild {
    pub fn pending(&self) -> bool {
        self.receiver.is_some()
    }
    pub fn start(&mut self, root: PathBuf, output: PathBuf) -> anyhow::Result<()> {
        anyhow::ensure!(!self.pending(), "A release build is already running");
        let (sender, receiver) = mpsc::channel();
        thread::Builder::new()
            .name("ra-release-build".into())
            .spawn(move || {
                let result = build(&root, &output, &sender)
                    .map(|()| output)
                    .map_err(|e| format!("{e:#}"));
                let _ = sender.send(BuildEvent::Finished(result));
            })?;
        self.receiver = Some(receiver);
        Ok(())
    }
    pub fn poll(&mut self) -> Vec<BuildEvent> {
        let mut events = Vec::new();
        let Some(receiver) = self.receiver.as_ref() else {
            return events;
        };
        let mut finished = false;
        for _ in 0..128 {
            match receiver.try_recv() {
                Ok(event) => {
                    finished = matches!(event, BuildEvent::Finished(_));
                    events.push(event);
                    if finished {
                        break;
                    }
                }
                Err(mpsc::TryRecvError::Empty) => break,
                Err(mpsc::TryRecvError::Disconnected) => {
                    events.push(BuildEvent::Finished(Err(
                        "Release build worker disconnected".into(),
                    )));
                    finished = true;
                    break;
                }
            }
        }
        if finished {
            self.receiver = None;
        }
        events
    }
}

fn is_project(root: &Path) -> bool {
    root.join("Cargo.lock").is_file()
        && root.join("src/main.rs").is_file()
        && fs::read_to_string(root.join("Cargo.toml")).is_ok_and(|manifest| {
            TARGETS
                .iter()
                .all(|&(name, _)| manifest.contains(&format!("name = \"{name}\"")))
        })
}

/// Finds a real source checkout from an explicit configuration, the running
/// application's directory, current working directory or its build-time root.
pub fn project_root() -> anyhow::Result<PathBuf> {
    if let Some(configured) = env::var_os("RA_PROJECT_ROOT") {
        let root = PathBuf::from(configured);
        anyhow::ensure!(
            is_project(&root),
            "RA_PROJECT_ROOT does not identify the R&A Binary IDE source checkout"
        );
        return Ok(root.canonicalize()?);
    }
    let mut starts = Vec::new();
    if let Ok(cwd) = env::current_dir() {
        starts.push(cwd);
    }
    if let Ok(executable) = env::current_exe() {
        if let Some(parent) = executable.parent() {
            starts.push(parent.to_owned());
        }
    }
    starts.push(PathBuf::from(env!("CARGO_MANIFEST_DIR")));
    for start in starts {
        if let Some(root) = start.ancestors().find(|root| is_project(root)) {
            return Ok(root.canonicalize()?);
        }
    }
    anyhow::bail!("R&A Binary IDE source checkout not found. Set RA_PROJECT_ROOT to the folder containing Cargo.toml and Cargo.lock.")
}

fn emit(sender: &Sender<BuildEvent>, text: impl Into<String>) {
    let _ = sender.send(BuildEvent::Line(text.into()));
}

fn collect_json(
    line: &str,
    artifacts: &mut BTreeMap<String, PathBuf>,
    sender: &Sender<BuildEvent>,
) {
    let Ok(message) = serde_json::from_str::<Value>(line) else {
        emit(sender, line);
        return;
    };
    match message["reason"].as_str() {
        Some("compiler-artifact") => {
            let target = &message["target"];
            let Some(name) = target["name"].as_str() else {
                return;
            };
            let binary = target["kind"]
                .as_array()
                .is_some_and(|kind| kind.iter().any(|k| k == "bin"));
            if !binary || !TARGETS.iter().any(|&(expected, _)| expected == name) {
                return;
            }
            if let Some(executable) = message["executable"].as_str() {
                artifacts.insert(name.into(), PathBuf::from(executable));
                emit(sender, format!("Built {name}"));
            }
        }
        Some("compiler-message") => {
            if let Some(rendered) = message["message"]["rendered"].as_str() {
                for line in rendered.lines() {
                    emit(sender, line);
                }
            }
        }
        _ => {}
    }
}

fn windows_x64_image(bytes: &[u8]) -> bool {
    if !bytes.starts_with(b"MZ") {
        return false;
    }
    let Some(offset) = bytes.get(0x3c..0x40) else {
        return false;
    };
    let offset = u32::from_le_bytes(offset.try_into().unwrap()) as usize;
    bytes
        .get(offset..offset.saturating_add(26))
        .is_some_and(|header| {
            &header[..4] == b"PE\0\0"
                && u16::from_le_bytes([header[4], header[5]]) == 0x8664
                && u16::from_le_bytes([header[24], header[25]]) == 0x20b
        })
}

fn stage_artifacts(
    root: &Path,
    output: &Path,
    artifacts: &BTreeMap<String, PathBuf>,
    sender: &Sender<BuildEvent>,
) -> anyhow::Result<()> {
    // Read and verify the whole release before replacing any destination file.
    let mut payloads = Vec::new();
    for &(target, name) in &TARGETS {
        let path = artifacts
            .get(target)
            .ok_or_else(|| anyhow::anyhow!("Cargo did not report {name}"))?;
        let bytes = crate::security::read_bounded(path, 128 * 1024 * 1024)?;
        anyhow::ensure!(
            windows_x64_image(&bytes),
            "{name} is not a Windows x64 PE32+ executable"
        );
        payloads.push((name, bytes));
    }
    let readme = crate::security::read_bounded(&root.join("README.md"), 1024 * 1024)?;
    let license = crate::security::read_bounded(&root.join("LICENSE.txt"), 1024 * 1024)?;
    for (name, bytes) in payloads {
        crate::auth::write_local_file(output, name, &bytes)?;
        let _ = sender.send(BuildEvent::Artifact {
            name: name.into(),
            bytes: bytes.len() as u64,
        });
    }
    crate::auth::write_local_file(output, "README.md", &readme)?;
    crate::auth::write_local_file(output, "LICENSE.txt", &license)?;
    Ok(())
}

fn build(root: &Path, output: &Path, sender: &Sender<BuildEvent>) -> anyhow::Result<()> {
    anyhow::ensure!(cfg!(windows), "The release suite is a Windows x64 build");
    anyhow::ensure!(is_project(root), "Invalid project root {}", root.display());
    emit(
        sender,
        format!("cargo build --release --locked --bins ({})", root.display()),
    );
    let cargo = env::var_os("PATH")
        .into_iter()
        .flat_map(|paths| env::split_paths(&paths).collect::<Vec<_>>())
        .filter(|dir| dir.is_absolute())
        .map(|dir| dir.join(if cfg!(windows) { "cargo.exe" } else { "cargo" }))
        .find(|path| path.is_file())
        .ok_or_else(|| anyhow::anyhow!("Cargo executable not found on PATH"))?;
    let mut command = Command::new(cargo);
    command
        .current_dir(root)
        .args([
            "build",
            "--release",
            "--locked",
            "--bins",
            "--message-format=json-render-diagnostics",
        ])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .stdin(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x08000000);
    }
    // If the running IDE is itself the build artifact, a separate target
    // directory avoids the Windows executable sharing violation on relink.
    if let Ok(executable) = env::current_exe() {
        let target = env::var_os("CARGO_TARGET_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(|| root.join("target"));
        let target = if target.is_absolute() {
            target
        } else {
            root.join(target)
        };
        if executable
            .parent()
            .is_some_and(|parent| parent.ends_with("release"))
            && executable
                .canonicalize()
                .ok()
                .zip(target.canonicalize().ok())
                .is_some_and(|(exe, target)| exe.starts_with(target))
        {
            command.env("CARGO_TARGET_DIR", root.join("target/release-suite-build"));
            emit(
                sender,
                "Using isolated release target directory because this executable is running.",
            );
        }
    }
    let mut child = command
        .spawn()
        .map_err(|e| anyhow::anyhow!("Could not launch cargo: {e}"))?;
    let stdout = child.stdout.take().expect("piped stdout");
    let stderr = child.stderr.take().expect("piped stderr");
    let mut artifacts = BTreeMap::new();
    let status = thread::scope(|scope| {
        scope.spawn(|| {
            for line in BufReader::new(stderr).lines() {
                match line {
                    Ok(line) => emit(sender, line),
                    Err(e) => {
                        emit(sender, format!("Cargo stderr: {e}"));
                        break;
                    }
                }
            }
        });
        for line in BufReader::new(stdout).lines() {
            match line {
                Ok(line) => collect_json(&line, &mut artifacts, sender),
                Err(e) => {
                    emit(sender, format!("Cargo stdout: {e}"));
                    break;
                }
            }
        }
        child.wait()
    })?;
    anyhow::ensure!(
        status.success(),
        "cargo build failed with exit status {status}"
    );
    stage_artifacts(root, output, &artifacts, sender)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn artifact_messages_select_only_suite_bins() {
        let (tx, _rx) = mpsc::channel();
        let mut artifacts = BTreeMap::new();
        collect_json(&json!({"reason":"compiler-artifact","target":{"name":"ra-binary-ide","kind":["bin"]},"executable":"target/release/ra-binary-ide.exe"}).to_string(), &mut artifacts, &tx);
        collect_json(&json!({"reason":"compiler-artifact","target":{"name":"ra-binary-ide","kind":["lib"]},"executable":"bad.exe"}).to_string(), &mut artifacts, &tx);
        assert_eq!(
            artifacts["ra-binary-ide"],
            PathBuf::from("target/release/ra-binary-ide.exe")
        );
        assert_eq!(artifacts.len(), 1);
    }

    #[test]
    fn stages_all_binaries_and_setup_sidecars_with_sizes() {
        let root = env::temp_dir().join(format!("ra-suite-stage-test-{}", std::process::id()));
        fs::create_dir_all(&root).unwrap();
        fs::write(root.join("README.md"), "readme").unwrap();
        fs::write(root.join("LICENSE.txt"), "license").unwrap();
        let mut artifacts = BTreeMap::new();
        for (index, &(target, name)) in TARGETS.iter().enumerate() {
            let file = root.join(name);
            let bytes =
                crate::export::pe64::build_windows_pe64_exe(&[0xB8, index as u8, 0, 0, 0, 0xC3])
                    .unwrap();
            fs::write(&file, bytes).unwrap();
            artifacts.insert(target.into(), file);
        }
        let output = root.join("exports/release");
        let (tx, rx) = mpsc::channel();
        stage_artifacts(&root, &output, &artifacts, &tx).unwrap();
        assert_eq!(
            rx.try_iter()
                .filter(|event| matches!(event, BuildEvent::Artifact { bytes, .. } if *bytes > 0))
                .count(),
            4
        );
        for &(target, name) in &TARGETS {
            assert_eq!(
                fs::read(output.join(name)).unwrap(),
                fs::read(&artifacts[target]).unwrap()
            );
        }
        assert!(output.join("README.md").exists() && output.join("LICENSE.txt").exists());
        fs::remove_dir_all(root).unwrap();
    }
}
