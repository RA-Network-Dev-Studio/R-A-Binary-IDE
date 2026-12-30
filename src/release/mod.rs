pub mod builder;
pub mod sweeper;
#[cfg(not(test))]
pub mod uninstall_ui;

use serde::{Deserialize, Serialize};
use std::{
    env,
    ffi::OsStr,
    fs, io,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

pub const APP_NAME: &str = "R&A Binary IDE";
pub const IDE_EXE: &str = "ra-binary-ide.exe";
pub const PORTABLE_EXE: &str = "ra-binary-ide-portable.exe";
pub const UNINSTALL_EXE: &str = "uninstall.exe";
pub const PORTABLE_DATA: &str = "RA-Portable-Data";
pub const SHORTCUT_NAME: &str = "R&A Binary IDE.lnk";
pub const REGISTRY_KEY: &str =
    r"HKCU\Software\Microsoft\Windows\CurrentVersion\Uninstall\RABinaryIDE";
pub const MANIFEST: &str = "ra-install.json";
pub const LICENSE: &str = include_str!("../../LICENSE.txt");
pub const README: &str = include_str!("../../README.md");

#[derive(Clone, Debug)]
pub struct InstallPaths {
    pub local_root: PathBuf,
    pub roaming_root: PathBuf,
    pub desktop: PathBuf,
    pub programs: PathBuf,
    pub temp: PathBuf,
}

impl InstallPaths {
    pub fn current() -> anyhow::Result<Self> {
        let local = env::var_os("LOCALAPPDATA")
            .filter(|v| !v.is_empty())
            .ok_or_else(|| anyhow::anyhow!("LOCALAPPDATA is unavailable"))?;
        let roaming = env::var_os("APPDATA")
            .filter(|v| !v.is_empty())
            .ok_or_else(|| anyhow::anyhow!("APPDATA is unavailable"))?;
        let user = env::var_os("USERPROFILE")
            .filter(|v| !v.is_empty())
            .ok_or_else(|| anyhow::anyhow!("USERPROFILE is unavailable"))?;
        let roaming = PathBuf::from(roaming);
        let desktop =
            known_folder("DesktopDirectory").unwrap_or_else(|| PathBuf::from(user).join("Desktop"));
        let programs = known_folder("Programs")
            .unwrap_or_else(|| roaming.join("Microsoft/Windows/Start Menu/Programs"));
        Ok(Self {
            local_root: PathBuf::from(local).join("R&A"),
            roaming_root: roaming.join("R&A"),
            desktop,
            programs,
            temp: env::temp_dir(),
        })
    }
    pub fn default_install(&self) -> PathBuf {
        self.local_root.join("BinaryIDE")
    }
    pub fn shortcuts(&self) -> [PathBuf; 2] {
        [
            self.desktop.join(SHORTCUT_NAME),
            self.programs.join(SHORTCUT_NAME),
        ]
    }
}

pub fn portable_mode(executable: &Path, flag: Option<&OsStr>) -> bool {
    flag == Some(OsStr::new("1"))
        || executable
            .file_name()
            .and_then(OsStr::to_str)
            .is_some_and(|n| n.eq_ignore_ascii_case(PORTABLE_EXE))
}

pub fn portable_dir(executable: &Path) -> anyhow::Result<PathBuf> {
    let parent = executable
        .parent()
        .filter(|p| p.is_absolute())
        .ok_or_else(|| anyhow::anyhow!("Portable executable requires an absolute directory"))?;
    let data = parent.join(PORTABLE_DATA);
    if let Ok(metadata) = fs::symlink_metadata(&data) {
        anyhow::ensure!(
            metadata.is_dir() && !is_link(&metadata),
            "Portable data must be a real directory beside the executable"
        );
    }
    Ok(data)
}

pub fn data_directory(
    executable: &Path,
    portable: bool,
    override_dir: Option<PathBuf>,
) -> anyhow::Result<PathBuf> {
    if portable {
        return portable_dir(executable);
    }
    if let Some(dir) = override_dir {
        return Ok(dir);
    }
    if let Some(parent) = executable.parent() {
        if is_managed_install(parent) {
            return Ok(parent.join("exports"));
        }
    }
    Ok(PathBuf::from("exports"))
}

#[derive(Serialize, Deserialize)]
struct InstallManifest {
    product: String,
    version: String,
    directory: PathBuf,
}

pub fn is_managed_install(path: &Path) -> bool {
    let Ok(meta) = fs::symlink_metadata(path) else {
        return false;
    };
    if !meta.is_dir() || is_link(&meta) {
        return false;
    }
    let marker = path.join(MANIFEST);
    if !fs::symlink_metadata(&marker)
        .is_ok_and(|meta| meta.is_file() && !is_link(&meta) && meta.len() <= 8192)
    {
        return false;
    }
    let Ok(bytes) = crate::security::read_bounded(&marker, 8192) else {
        return false;
    };
    if bytes.len() > 8192 {
        return false;
    }
    let Ok(manifest) = serde_json::from_slice::<InstallManifest>(&bytes) else {
        return false;
    };
    manifest.product == APP_NAME && same_path(&manifest.directory, path)
}

fn same_path(a: &Path, b: &Path) -> bool {
    match (a.canonicalize(), b.canonicalize()) {
        (Ok(a), Ok(b)) => a == b,
        _ => a == b,
    }
}

pub(crate) fn is_link(metadata: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        metadata.file_attributes() & 0x400 != 0
    }
    #[cfg(not(windows))]
    {
        metadata.file_type().is_symlink()
    }
}

