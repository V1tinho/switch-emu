//! Execução de instruções decodificadas (interpretador).

use thiserror::Error;

use crate::alu::{ShiftType, add_with_carry, extend_reg, ones, shift, width_mask};
use crate::bus::{Bus, MemFault};
use crate::decode::{
    AddrMode, BitfieldKind, BranchRegKind, DataProc1Op, ExclusiveKind, Instr, LoadExt, LogicOp,
    MoveWideKind, SysReg, decode,
};
use crate::state::{Cpu, Nzcv};

/// Frequência anunciada em CNTFRQ_EL0 (19,2 MHz, a do Switch). O contador
/// em si avança uma unidade por instrução executada.
pub const COUNTER_FREQUENCY: u64 = 19_200_000;

/// O que aconteceu depois de um passo bem-sucedido.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    Continue,
    /// A instrução foi um `SVC #imm`. O PC já aponta para a instrução
    /// seguinte (o "preferred return address" do ARM ARM), então o kernel
    /// só precisa tratar a chamada e continuar a executar.
    Svc(u16),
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
        self.ticks = self.ticks.wrapping_add(1);
        let insn = bus
            .fetch(pc)
            .map_err(|fault| Exception::Memory { pc, fault })?;
        let instr = decode(insn).ok_or(Exception::Undefined { pc, insn })?;
        self.execute(instr, bus)
            .map_err(|fault| Exception::Memory { pc, fault })
    }

    /// Executa uma instrução já decodificada que está em `self.pc`.
    pub fn execute(&mut self, instr: Instr, bus: &mut impl Bus) -> Result<Step, MemFault> {
        let mut next_pc = self.pc.wrapping_add(4);

        match instr {
            Instr::MoveWide {
                sf,
                kind,
                rd,
                imm16,
                shift,
            } => {
                let imm = (imm16 as u64) << shift;
                let res = match kind {
                    MoveWideKind::Movz => imm,
                    MoveWideKind::Movn => !imm,
                    MoveWideKind::Movk => (self.x(rd) & !(0xFFFF << shift)) | imm,
                };
                self.set_x(rd, res & width_mask(sf));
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

            Instr::Svc { imm } => {
                self.pc = next_pc;
                return Ok(Step::Svc(imm));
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

            Instr::LoadStore {
                load,
                size,
                ext,
                rt,
                addr,
            } => {
                let (ea, writeback) = self.effective_address(addr);
                // O acesso vem antes do writeback: se der fault, nenhum
                // registrador muda e a instrução pode ser reexecutada.
                if load {
                    let val = bus.read_uint(ea, size as usize)?;
                    self.set_x(rt, extend_load(val, size, ext));
                } else {
                    bus.write_uint(ea, size as usize, self.x(rt))?;
                }
                if let Some((rn, val)) = writeback {
                    self.set_x_or_sp(rn, val);
                }
            }

            Instr::LoadStorePair {
                load,
                size,
                ext,
                rt,
                rt2,
                addr,
            } => {
                let (ea, writeback) = self.effective_address(addr);
                let ea2 = ea.wrapping_add(size as u64);
                let n = size as usize;
                if load {
                    // Lê os dois antes de escrever qualquer registrador.
                    let a = bus.read_uint(ea, n)?;
                    let b = bus.read_uint(ea2, n)?;
                    self.set_x(rt, extend_load(a, size, ext));
                    self.set_x(rt2, extend_load(b, size, ext));
                } else {
                    bus.write_uint(ea, n, self.x(rt))?;
                    bus.write_uint(ea2, n, self.x(rt2))?;
                }
                if let Some((rn, val)) = writeback {
                    self.set_x_or_sp(rn, val);
                }
            }

            Instr::Nop => {}

            Instr::LogicalImm {
                sf,
                op,
                rd,
                rn,
                imm,
            } => {
                let res = self.logical(sf, op, self.x(rn), imm);
                if op == LogicOp::Ands {
                    self.set_x(rd, res);
                } else {
                    self.set_x_or_sp(rd, res);
                }
            }

            Instr::LogicalShifted {
                sf,
                op,
                invert,
                rd,
                rn,
                rm,
                shift: ty,
                amount,
            } => {
                let mut b = shift(self.x(rm), ty, amount as u32, sf);
                if invert {
                    b = !b;
                }
                let res = self.logical(sf, op, self.x(rn), b);
                self.set_x(rd, res);
            }

            Instr::Bitfield {
                sf,
                kind,
                rd,
                rn,
                immr,
                imms,
                wmask,
                tmask,
            } => {
                // Pseudocódigo de SBFM/BFM/UBFM no ARM ARM.
                let src = self.x(rn);
                let dst = if kind == BitfieldKind::Bfm {
                    self.x(rd)
                } else {
                    0
                };
                let bot = (dst & !wmask) | (shift(src, ShiftType::Ror, immr as u32, sf) & wmask);
                let top = if kind == BitfieldKind::Sbfm {
                    if (src >> imms) & 1 != 0 { u64::MAX } else { 0 }
                } else {
                    dst
                };
                self.set_x(rd, ((top & !tmask) | (bot & tmask)) & width_mask(sf));
            }

            Instr::Extr {
                sf,
                rd,
                rn,
                rm,
                lsb,
            } => {
                let (hi, lo) = (self.x(rn), self.x(rm));
                let size = if sf { 64 } else { 32 };
                let res = if lsb == 0 {
                    lo
                } else {
                    (lo >> lsb) | (hi << (size - lsb as u32))
                };
                self.set_x(rd, res & width_mask(sf));
            }

            Instr::ShiftVar { sf, ty, rd, rn, rm } => {
                let amount = (self.x(rm) % if sf { 64 } else { 32 }) as u32;
                self.set_x(rd, shift(self.x(rn), ty, amount, sf));
            }

            Instr::CondBranch { cond, offset } => {
                if self.nzcv.condition_holds(cond) {
                    next_pc = self.pc.wrapping_add_signed(offset);
                }
            }

            Instr::CompareBranch {
                sf,
                nonzero,
                rt,
                offset,
            } => {
                let is_zero = self.x(rt) & width_mask(sf) == 0;
                if is_zero != nonzero {
                    next_pc = self.pc.wrapping_add_signed(offset);
                }
            }

            Instr::TestBranch {
                bit,
                nonzero,
                rt,
                offset,
            } => {
                let set = (self.x(rt) >> bit) & 1 != 0;
                if set == nonzero {
                    next_pc = self.pc.wrapping_add_signed(offset);
                }
            }

            Instr::CondSelect {
                sf,
                cond,
                invert,
                increment,
                rd,
                rn,
                rm,
            } => {
                let res = if self.nzcv.condition_holds(cond) {
                    self.x(rn)
                } else {
                    let mut v = self.x(rm);
                    if invert {
                        v = !v;
                    }
                    if increment {
                        v = v.wrapping_add(1);
                    }
                    v
                };
                self.set_x(rd, res & width_mask(sf));
            }

            Instr::CondCompare {
                sf,
                sub,
                cond,
                rn,
                rm_or_imm,
                is_imm,
                nzcv,
            } => {
                if self.nzcv.condition_holds(cond) {
                    let b = if is_imm {
                        rm_or_imm as u64
                    } else {
                        self.x(rm_or_imm)
                    };
                    self.add_sub(sf, sub, true, self.x(rn), b);
                } else {
                    self.nzcv = Nzcv::from_nibble(nzcv);
                }
            }

            Instr::Adr { page, rd, imm } => {
                let res = if page {
                    (self.pc & !0xFFF).wrapping_add_signed(imm << 12)
                } else {
                    self.pc.wrapping_add_signed(imm)
                };
                self.set_x(rd, res);
            }

            Instr::MulAdd {
                sf,
                sub,
                rd,
                rn,
                rm,
                ra,
            } => {
                let prod = self.x(rn).wrapping_mul(self.x(rm));
                let acc = self.x(ra);
                let res = if sub {
                    acc.wrapping_sub(prod)
                } else {
                    acc.wrapping_add(prod)
                };
                self.set_x(rd, res & width_mask(sf));
            }

            Instr::MulLong {
                signed,
                sub,
                rd,
                rn,
                rm,
                ra,
            } => {
                let (a, b) = (self.x(rn) as u32, self.x(rm) as u32);
                let prod = if signed {
                    (a as i32 as i64).wrapping_mul(b as i32 as i64) as u64
                } else {
                    a as u64 * b as u64
                };
                let acc = self.x(ra);
                let res = if sub {
                    acc.wrapping_sub(prod)
                } else {
                    acc.wrapping_add(prod)
                };
                self.set_x(rd, res);
            }

            Instr::MulHigh { signed, rd, rn, rm } => {
                let (a, b) = (self.x(rn), self.x(rm));
                let hi = if signed {
                    ((a as i64 as i128 * b as i64 as i128) >> 64) as u64
                } else {
                    ((a as u128 * b as u128) >> 64) as u64
                };
                self.set_x(rd, hi);
            }

            Instr::Div {
                sf,
                signed,
                rd,
                rn,
                rm,
            } => {
                let m = width_mask(sf);
                let (a, b) = (self.x(rn) & m, self.x(rm) & m);
                let res = if b == 0 {
                    0
                } else if signed {
                    // Estende o sinal da largura do operando; MIN / -1 dá MIN.
                    if sf {
                        (a as i64).wrapping_div(b as i64) as u64
                    } else {
                        (a as u32 as i32).wrapping_div(b as u32 as i32) as u32 as u64
                    }
                } else {
                    a / b
                };
                self.set_x(rd, res & m);
            }

            Instr::AddSubExt {
                sf,
                sub,
                set_flags,
                rd,
                rn,
                rm,
                extend,
                shift,
            } => {
                let a = self.x_or_sp(rn);
                let b = extend_reg(self.x(rm), extend, shift as u32);
                let res = self.add_sub(sf, sub, set_flags, a, b);
                if set_flags {
                    self.set_x(rd, res);
                } else {
                    self.set_x_or_sp(rd, res);
                }
            }

            Instr::Mrs { rt, reg } => {
                let v = match reg {
                    SysReg::TpidrEl0 => self.tpidr_el0,
                    SysReg::TpidrroEl0 => self.tpidrro_el0,
                    SysReg::CntfrqEl0 => COUNTER_FREQUENCY,
                    SysReg::CntpctEl0 | SysReg::CntvctEl0 => self.ticks,
                    SysReg::Fpcr => self.fpcr,
                    SysReg::Fpsr => self.fpsr,
                    SysReg::Nzcv => self.nzcv.bits() as u64,
                    // BS = 4: blocos de 2^4 palavras = 64 bytes; DZP = 0 (permitido).
                    SysReg::DczidEl0 => 4,
                    // Valor típico do Cortex-A57: linhas de cache de 64 bytes.
                    SysReg::CtrEl0 => 0x8444_C004,
                };
                self.set_x(rt, v);
            }

            Instr::Msr { rt, reg } => {
                let v = self.x(rt);
                match reg {
                    SysReg::TpidrEl0 => self.tpidr_el0 = v,
                    SysReg::Fpcr => self.fpcr = v,
                    SysReg::Fpsr => self.fpsr = v,
                    SysReg::Nzcv => self.nzcv = Nzcv::from_bits(v),
                    _ => unreachable!("o decoder só aceita MSR em registradores graváveis"),
                }
            }

            Instr::Barrier { clrex } => {
                if clrex {
                    self.exclusive = None;
                }
            }

            Instr::DcZva { rt } => {
                let addr = self.x(rt) & !63;
                bus.write(addr, &[0u8; 64])?;
            }

            Instr::Exclusive {
                kind,
                pair,
                size,
                rs,
                rt,
                rt2,
                rn,
            } => {
                let addr = self.x_or_sp(rn);
                let n = size as usize;
                let total = if pair { size * 2 } else { size };
                match kind {
                    ExclusiveKind::LoadExclusive | ExclusiveKind::LoadAcquire => {
                        let a = bus.read_uint(addr, n)?;
                        let b = if pair {
                            Some(bus.read_uint(addr + size as u64, n)?)
                        } else {
                            None
                        };
                        self.set_x(rt, a);
                        if let Some(b) = b {
                            self.set_x(rt2, b);
                        }
                        if kind == ExclusiveKind::LoadExclusive {
                            self.exclusive = Some((addr, total));
                        }
                    }
                    ExclusiveKind::StoreExclusive => {
                        let ok = self.exclusive == Some((addr, total));
                        if ok {
                            bus.write_uint(addr, n, self.x(rt))?;
                            if pair {
                                bus.write_uint(addr + size as u64, n, self.x(rt2))?;
                            }
                        }
                        self.exclusive = None;
                        self.set_x(rs, if ok { 0 } else { 1 });
                    }
                    ExclusiveKind::StoreRelease => bus.write_uint(addr, n, self.x(rt))?,
                }
            }

            Instr::DataProc1 { sf, op, rd, rn } => {
                let x = self.x(rn) & width_mask(sf);
                let width = if sf { 64 } else { 32 };
                let res = match op {
                    DataProc1Op::Rbit => x.reverse_bits() >> (64 - width),
                    DataProc1Op::Rev => x.swap_bytes() >> (64 - width),
                    DataProc1Op::Rev16 => {
                        ((x & 0x00FF_00FF_00FF_00FF) << 8) | ((x >> 8) & 0x00FF_00FF_00FF_00FF)
                    }
                    DataProc1Op::Rev32 => {
                        let lo = (x as u32).swap_bytes() as u64;
                        let hi = ((x >> 32) as u32).swap_bytes() as u64;
                        (hi << 32) | lo
                    }
                    DataProc1Op::Clz => (x.leading_zeros() - (64 - width)) as u64,
                    DataProc1Op::Cls => {
                        // CountLeadingZeroBits(x<N-1:1> EOR x<N-2:0>)
                        let y = ((x >> 1) ^ x) & ones(width - 1);
                        (y.leading_zeros() - (64 - (width - 1))) as u64
                    }
                };
                self.set_x(rd, res & width_mask(sf));
            }

            Instr::AddSubCarry {
                sf,
                sub,
                set_flags,
                rd,
                rn,
                rm,
            } => {
                let b = if sub { !self.x(rm) } else { self.x(rm) };
                let (res, flags) = add_with_carry(self.x(rn), b, self.nzcv.c, sf);
                if set_flags {
                    self.nzcv = flags;
                }
                self.set_x(rd, res & width_mask(sf));
            }
        }

        self.pc = next_pc;
        Ok(Step::Continue)
    }

    /// Endereço efetivo e, se houver, o writeback `(Rn, novo valor)`.
    ///
    /// Ainda não implementado: checagem de alinhamento do SP (SCTLR_EL1.SA0).
    fn effective_address(&self, addr: AddrMode) -> (u64, Option<(u8, u64)>) {
        match addr {
            AddrMode::Offset { rn, imm } => (self.x_or_sp(rn).wrapping_add(imm), None),
            AddrMode::Unscaled { rn, imm } => (self.x_or_sp(rn).wrapping_add_signed(imm), None),
            AddrMode::PreIndex { rn, imm } => {
                let a = self.x_or_sp(rn).wrapping_add_signed(imm);
                (a, Some((rn, a)))
            }
            AddrMode::PostIndex { rn, imm } => {
                let base = self.x_or_sp(rn);
                (base, Some((rn, base.wrapping_add_signed(imm))))
            }
            AddrMode::Literal { offset } => (self.pc.wrapping_add_signed(offset), None),
            AddrMode::RegOffset {
                rn,
                rm,
                extend,
                shift,
            } => {
                let off = extend_reg(self.x(rm), extend, shift as u32);
                (self.x_or_sp(rn).wrapping_add(off), None)
            }
        }
    }

    /// Núcleo comum das lógicas; ANDS define N/Z e zera C/V.
    fn logical(&mut self, sf: bool, op: LogicOp, a: u64, b: u64) -> u64 {
        let res = match op {
            LogicOp::And | LogicOp::Ands => a & b,
            LogicOp::Orr => a | b,
            LogicOp::Eor => a ^ b,
        } & width_mask(sf);
        if op == LogicOp::Ands {
            let top = if sf { 63 } else { 31 };
            self.nzcv = Nzcv {
                n: (res >> top) & 1 != 0,
                z: res == 0,
                c: false,
                v: false,
            };
        }
        res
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

/// Aplica a extensão de um load (`val` tem `size` bytes válidos).
fn extend_load(val: u64, size: u8, ext: LoadExt) -> u64 {
    let bits = size as u32 * 8;
    let signed = || ((val << (64 - bits)) as i64 >> (64 - bits)) as u64;
    match ext {
        LoadExt::Zero => val,
        LoadExt::SignX => signed(),
        LoadExt::SignW => signed() & 0xFFFF_FFFF,
    }
}
