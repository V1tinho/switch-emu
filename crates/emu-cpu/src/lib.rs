//! Interpretador AArch64 (Cortex-A57).
//!
//! Referência: *Arm Architecture Reference Manual for A-profile architecture*
//! (DDI 0487), seção C4 (codificação) e C6 (descrição das instruções).

pub mod alu;
pub mod bus;
pub mod state;

pub use bus::{Access, Bus, FlatMemory, MemFault};
pub use state::{Cpu, Nzcv};