fn hidden_command(program: impl AsRef<OsStr>) -> Command {
    let mut command = Command::new(program);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x08000000);
    }
    command
}

fn windows_program(name: &str) -> PathBuf {
    PathBuf::from(env::var_os("SystemRoot").unwrap_or_else(|| "C:\\Windows".into()))
        .join("System32")
        .join(name)
}

fn powershell() -> Command {
    hidden_command(windows_program("WindowsPowerShell/v1.0/powershell.exe"))
}

fn known_folder(name: &str) -> Option<PathBuf> {
    #[cfg(windows)]
    {
        let output = powershell().args(["-NoLogo", "-NoProfile", "-NonInteractive", "-Command", "[Console]::OutputEncoding = [Text.UTF8Encoding]::new($false); [Environment]::GetFolderPath($env:RA_KNOWN_FOLDER)"]).env("RA_KNOWN_FOLDER", name).output().ok()?;
        let value = String::from_utf8(output.stdout).ok()?;
        if output.status.success() && !value.trim().is_empty() {
            Some(PathBuf::from(value.trim()))
        } else {
            None
        }
    }
    #[cfg(not(windows))]
    {
        let _ = name;
        None
    }
}

fn require_success(command: &mut Command, action: &str) -> anyhow::Result<()> {
    let output = command.output()?;
    anyhow::ensure!(
        output.status.success(),
        "{action} failed (exit {})",
        output.status.code().unwrap_or(-1)
    );
    Ok(())
}

fn register_install(directory: &Path) -> anyhow::Result<()> {
    #[cfg(windows)]
    {
        let uninstall = format!("\"{}\"", directory.join(UNINSTALL_EXE).display());
        let location = directory.to_string_lossy();
        let icon = directory.join(IDE_EXE).to_string_lossy().into_owned();
        let silent = format!("{uninstall} --silent");
        for (name, value) in [
            ("DisplayName", APP_NAME),
            ("DisplayVersion", env!("CARGO_PKG_VERSION")),
            ("Publisher", "R&A"),
            ("InstallLocation", &location),
            ("DisplayIcon", &icon),
            ("UninstallString", &uninstall),
            ("QuietUninstallString", &silent),
        ] {
            require_success(
                hidden_command(windows_program("reg.exe")).args([
                    "add",
                    REGISTRY_KEY,
                    "/v",
                    name,
                    "/t",
                    "REG_SZ",
                    "/d",
                    value,
                    "/f",
                ]),
                "Register uninstall entry",
            )?;
        }
        for name in ["NoModify", "NoRepair"] {
            require_success(
                hidden_command(windows_program("reg.exe")).args([
                    "add",
                    REGISTRY_KEY,
                    "/v",
                    name,
                    "/t",
                    "REG_DWORD",
                    "/d",
                    "1",
                    "/f",
                ]),
                "Register uninstall entry",
            )?;
        }
        Ok(())
    }
    #[cfg(not(windows))]
    {
        let _ = directory;
        anyhow::bail!("Windows installation is required")
    }
}

pub fn registry_install_location() -> Option<PathBuf> {
    #[cfg(windows)]
    {
        // PowerShell encodes the value as UTF-8 so non-ASCII install paths survive.
        let output = powershell().args(["-NoLogo", "-NoProfile", "-NonInteractive", "-Command", "[Console]::OutputEncoding = [Text.UTF8Encoding]::new($false); (Get-ItemProperty -LiteralPath 'HKCU:\\Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\RABinaryIDE' -ErrorAction SilentlyContinue).InstallLocation"]).output().ok()?;
        let path = PathBuf::from(String::from_utf8(output.stdout).ok()?.trim());
        if output.status.success() && path.is_absolute() && is_managed_install(&path) {
            Some(path)
        } else {
            None
        }
    }
    #[cfg(not(windows))]
    {
        None
    }
}

