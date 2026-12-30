use super::{
    delete_registry, is_link, is_managed_install, registry_install_location, same_path,
    InstallPaths, IDE_EXE, MANIFEST, PORTABLE_DATA, PORTABLE_EXE, UNINSTALL_EXE,
};
use std::{
    collections::HashSet,
    env, fs, io,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicUsize, Ordering},
        Mutex,
    },
    thread,
    time::{Duration, Instant},
};

#[derive(Clone, Debug, Default)]
pub struct SweepReport {
    pub files_removed: u64,
    pub dirs_removed: u64,
    pub bytes_freed: u64,
    pub registry_cleaned: bool,
    pub elapsed_ms: u128,
    pub failures: u64,
    pub errors: Vec<String>,
}

#[derive(Debug, thiserror::Error)]
#[error("RefusedUnsafeTarget: {0}")]
pub struct RefusedUnsafeTarget(pub PathBuf);

fn key(path: &Path) -> String {
    let value = path.to_string_lossy().replace('\\', "/");
    value
        .strip_prefix("//?/")
        .unwrap_or(&value)
        .trim_end_matches('/')
        .to_lowercase()
}

fn same_or_under(path: &Path, root: &Path) -> bool {
    let path = key(path);
    let root = key(root);
    path == root
        || path
            .strip_prefix(&root)
            .is_some_and(|rest| rest.starts_with('/'))
}

fn path_shape_safe(path: &Path) -> bool {
    if !path.is_absolute()
        || path.parent().and_then(Path::parent).is_none()
        || path.components().any(|component| {
            matches!(
                component,
                std::path::Component::ParentDir | std::path::Component::CurDir
            )
        })
    {
        return false;
    }
    #[cfg(windows)]
    {
        use std::path::{Component, Prefix};
        if !matches!(path.components().next(), Some(Component::Prefix(prefix)) if matches!(prefix.kind(), Prefix::Disk(_) | Prefix::VerbatimDisk(_)))
        {
            return false;
        }
    }
    !path.components().any(|component| match component {
        std::path::Component::Normal(name) => {
            let value = name.to_string_lossy();
            value.ends_with(['.', ' '])
                || value.contains(':')
                || value.chars().any(char::is_control)
        }
        _ => false,
    })
}

fn protected(path: &Path) -> bool {
    for variable in [
        "SystemRoot",
        "WINDIR",
        "ProgramFiles",
        "ProgramFiles(x86)",
        "ProgramW6432",
        "ProgramData",
    ] {
        if let Some(root) = env::var_os(variable).map(PathBuf::from) {
            if same_or_under(path, &root) || same_or_under(&root, path) {
                return true;
            }
        }
    }
    for variable in [
        "USERPROFILE",
        "HOME",
        "LOCALAPPDATA",
        "APPDATA",
        "OneDrive",
        "OneDriveConsumer",
        "OneDriveCommercial",
    ] {
        if let Some(root) = env::var_os(variable).map(PathBuf::from) {
            if same_or_under(&root, path) {
                return true;
            }
            if matches!(
                variable,
                "USERPROFILE" | "HOME" | "OneDrive" | "OneDriveConsumer" | "OneDriveCommercial"
            ) {
                for name in [
                    "Desktop",
                    "Documents",
                    "Downloads",
                    "Pictures",
                    "Music",
                    "Videos",
                ] {
                    if same_or_under(&root.join(name), path) {
                        return true;
                    }
                }
            }
        }
    }
    false
}

/// A target must be a real path in an approved product-specific namespace.
pub(crate) fn safe_path_boundary(path: &Path) -> bool {
    if !path_shape_safe(path) || protected(path) {
        return false;
    }
    // No reparse ancestors are permitted. The leaf may be an ordinary
    // reparse link only when unlinking a descendant of an already approved root.
    if path
        .ancestors()
        .any(|ancestor| fs::symlink_metadata(ancestor).is_ok_and(|metadata| is_link(&metadata)))
    {
        return false;
    }
    if let Ok(canonical) = path.canonicalize() {
        if protected(&canonical) || key(&canonical) != key(path) {
            return false;
        }
    }
    true
}

