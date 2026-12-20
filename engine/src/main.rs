//! Monke Tool desktop entry point. The app itself lives in the library so
//! the same code builds the Android cdylib (`android_main` in lib.rs).
//!
//! Release builds use the Windows GUI subsystem so launching the .exe never
//! opens a console window. Debug builds keep stdio so `println!`/panics show.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() -> eframe::Result {
    monke_app::run()
}