pub fn delete_registry() -> anyhow::Result<bool> {
    #[cfg(windows)]
    {
        let mut command = hidden_command(windows_program("reg.exe"));
        if command
            .args(["query", REGISTRY_KEY])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()?
            .success()
        {
            require_success(
                hidden_command(windows_program("reg.exe")).args(["delete", REGISTRY_KEY, "/f"]),
                "Remove uninstall registry entry",
            )?;
        }
        Ok(!hidden_command(windows_program("reg.exe"))
            .args(["query", REGISTRY_KEY])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()?
            .success())
    }
    #[cfg(not(windows))]
    {
        Ok(false)
    }
}

fn create_shortcut(path: &Path, directory: &Path) -> anyhow::Result<()> {
    #[cfg(windows)]
    {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let mut command = powershell();
        command.args(["-NoLogo", "-NoProfile", "-NonInteractive", "-Command", "$ErrorActionPreference='Stop'; $w=New-Object -ComObject WScript.Shell; $s=$w.CreateShortcut($env:RA_LINK); $s.TargetPath=$env:RA_TARGET; $s.WorkingDirectory=$env:RA_WORKDIR; $s.Description='R&A Binary IDE'; $s.IconLocation=$env:RA_TARGET; $s.Save()"])
            .env("RA_LINK", path).env("RA_TARGET", directory.join(IDE_EXE)).env("RA_WORKDIR", directory);
        require_success(&mut command, "Create shortcut")
    }
    #[cfg(not(windows))]
    {
        let _ = (path, directory);
        anyhow::bail!("Windows shortcuts are required")
    }
}

#[derive(Clone, Debug)]
pub struct InstallProgress {
    pub completed: u8,
    pub total: u8,
    pub message: String,
}

pub fn validate_install_directory(directory: &Path) -> anyhow::Result<()> {
    anyhow::ensure!(
        sweeper::safe_path_boundary(directory),
        "RefusedUnsafeTarget: use a dedicated R&A installation directory"
    );
    anyhow::ensure!(
        directory.is_absolute() && directory.file_name().is_some(),
        "Choose an absolute dedicated installation directory"
    );
    anyhow::ensure!(
        !directory
            .components()
            .any(|c| matches!(c, std::path::Component::ParentDir)),
        "Installation directory may not contain parent traversal"
    );
    if let Ok(metadata) = fs::symlink_metadata(directory) {
        anyhow::ensure!(
            metadata.is_dir() && !is_link(&metadata),
            "Installation directory must be a real directory"
        );
        anyhow::ensure!(
            is_managed_install(directory) || fs::read_dir(directory)?.next().is_none(),
            "Choose an empty directory or an existing R&A Binary IDE installation"
        );
    }
    Ok(())
}

fn write_payload(
    source: &Path,
    directory: &Path,
    mut progress: impl FnMut(&str),
) -> anyhow::Result<()> {
    validate_install_directory(directory)?;
    anyhow::ensure!(
        !same_path(source, directory),
        "Choose a directory different from the release package"
    );
    // The setup executable can install itself under the IDE and uninstaller
    // names. Adjacent standalone binaries are preferred when available.
    let setup = source.join("ra-binary-ide-setup.exe");
    let own_setup = env::current_exe().ok().filter(|exe| {
        exe.parent().is_some_and(|parent| same_path(parent, source))
    }).unwrap_or(setup);
    let ide = [source.join(IDE_EXE), source.join(PORTABLE_EXE), own_setup.clone()]
        .into_iter().find(|path| path.is_file())
        .ok_or_else(|| anyhow::anyhow!("No IDE installation payload found."))?;
    let uninstall = [source.join(UNINSTALL_EXE), own_setup]
        .into_iter().find(|path| path.is_file())
        .ok_or_else(|| anyhow::anyhow!("No uninstallation payload found."))?;
    fs::create_dir_all(directory)?;
    // Mark the validated dedicated directory first, so interrupted copies can
    // be retried safely without treating the partially installed files as foreign.
    let manifest = InstallManifest {
        product: APP_NAME.into(),
        version: env!("CARGO_PKG_VERSION").into(),
        directory: directory.to_owned(),
    };
    let manifest_bytes = serde_json::to_vec_pretty(&manifest)?;
    crate::auth::write_local_file(directory, MANIFEST, &manifest_bytes)?;
    for (name, payload) in [(IDE_EXE, ide), (UNINSTALL_EXE, uninstall)] {
        let bytes = crate::security::read_bounded(&payload, 128 * 1024 * 1024)?;
        crate::auth::write_local_file(directory, name, &bytes)?;
        progress(name);
    }
    crate::auth::write_local_file(directory, "README.md", README.as_bytes())?;
    crate::auth::write_local_file(directory, "LICENSE.txt", LICENSE.as_bytes())?;
    progress("Documentation");
    Ok(())
}

