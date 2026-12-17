// No console window behind the app in a release build (when it is tried on Windows).
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    psp_connect_lib::run()
}