fn standard_brand(path: &Path) -> bool {
    ["LOCALAPPDATA", "APPDATA"]
        .into_iter()
        .filter_map(env::var_os)
        .map(|root| PathBuf::from(root).join("R&A"))
        .any(|root| key(&root) == key(path))
}

fn standard_shortcut(path: &Path) -> bool {
    if !path
        .file_name()
        .is_some_and(|name| name.eq_ignore_ascii_case(super::SHORTCUT_NAME))
    {
        return false;
    }
    let desktop = env::var_os("USERPROFILE").map(|root| PathBuf::from(root).join("Desktop"));
    let programs = env::var_os("APPDATA")
        .map(|root| PathBuf::from(root).join("Microsoft/Windows/Start Menu/Programs"));
    let parent = path.parent();
    [desktop, programs]
        .into_iter()
        .flatten()
        .any(|root| parent.is_some_and(|directory| key(directory) == key(&root)))
}

fn portable_target(path: &Path) -> bool {
    let Some(parent) = path.parent() else {
        return false;
    };
    let name = path
        .file_name()
        .map(|name| name.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    (name == PORTABLE_DATA.to_lowercase() || name == PORTABLE_EXE)
        && (parent.join(PORTABLE_EXE).is_file()
            || (parent.join(UNINSTALL_EXE).is_file() && parent.join(PORTABLE_DATA).is_dir()))
}

/// Validate a recursive cleanup root without making any changes.
pub fn is_safe_purge_target(path: &Path) -> Result<(), RefusedUnsafeTarget> {
    if !safe_path_boundary(path) {
        return Err(RefusedUnsafeTarget(path.to_owned()));
    }
    let name = path
        .file_name()
        .map(|name| name.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    let temp_artifact = path
        .parent()
        .is_some_and(|parent| key(parent) == key(&env::temp_dir()))
        && (name.starts_with("ra-binary-ide") || name.starts_with("ra-9c-"))
        && !path.join("Cargo.toml").is_file();
    let standard = path.parent().is_some_and(standard_brand)
        && matches!(
            name.as_str(),
            "binaryide" | "account.session" | "settings.cfg" | "ai_config.cfg" | "exports"
        );
    let marked_install = is_managed_install(path)
        && (path.join(IDE_EXE).is_file() || path.join(UNINSTALL_EXE).is_file());
    if temp_artifact
        || standard
        || standard_shortcut(path)
        || portable_target(path)
        || marked_install
    {
        Ok(())
    } else {
        Err(RefusedUnsafeTarget(path.to_owned()))
    }
}

fn descendant_safe(path: &Path, roots: &[PathBuf]) -> bool {
    if !path_shape_safe(path) || protected(path) {
        return false;
    }
    let Some(root) = roots.iter().find(|root| same_or_under(path, root)) else {
        return false;
    };
    if key(path) == key(root) {
        return safe_path_boundary(root);
    }
    // Only the leaf can be a link. Never dereference it.
    let Some(parent) = path.parent() else {
        return false;
    };
    if !safe_path_boundary(parent) {
        return false;
    }
    parent
        .canonicalize()
        .ok()
        .is_some_and(|actual| same_or_under(&actual, root))
}

#[derive(Clone, Debug)]
pub struct SweepPlan {
    roots: Vec<PathBuf>,
    empty_dirs: Vec<PathBuf>,
    running_exe: Option<PathBuf>,
    clean_registry: bool,
    known_shortcuts: Vec<PathBuf>,
    pub self_delete: bool,
}

impl SweepPlan {
    pub fn installed(paths: &InstallPaths, executable: &Path) -> Self {
        let mut roots = Vec::new();
        let mut empty_dirs = Vec::new();
        // Respect the boundary of the product's own directories. A parent
        // junction must not turn an R&A path into a sweep of another tree.
        for root in [&paths.local_root, &paths.roaming_root] {
            if fs::symlink_metadata(root).is_ok_and(|meta| is_link(&meta)) {
                continue;
            }
            roots.push(root.join("BinaryIDE"));
            empty_dirs.push(root.clone());
            for name in [
                "account.session",
                "settings.cfg",
                "ai_config.cfg",
                "exports",
            ] {
                roots.push(root.join(name));
            }
        }
        if let Some(directory) = registry_install_location() {
            roots.push(directory);
        }
        if let Some(parent) = executable
            .parent()
            .filter(|parent| is_managed_install(parent))
        {
            roots.push(parent.to_owned());
        }
        roots.extend(paths.shortcuts());
        roots.extend(temp_artifacts(&paths.temp));
        let self_delete = executable
            .file_name()
            .is_some_and(|n| n.eq_ignore_ascii_case(UNINSTALL_EXE))
            && roots.iter().any(|root| {
                executable
                    .parent()
                    .is_some_and(|parent| same_path(parent, root))
            });
        if self_delete {
            // R&A brand folders are removed only when empty, never recursively.
            empty_dirs.retain(|dir| !executable.starts_with(dir));
        }
        Self {
            roots: unique_roots(roots),
            empty_dirs,
            running_exe: Some(executable.to_owned()),
            clean_registry: true,
            known_shortcuts: InstallPaths::current()
                .ok()
                .map(|actual| actual.shortcuts().into_iter().collect())
                .unwrap_or_default(),
            self_delete,
        }
    }

    pub fn portable(executable: &Path) -> anyhow::Result<Self> {
        let directory = executable
            .parent()
            .filter(|p| p.is_absolute())
            .ok_or_else(|| anyhow::anyhow!("Missing portable directory"))?;
        anyhow::ensure!(
            directory.join(PORTABLE_EXE).is_file() || directory.join(PORTABLE_DATA).exists(),
            "No portable installation beside this uninstaller"
        );
        let self_delete = !directory.join(IDE_EXE).is_file()
            && !directory.join("ra-binary-ide-setup.exe").is_file();
        Ok(Self {
            roots: vec![directory.join(PORTABLE_DATA), directory.join(PORTABLE_EXE)],
            empty_dirs: vec![],
            running_exe: Some(executable.to_owned()),
            clean_registry: false,
            known_shortcuts: Vec::new(),
            self_delete,
        })
    }

    /// For isolated product artifact cleanup, validate the entire plan before
    /// retaining any target. No registry side effects are allowed here.
    pub fn checked_targets(roots: Vec<PathBuf>) -> Result<Self, RefusedUnsafeTarget> {
        for root in &roots {
            is_safe_purge_target(root)?;
        }
        Ok(Self {
            roots: unique_roots(roots),
            empty_dirs: vec![],
            running_exe: None,
            clean_registry: false,
            known_shortcuts: vec![],
            self_delete: false,
        })
    }

    fn validate(&self) -> Result<(), RefusedUnsafeTarget> {
        for root in &self.roots {
            if self
                .known_shortcuts
                .iter()
                .any(|shortcut| key(shortcut) == key(root))
                && root
                    .file_name()
                    .is_some_and(|name| name.eq_ignore_ascii_case(super::SHORTCUT_NAME))
                && safe_path_boundary(root)
            {
                continue;
            }
            is_safe_purge_target(root)?;
        }
        for root in &self.empty_dirs {
            if !standard_brand(root) || !safe_path_boundary(root) {
                return Err(RefusedUnsafeTarget(root.clone()));
            }
        }
        Ok(())
    }

    pub fn targets(&self) -> &[PathBuf] {
        &self.roots
    }
}

fn temp_artifacts(temp: &Path) -> Vec<PathBuf> {
    fs::read_dir(temp)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name().to_string_lossy().to_ascii_lowercase();
            let path = entry.path();
            ((name.starts_with("ra-binary-ide") || name.starts_with("ra-9c-"))
                && !path.join("Cargo.toml").is_file())
            .then_some(path)
        })
        .collect()
}