pub fn install_payload(
    accepted: bool,
    source: &Path,
    directory: &Path,
    paths: &InstallPaths,
    mut progress: impl FnMut(InstallProgress),
) -> anyhow::Result<()> {
    anyhow::ensure!(accepted, "Accept the R&A terms before installing");
    if let Some(existing) = registry_install_location() {
        anyhow::ensure!(
            same_path(&existing, directory),
            "An R&A installation already exists at {}. Use that directory to update it.",
            existing.display()
        );
    }
    let total = 6;
    let mut completed = 0;
    let mut advance = |message: &str| {
        completed += 1;
        progress(InstallProgress {
            completed,
            total,
            message: message.into(),
        });
    };
    write_payload(source, directory, &mut advance)?;
    for shortcut in paths.shortcuts() {
        create_shortcut(&shortcut, directory)?;
        advance("Shortcut");
    }
    register_install(directory)?;
    advance("Registry");
    Ok(())
}

pub fn launch_ide(directory: &Path) -> io::Result<()> {
    Command::new(directory.join(IDE_EXE))
        .current_dir(directory)
        .spawn()
        .map(|_| ())
}

pub fn schedule_self_delete(executable: &Path) -> anyhow::Result<()> {
    #[cfg(windows)]
    {
        anyhow::ensure!(
            same_path(executable, &env::current_exe()?)
                && executable
                    .file_name()
                    .is_some_and(|name| name.eq_ignore_ascii_case(UNINSTALL_EXE))
                && sweeper::safe_path_boundary(executable),
            "RefusedUnsafeTarget: self-delete is restricted to the current uninstaller"
        );
        let parent = executable
            .parent()
            .ok_or_else(|| anyhow::anyhow!("Missing executable parent"))?;
        // Fixed script and literal paths passed as environment values. No cmd
        // expansion or interpolation of paths into shell syntax.
        let bytes = crate::security::read_bounded(executable, 128 * 1024 * 1024)?;
        let hash = crate::project::crypto::sha256(&bytes)
            .iter()
            .map(|byte| format!("{byte:02X}"))
            .collect::<String>();
        powershell().args(["-NoLogo", "-NoProfile", "-NonInteractive", "-Command",
            "$ErrorActionPreference='Stop'; try { Wait-Process -Id ([int]$env:RA_REMOVE_PID) -Timeout 30 -ErrorAction SilentlyContinue; if (Get-Process -Id ([int]$env:RA_REMOVE_PID) -ErrorAction SilentlyContinue) { exit 1 }; $p=$env:RA_REMOVE_EXE; $d=$env:RA_REMOVE_DIR; if ((Split-Path -Leaf $p) -ne 'uninstall.exe') { exit 1 }; $item=Get-Item -LiteralPath $p -Force; for ($a=$item; $null -ne $a; $a=$a.Parent) { if ($a.Attributes -band [IO.FileAttributes]::ReparsePoint) { exit 1 }; if ($a -is [IO.FileInfo]) { $a=$a.Directory; if ($a.Attributes -band [IO.FileAttributes]::ReparsePoint) { exit 1 } } }; $stream=[IO.File]::OpenRead($p); $sha=[Security.Cryptography.SHA256]::Create(); try { $hash=[BitConverter]::ToString($sha.ComputeHash($stream)).Replace('-','') } finally { $stream.Dispose(); $sha.Dispose() }; if ($hash -ne $env:RA_REMOVE_HASH) { exit 1 }; Remove-Item -LiteralPath $p -Force; if ((Test-Path -LiteralPath $d -PathType Container) -and -not (Get-ChildItem -LiteralPath $d -Force | Select-Object -First 1)) { [IO.Directory]::Delete($d,$false) } } catch { exit 1 }"])
            .env("RA_REMOVE_PID", std::process::id().to_string()).env("RA_REMOVE_EXE", executable).env("RA_REMOVE_DIR", parent).env("RA_REMOVE_HASH", hash)
            .stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn()?;
        Ok(())
    }
    #[cfg(not(windows))]
    {
        let _ = executable;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(windows)]
    #[test]
    fn accepts_dedicated_direct_child_of_drive_but_rejects_drive_root() {
        let drive = PathBuf::from(r"D:\");
        let target = drive.join(format!("R&A Binary IDE-test-{}", std::process::id()));
        assert!(validate_install_directory(&target).is_ok());
        assert!(validate_install_directory(&drive).is_err());
        assert!(sweeper::is_safe_purge_target(&target).is_err());
    }

    #[test]
    fn portable_resolution_ignores_normal_override() {
        let root = env::temp_dir().join(format!("ra-release-portable-{}", std::process::id()));
        let exe = root.join(PORTABLE_EXE);
        assert!(portable_mode(&exe, None));
        assert!(portable_mode(&root.join(IDE_EXE), Some(OsStr::new("1"))));
        let data = data_directory(&exe, true, Some(root.join("outside"))).unwrap();
        assert_eq!(data, root.join(PORTABLE_DATA));
        assert!(!data.exists());
    }
    #[test]
    fn validated_payload_can_be_installed_and_retried_in_isolation() {
        let root = env::temp_dir().join(format!("ra-release-payload-{}", std::process::id()));
        let source = root.join("release");
        let target = root.join("installation");
        fs::create_dir_all(&source).unwrap();
        fs::write(source.join(IDE_EXE), b"ide-v1").unwrap();
        fs::write(source.join(UNINSTALL_EXE), b"uninstall").unwrap();
        let mut steps = Vec::new();
        write_payload(&source, &target, |step| steps.push(step.to_owned())).unwrap();
        assert_eq!(steps.len(), 3);
        assert!(is_managed_install(&target));
        assert_eq!(fs::read(target.join(IDE_EXE)).unwrap(), b"ide-v1");
        assert!(target.join("README.md").is_file() && target.join("LICENSE.txt").is_file());
        fs::write(source.join(IDE_EXE), b"ide-v2").unwrap();
        write_payload(&source, &target, |_| {}).unwrap();
        assert_eq!(fs::read(target.join(IDE_EXE)).unwrap(), b"ide-v2");
        fs::remove_file(source.join(IDE_EXE)).unwrap();
        fs::write(source.join(PORTABLE_EXE), b"portable-v3").unwrap();
        write_payload(&source, &target, |_| {}).unwrap();
        assert_eq!(fs::read(target.join(IDE_EXE)).unwrap(), b"portable-v3");
        assert!(!portable_mode(&target.join(IDE_EXE), None));
        fs::remove_file(source.join(PORTABLE_EXE)).unwrap();
        fs::remove_file(source.join(UNINSTALL_EXE)).unwrap();
        fs::write(source.join("ra-binary-ide-setup.exe"), b"standalone-setup").unwrap();
        write_payload(&source, &target, |_| {}).unwrap();
        assert_eq!(fs::read(target.join(IDE_EXE)).unwrap(), b"standalone-setup");
        assert_eq!(fs::read(target.join(UNINSTALL_EXE)).unwrap(), b"standalone-setup");
        fs::remove_dir_all(root).unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn shortcut_creation_writes_only_the_requested_location() {
        let root = env::temp_dir().join(format!("ra-release-link-{}", std::process::id()));
        fs::create_dir_all(&root).unwrap();
        fs::write(root.join(IDE_EXE), b"test").unwrap();
        let link = root.join("test.lnk");
        create_shortcut(&link, &root).unwrap();
        assert!(link.is_file());
        let output = powershell().args(["-NoLogo", "-NoProfile", "-NonInteractive", "-Command", "[Console]::OutputEncoding = [Text.UTF8Encoding]::new($false); (New-Object -ComObject WScript.Shell).CreateShortcut($env:RA_LINK).TargetPath"]).env("RA_LINK", &link).output().unwrap();
        assert!(output.status.success());
        let target = PathBuf::from(String::from_utf8(output.stdout).unwrap().trim());
        assert!(same_path(&target, &root.join(IDE_EXE)));
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn terms_gate_precedes_any_filesystem_changes() {
        let root = env::temp_dir().join(format!("ra-release-terms-{}", std::process::id()));
        let paths = InstallPaths {
            local_root: root.join("local"),
            roaming_root: root.join("roaming"),
            desktop: root.join("desktop"),
            programs: root.join("programs"),
            temp: root.join("temp"),
        };
        let directory = root.join("install");
        assert!(install_payload(false, &root, &directory, &paths, |_| {}).is_err());
        assert!(!directory.exists());
    }
}
