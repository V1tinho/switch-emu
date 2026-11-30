//! Launcher gráfico do switch-emu: biblioteca de homebrew/dumps próprios,
//! fontes de homebrew open source (GitHub) e navegação por controle.
//!
//! Este crate de biblioteca guarda a lógica testável; a interface (egui)
//! fica em `main.rs`.

pub mod input;
pub mod launch;
pub mod library;
pub mod sources;
