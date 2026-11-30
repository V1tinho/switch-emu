//! Interpretador AArch64 (Cortex-A57).
//!
//! Referência: *Arm Architecture Reference Manual for A-profile architecture*
//! (DDI 0487), seção C4 (codificação) e C6 (descrição das instruções).

pub mod alu;
pub mod bus;
pub mod decode;
pub mod exec;
pub mod state;

pub use alu::{ExtendType, ShiftType};
pub use bus::{Access, Bus, FlatMemory, MemFault};
pub use decode::{
    AddrMode, BitfieldKind, BranchRegKind, DataProc1Op, ExclusiveKind, Instr, LoadExt, LogicOp,
    MoveWideKind, SysReg, decode,
};
pub use exec::{Exception, Step};
pub use state::{Cpu, Nzcv};
