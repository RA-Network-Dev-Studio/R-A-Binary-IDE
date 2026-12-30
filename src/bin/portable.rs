//! Self-contained portable edition.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    std::env::set_var("RA_PORTABLE_MODE", "1");
    ra_binary_ide::app::run();
}