fn unique_roots(mut paths: Vec<PathBuf>) -> Vec<PathBuf> {
    paths.sort_by_key(|path| path.components().count());
    let mut result: Vec<PathBuf> = Vec::new();
    for path in paths {
        if path.is_absolute()
            && !result
                .iter()
                .any(|parent| path.starts_with(parent) || path == *parent)
        {
            result.push(path);
        }
    }
    result
}

fn parallel<T: Sync>(items: &[T], work: impl Fn(&T) + Sync) {
    if items.is_empty() {
        return;
    }
    let workers = thread::available_parallelism()
        .map_or(4, |n| n.get())
        .clamp(2, 32)
        .min(items.len());
    let next = AtomicUsize::new(0);
    thread::scope(|scope| {
        for _ in 0..workers {
            let work = &work;
            let next = &next;
            scope.spawn(move || loop {
                let Some(item) = items.get(next.fetch_add(1, Ordering::Relaxed)) else {
                    break;
                };
                work(item);
            });
        }
    });
}

struct Metrics<'a, F> {
    report: Mutex<SweepReport>,
    last_update: Mutex<Instant>,
    start: Instant,
    progress: &'a F,
}
impl<F: Fn(&SweepReport) + Sync> Metrics<'_, F> {
    fn update(&self, apply: impl FnOnce(&mut SweepReport)) {
        let mut report = self.report.lock().unwrap();
        apply(&mut report);
        report.elapsed_ms = self.start.elapsed().as_millis();
        let mut last = self.last_update.lock().unwrap();
        if last.elapsed() >= Duration::from_millis(75) {
            (self.progress)(&report);
            *last = Instant::now();
        }
    }
    fn failure(&self, path: &Path, error: io::Error) {
        if error.kind() != io::ErrorKind::NotFound {
            self.update(|r| {
                r.failures += 1;
                if r.errors.len() < 40 {
                    r.errors.push(format!("{}: {error}", path.display()));
                }
            });
        }
    }
}

