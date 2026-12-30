//! Self-contained portable edition.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    // Setup can reuse this distributable as the installed desktop executable.
    let installed_name = std::env::current_exe().ok().is_some_and(|path| {
        path.file_name().is_some_and(|name| name.eq_ignore_ascii_case(ra_binary_ide::release::IDE_EXE))
    });
    if !installed_name {
        std::env::set_var("RA_PORTABLE_MODE", "1");
    }
    ra_binary_ide::app::run();
}
