#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    ra_binary_ide::release::uninstall_ui::run();
}