fn retry_remove(mut remove: impl FnMut() -> io::Result<()>) -> io::Result<()> {
    for attempt in 0..12 {
        match remove() {
            Ok(()) => return Ok(()),
            Err(e) if attempt < 11 && matches!(e.raw_os_error(), Some(5 | 32 | 33)) => {
                thread::sleep(Duration::from_millis(100))
            }
            Err(e) => return Err(e),
        }
    }
    Ok(())
}

pub fn sweep(plan: &SweepPlan, progress: impl Fn(&SweepReport) + Sync) -> SweepReport {
    let start = Instant::now();
    if let Err(error) = plan.validate() {
        let report = SweepReport {
            failures: 1,
            errors: vec![error.to_string()],
            ..Default::default()
        };
        progress(&report);
        return report;
    }
    let metrics = Metrics {
        report: Mutex::new(SweepReport::default()),
        last_update: Mutex::new(start),
        start,
        progress: &progress,
    };
    let managed_roots: Vec<_> = plan
        .roots
        .iter()
        .filter(|path| is_managed_install(path))
        .cloned()
        .collect();
    let markers: Vec<_> = managed_roots
        .iter()
        .map(|root| root.join(MANIFEST))
        .collect();
    let mut level = plan.roots.clone();
    let mut directory_levels = Vec::new();
    let mut seen = HashSet::new();
    while !level.is_empty() {
        level.retain(|path| seen.insert(path.clone()));
        let next = Mutex::new(Vec::new());
        let dirs = Mutex::new(Vec::new());
        parallel(&level, |path| {
            if !descendant_safe(path, &plan.roots) {
                metrics.failure(
                    path,
                    io::Error::new(io::ErrorKind::PermissionDenied, "RefusedUnsafeTarget"),
                );
                return;
            }
            if markers.contains(path) {
                return;
            }
            if plan
                .running_exe
                .as_ref()
                .is_some_and(|exe| path == exe || same_path(path, exe))
            {
                return;
            }
            let metadata = match fs::symlink_metadata(path) {
                Ok(metadata) => metadata,
                Err(error) => {
                    metrics.failure(path, error);
                    return;
                }
            };
            if metadata.is_dir() && !is_link(&metadata) {
                // Never follow directory junctions, symlinks, or reparse points.
                match fs::read_dir(path) {
                    Ok(entries) => {
                        let mut children = next.lock().unwrap();
                        for entry in entries {
                            match entry {
                                Ok(entry) => children.push(entry.path()),
                                Err(e) => metrics.failure(path, e),
                            }
                        }
                        dirs.lock().unwrap().push(path.clone());
                    }
                    Err(e) => metrics.failure(path, e),
                }
            } else {
                let size = if is_link(&metadata) {
                    0
                } else {
                    metadata.len()
                };
                #[cfg(windows)]
                let directory_link = {
                    use std::os::windows::fs::MetadataExt;
                    metadata.file_attributes() & 0x10 != 0
                };
                #[cfg(not(windows))]
                let directory_link = metadata.is_dir();
                #[cfg(windows)]
                if !is_link(&metadata) && metadata.permissions().readonly() {
                    let mut permissions = metadata.permissions();
                    permissions.set_readonly(false);
                    if let Err(error) = fs::set_permissions(path, permissions) {
                        metrics.failure(path, error);
                        return;
                    }
                }
                let result = retry_remove(|| {
                    if !descendant_safe(path, &plan.roots) {
                        return Err(io::Error::new(
                            io::ErrorKind::PermissionDenied,
                            "RefusedUnsafeTarget",
                        ));
                    }
                    if directory_link {
                        fs::remove_dir(path)
                    } else {
                        fs::remove_file(path)
                    }
                });
                match result {
                    Ok(()) => metrics.update(|r| {
                        if directory_link {
                            r.dirs_removed += 1
                        } else {
                            r.files_removed += 1;
                            r.bytes_freed += size;
                        }
                    }),
                    Err(e) => metrics.failure(path, e),
                }
            }
        });
        directory_levels.push(dirs.into_inner().unwrap());
        level = next.into_inner().unwrap();
    }
    for dirs in directory_levels.into_iter().rev() {
        parallel(&dirs, |path| {
            if managed_roots.contains(path) {
                return;
            }
            if plan
                .running_exe
                .as_ref()
                .is_some_and(|exe| exe.starts_with(path))
            {
                return;
            }
            match retry_remove(|| {
                if !descendant_safe(path, &plan.roots) {
                    return Err(io::Error::new(
                        io::ErrorKind::PermissionDenied,
                        "RefusedUnsafeTarget",
                    ));
                }
                fs::remove_dir(path)
            }) {
                Ok(()) => metrics.update(|r| r.dirs_removed += 1),
                Err(e) => metrics.failure(path, e),
            }
        });
    }
    if plan.clean_registry && metrics.report.lock().unwrap().failures == 0 {
        match delete_registry() {
            Ok(cleaned) => metrics.update(|r| r.registry_cleaned = cleaned),
            Err(error) => metrics.update(|r| {
                r.failures += 1;
                r.errors.push(error.to_string());
            }),
        }
    }
    if metrics.report.lock().unwrap().failures == 0 {
        for root in &managed_roots {
            let marker = root.join(MANIFEST);
            let size = fs::symlink_metadata(&marker).map_or(0, |metadata| metadata.len());
            match retry_remove(|| {
                if !descendant_safe(&marker, &plan.roots) {
                    return Err(io::Error::new(
                        io::ErrorKind::PermissionDenied,
                        "RefusedUnsafeTarget",
                    ));
                }
                fs::remove_file(&marker)
            }) {
                Ok(()) => metrics.update(|report| {
                    report.files_removed += 1;
                    report.bytes_freed += size;
                }),
                Err(error) => {
                    metrics.failure(&marker, error);
                    continue;
                }
            }
            if !plan
                .running_exe
                .as_ref()
                .is_some_and(|exe| exe.starts_with(root))
            {
                match retry_remove(|| {
                    if !descendant_safe(root, &plan.roots) {
                        return Err(io::Error::new(
                            io::ErrorKind::PermissionDenied,
                            "RefusedUnsafeTarget",
                        ));
                    }
                    fs::remove_dir(root)
                }) {
                    Ok(()) => metrics.update(|report| report.dirs_removed += 1),
                    Err(error) => metrics.failure(root, error),
                }
            }
        }
    }
    for path in &plan.empty_dirs {
        if standard_brand(path)
            && safe_path_boundary(path)
            && fs::symlink_metadata(path).is_ok_and(|m| m.is_dir() && !is_link(&m))
            && fs::read_dir(path).is_ok_and(|mut entries| entries.next().is_none())
        {
            match fs::remove_dir(path) {
                Ok(()) => metrics.update(|r| r.dirs_removed += 1),
                Err(e) => metrics.failure(path, e),
            }
        }
    }
    let mut report = metrics.report.into_inner().unwrap();
    report.elapsed_ms = start.elapsed().as_millis();
    progress(&report);
    report
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn parallel_sweep_removes_nested_files_and_reports_exact_metrics() {
        let root = std::env::temp_dir().join(format!("ra-release-sweep-{}", std::process::id()));
        let first = std::env::temp_dir().join(format!(
            "ra-binary-ide-sweep-{}-install",
            std::process::id()
        ));
        let second = std::env::temp_dir().join(format!("ra-9c-sweep-{}-cache", std::process::id()));
        fs::create_dir_all(first.join("nested/deep")).unwrap();
        fs::create_dir_all(&second).unwrap();
        fs::write(first.join("one"), [1u8; 10]).unwrap();
        fs::write(first.join("nested/deep/two"), [2u8; 20]).unwrap();
        fs::write(second.join("three"), [3u8; 30]).unwrap();
        fs::create_dir_all(&root).unwrap();
        let untouched = root.join("unrelated");
        fs::write(&untouched, b"keep").unwrap();
        let plan = SweepPlan {
            roots: vec![first.clone(), second.clone()],
            empty_dirs: vec![],
            running_exe: None,
            clean_registry: false,
            known_shortcuts: Vec::new(),
            self_delete: false,
        };
        let report = sweep(&plan, |_| {});
        assert_eq!(report.files_removed, 3);
        assert_eq!(report.bytes_freed, 60);
        assert_eq!(report.dirs_removed, 4);
        assert_eq!(report.failures, 0);
        assert!(!first.exists() && !second.exists());
        assert_eq!(fs::read(&untouched).unwrap(), b"keep");
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn temp_discovery_selects_only_matching_artifacts_and_preserves_source() {
        let root =
            std::env::temp_dir().join(format!("ra-release-discovery-{}", std::process::id()));
        fs::create_dir_all(root.join("ra-binary-ide-source")).unwrap();
        fs::write(root.join("ra-binary-ide-source/Cargo.toml"), b"source").unwrap();
        fs::write(root.join("ra-binary-ide-cache.bin"), b"cache").unwrap();
        fs::create_dir_all(root.join("ra-9c-legacy")).unwrap();
        fs::write(root.join("ra-unrelated.txt"), b"keep").unwrap();
        let targets = temp_artifacts(&root);
        assert_eq!(targets.len(), 2);
        assert!(targets.iter().all(|target| target.starts_with(&root)));
        assert!(root.join("ra-binary-ide-source/Cargo.toml").is_file());
        assert!(root.join("ra-unrelated.txt").is_file());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn portable_sweep_does_not_touch_other_files_or_registry() {
        let root =
            std::env::temp_dir().join(format!("ra-release-portable-sweep-{}", std::process::id()));
        fs::create_dir_all(root.join(PORTABLE_DATA)).unwrap();
        fs::write(root.join(PORTABLE_EXE), b"portable").unwrap();
        fs::write(root.join(PORTABLE_DATA).join("settings.cfg"), b"data").unwrap();
        fs::write(root.join(UNINSTALL_EXE), b"running").unwrap();
        fs::write(root.join("unrelated.txt"), b"keep").unwrap();
        let plan = SweepPlan::portable(&root.join(UNINSTALL_EXE)).unwrap();
        let report = sweep(&plan, |_| {});
        assert_eq!(report.files_removed, 2);
        assert!(!report.registry_cleaned);
        assert!(root.join(UNINSTALL_EXE).exists());
        assert!(root.join("unrelated.txt").exists());
        fs::remove_dir_all(root).unwrap();
    }
}
