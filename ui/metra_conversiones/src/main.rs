// Release builds are a window app on Windows: no console opens beside it.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

//! Metra Conversiones: projects between Metra (`.metra`) and other budget programs. Delphin Express
//! both ways today; S10 and others to come.

mod costos;
mod delphin;
mod fechas;
mod ui;

fn main() {
    // Opened by Metra for one task (`--plugin import|export`), or on its own.
    ui::run(metra_backup::plugin::Task::from_args(std::env::args().skip(1)));
}
