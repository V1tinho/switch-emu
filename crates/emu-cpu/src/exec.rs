//! Execução de instruções decodificadas (interpretador).

use thiserror::Error;

use crate::alu::{add_with_carry, shift, width_mask};
use crate::bus::{Bus, MemFault};
use crate::decode::{BranchRegKind, Instr, decode};
use crate::state::Cpu;

/// O que aconteceu depois de um passo bem-sucedido.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    Continue,
}

/// Exceções síncronas que o "kernel" (ou o chamador) precisa tratar.
/// O PC continua apontando para a instrução que falhou.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum Exception {
    #[error("instrução indefinida ou não implementada {insn:#010x} em pc={pc:#x}")]
    Undefined { pc: u64, insn: u32 },
    #[error("em pc={pc:#x}: {fault}")]
    Memory { pc: u64, fault: MemFault },
}

impl Cpu {
    /// Busca, decodifica e executa uma instrução.
    pub fn step(&mut self, bus: &mut impl Bus) -> Result<Step, Exception> {
        let pc = self.pc;
        let insn = bus
            .fetch(pc)
            .map_err(|fault| Exception::Memory { pc, fault })?;
        let instr = decode(insn).ok_or(Exception::Undefined { pc, insn })?;
        self.execute(instr, bus)
            .map_err(|fault| Exception::Memory { pc, fault })
    }

    /// Executa uma instrução já decodificada que está em `self.pc`.
    pub fn execute(&mut self, instr: Instr, _bus: &mut impl Bus) -> Result<Step, MemFault> {
        let mut next_pc = self.pc.wrapping_add(4);

        match instr {
            Instr::Movz { sf, rd, imm } => {
                self.set_x(rd, imm & width_mask(sf));
            }

            Instr::AddSubImm {
                sf,
                sub,
                set_flags,
                rd,
                rn,
                imm,
            } => {
                let a = self.x_or_sp(rn);
                let res = self.add_sub(sf, sub, set_flags, a, imm);
                if set_flags {
                    self.set_x(rd, res); // ADDS/SUBS: Rd=31 é ZR (CMN/CMP)
                } else {
                    self.set_x_or_sp(rd, res);
                }
            }

            Instr::AddSubShifted {
                sf,
                sub,
                set_flags,
                rd,
                rn,
                rm,
                shift: ty,
                amount,
            } => {
                let a = self.x(rn);
                let b = shift(self.x(rm), ty, amount as u32, sf);
                let res = self.add_sub(sf, sub, set_flags, a, b);
                self.set_x(rd, res);
            }

            Instr::B { link, offset } => {
                if link {
                    self.set_x(30, next_pc);
                }
                next_pc = self.pc.wrapping_add_signed(offset);
            }

            Instr::BranchReg { kind, rn } => {
                // Lê o alvo antes de escrever LR: `blr x30` precisa do valor antigo.
                let target = self.x(rn);
                if kind == BranchRegKind::Blr {
                    self.set_x(30, next_pc);
                }
                next_pc = target;
            }
        }

        self.pc = next_pc;
        Ok(Step::Continue)
    }

    /// Núcleo comum de ADD/SUB: resultado já truncado para a largura e
    /// atualização opcional das flags.
    fn add_sub(&mut self, sf: bool, sub: bool, set_flags: bool, a: u64, b: u64) -> u64 {
        let (b, carry) = if sub { (!b, true) } else { (b, false) };
        let (res, flags) = add_with_carry(a, b, carry, sf);
        if set_flags {
            self.nzcv = flags;
        }
        res & width_mask(sf)
    }
}
