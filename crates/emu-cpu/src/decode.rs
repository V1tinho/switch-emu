//! Decoder AArch64 baseado em tabela de máscara/padrão.
//!
//! Cada entrada diz: "se `insn & mask == pattern`, esta é a classe X". A
//! função da entrada extrai os campos e pode rejeitar codificações
//! reservadas (retornando `None`). O decoder só identifica a instrução;
//! a execução fica em `exec.rs`. Separar os dois deixa testar cada um à parte.
//!
//! Os padrões vêm do ARM ARM (DDI 0487), capítulo C4 "A64 Instruction Set Encoding".

use crate::alu::{ShiftType, decode_bit_masks};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Instr {
    /// MOVN/MOVZ/MOVK: imm16 posicionado em `shift` (0, 16, 32 ou 48).
    MoveWide {
        sf: bool,
        kind: MoveWideKind,
        rd: u8,
        imm16: u16,
        shift: u8,
    },
    /// ADD/ADDS/SUB/SUBS (imediato). Rd (sem flags) e Rn usam SP para 31.
    AddSubImm {
        sf: bool,
        sub: bool,
        set_flags: bool,
        rd: u8,
        rn: u8,
        imm: u64,
    },
    /// ADD/ADDS/SUB/SUBS (registrador com shift). Registrador 31 = ZR.
    AddSubShifted {
        sf: bool,
        sub: bool,
        set_flags: bool,
        rd: u8,
        rn: u8,
        rm: u8,
        shift: ShiftType,
        amount: u8,
    },
    /// B / BL: desvio relativo ao PC (±128 MiB). `offset` já em bytes.
    B { link: bool, offset: i64 },
    /// BR / BLR / RET: desvio para o endereço em Xn.
    BranchReg { kind: BranchRegKind, rn: u8 },
    /// SVC #imm16: chamada ao supervisor (o kernel HLE trata).
    Svc { imm: u16 },
    /// LDR/STR (e as variantes B/H) de registrador inteiro.
    /// `size` em bytes (1, 2, 4, 8). Loads estendem com zeros. Rt=31 é ZR.
    LoadStore {
        load: bool,
        size: u8,
        rt: u8,
        addr: AddrMode,
    },
    /// AND/ORR/EOR/ANDS (imediato bitmask). Rd=31 é SP, exceto em ANDS (ZR).
    LogicalImm {
        sf: bool,
        op: LogicOp,
        rd: u8,
        rn: u8,
        imm: u64,
    },
    /// AND/BIC/ORR/ORN/EOR/EON/ANDS/BICS (registrador com shift).
    /// `invert` = N, nega o operando já deslocado (BIC/ORN/EON/BICS).
    LogicalShifted {
        sf: bool,
        op: LogicOp,
        invert: bool,
        rd: u8,
        rn: u8,
        rm: u8,
        shift: ShiftType,
        amount: u8,
    },
    /// SBFM/BFM/UBFM: base de LSL/LSR/ASR (imediato), UBFX/SBFX, BFI/BFXIL,
    /// UXTB/UXTH, SXTB/SXTH/SXTW. As máscaras já vêm do `DecodeBitMasks`.
    Bitfield {
        sf: bool,
        kind: BitfieldKind,
        rd: u8,
        rn: u8,
        immr: u8,
        imms: u8,
        wmask: u64,
        tmask: u64,
    },
    /// EXTR: extrai `datasize` bits de Rn:Rm a partir de `lsb` (ROR imediato é EXTR com Rn == Rm).
    Extr {
        sf: bool,
        rd: u8,
        rn: u8,
        rm: u8,
        lsb: u8,
    },
    /// LSLV/LSRV/ASRV/RORV: shift pela quantidade em Rm (módulo a largura).
    ShiftVar {
        sf: bool,
        ty: ShiftType,
        rd: u8,
        rn: u8,
        rm: u8,
    },
    /// B.cond: desvio relativo (±1 MiB) se a condição vale.
    CondBranch { cond: u8, offset: i64 },
    /// CBZ/CBNZ: desvia se Rt (32 ou 64 bits) é zero / não zero.
    CompareBranch {
        sf: bool,
        nonzero: bool,
        rt: u8,
        offset: i64,
    },
    /// TBZ/TBNZ: desvia se o bit `bit` de Rt é zero / um (±32 KiB).
    TestBranch {
        bit: u8,
        nonzero: bool,
        rt: u8,
        offset: i64,
    },
    /// CSEL/CSINC/CSINV/CSNEG: `Rd = cond ? Rn : f(Rm)`.
    /// CSET, CSETM, CINC, CNEG etc. são aliases.
    CondSelect {
        sf: bool,
        cond: u8,
        invert: bool,
        increment: bool,
        rd: u8,
        rn: u8,
        rm: u8,
    },
    /// CCMP/CCMN: se a condição vale, compara (flags de Rn - op / Rn + op);
    /// senão, NZCV = `nzcv`. `op` é Rm ou um imediato de 5 bits.
    CondCompare {
        sf: bool,
        sub: bool,
        cond: u8,
        rn: u8,
        rm_or_imm: u8,
        is_imm: bool,
        nzcv: u8,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MoveWideKind {
    /// `Rd = !(imm16 << shift)`
    Movn,
    /// `Rd = imm16 << shift`
    Movz,
    /// Substitui só os 16 bits em `shift`, mantém o resto de Rd.
    Movk,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BranchRegKind {
    Br,
    Blr,
    /// Igual a BR na execução; só muda a dica para o preditor de retorno.
    Ret,
}

/// Modos de endereçamento de load/store. Rn=31 é SP.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AddrMode {
    /// `[Rn, #imm]`: imm12 sem sinal, já multiplicado pelo tamanho.
    Offset { rn: u8, imm: u64 },
    /// `[Rn, #simm9]` (LDUR/STUR): sem escala, sem writeback.
    Unscaled { rn: u8, imm: i64 },
    /// `[Rn, #simm9]!`: soma antes do acesso e escreve de volta em Rn.
    PreIndex { rn: u8, imm: i64 },
    /// `[Rn], #simm9`: acessa em Rn e depois soma.
    PostIndex { rn: u8, imm: i64 },
    /// `label`: relativo ao PC da instrução (imm19 * 4).
    Literal { offset: i64 },
}

/// Operação lógica (campo `opc`, bits 30..29).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LogicOp {
    And,
    Orr,
    Eor,
    /// AND que também define N e Z (C = V = 0). TST é `ANDS ZR, ...`.
    Ands,
}

impl LogicOp {
    fn from_bits(b: u32) -> Self {
        match b & 3 {
            0 => Self::And,
            1 => Self::Orr,
            2 => Self::Eor,
            _ => Self::Ands,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BitfieldKind {
    /// Insere e estende o sinal (ASR, SBFX, SXT*).
    Sbfm,
    /// Insere mantendo os outros bits de Rd (BFI, BFXIL).
    Bfm,
    /// Insere com zeros (LSL, LSR, UBFX, UXT*).
    Ubfm,
}

/// Uma entrada da tabela de decodificação.
pub struct Entry {
    pub mask: u32,
    pub pattern: u32,
    pub name: &'static str,
    pub decode: fn(u32) -> Option<Instr>,
}

/// Extrai `len` bits a partir de `lo`.
#[inline]
fn bits(insn: u32, lo: u32, len: u32) -> u32 {
    (insn >> lo) & ((1 << len) - 1)
}

#[inline]
fn bit(insn: u32, n: u32) -> bool {
    (insn >> n) & 1 != 0
}

#[inline]
fn reg(insn: u32, lo: u32) -> u8 {
    bits(insn, lo, 5) as u8
}

pub static TABLE: &[Entry] = &[
    // C4.1.92 Move wide (immediate): sf opc 100101 hw imm16 Rd
    // opc: 00 MOVN, 01 não alocado, 10 MOVZ, 11 MOVK
    Entry {
        mask: 0x1F80_0000,
        pattern: 0x1280_0000,
        name: "MOVN/MOVZ/MOVK",
        decode: dec_move_wide,
    },
    // C4.1.92 Add/subtract (immediate): sf op S 100010 sh imm12 Rn Rd
    Entry {
        mask: 0x1F80_0000,
        pattern: 0x1100_0000,
        name: "ADD/SUB (imm)",
        decode: dec_addsub_imm,
    },
    // C4.1.95 Add/subtract (shifted register): sf op S 01011 shift 0 Rm imm6 Rn Rd
    Entry {
        mask: 0x1F20_0000,
        pattern: 0x0B00_0000,
        name: "ADD/SUB (shifted reg)",
        decode: dec_addsub_shifted,
    },
    // C4.1.89 Unconditional branch (immediate): op 00101 imm26
    Entry {
        mask: 0xFC00_0000,
        pattern: 0x1400_0000,
        name: "B",
        decode: dec_b,
    },
    Entry {
        mask: 0xFC00_0000,
        pattern: 0x9400_0000,
        name: "BL",
        decode: dec_b,
    },
    // C4.1.89 Unconditional branch (register): 1101011 opc 11111 000000 Rn 00000
    Entry {
        mask: 0xFFFF_FC1F,
        pattern: 0xD61F_0000,
        name: "BR",
        decode: dec_branch_reg,
    },
    Entry {
        mask: 0xFFFF_FC1F,
        pattern: 0xD63F_0000,
        name: "BLR",
        decode: dec_branch_reg,
    },
    Entry {
        mask: 0xFFFF_FC1F,
        pattern: 0xD65F_0000,
        name: "RET",
        decode: dec_branch_reg,
    },
    // C4.1.90 Exception generation: 11010100 000 imm16 000 01
    Entry {
        mask: 0xFFE0_001F,
        pattern: 0xD400_0001,
        name: "SVC",
        decode: |insn| {
            Some(Instr::Svc {
                imm: bits(insn, 5, 16) as u16,
            })
        },
    },
    // C4.1.94 Load/store register (unsigned immediate): size 111 0 01 opc imm12 Rn Rt
    // (V=0, opc=00 STR / 01 LDR; LDRS* e PRFM ainda não)
    Entry {
        mask: 0x3FC0_0000,
        pattern: 0x3900_0000,
        name: "STR (imm, unsigned offset)",
        decode: dec_ldst_uimm,
    },
    Entry {
        mask: 0x3FC0_0000,
        pattern: 0x3940_0000,
        name: "LDR (imm, unsigned offset)",
        decode: dec_ldst_uimm,
    },
    // Load/store register (imm9): size 111 0 00 opc 0 imm9 idx Rn Rt
    // idx: 00 = unscaled (STUR/LDUR), 01 = post-index, 11 = pre-index
    Entry {
        mask: 0x3FE0_0C00,
        pattern: 0x3800_0000,
        name: "STUR",
        decode: dec_ldst_imm9,
    },
    Entry {
        mask: 0x3FE0_0C00,
        pattern: 0x3840_0000,
        name: "LDUR",
        decode: dec_ldst_imm9,
    },
    Entry {
        mask: 0x3FE0_0400,
        pattern: 0x3800_0400,
        name: "STR (imm, pre/post-index)",
        decode: dec_ldst_imm9,
    },
    Entry {
        mask: 0x3FE0_0400,
        pattern: 0x3840_0400,
        name: "LDR (imm, pre/post-index)",
        decode: dec_ldst_imm9,
    },
    // Load register (literal): opc 011 V=0 00 imm19 Rt (opc=00 W, 01 X; LDRSW/PRFM ainda não)
    Entry {
        mask: 0xBF00_0000,
        pattern: 0x1800_0000,
        name: "LDR (literal)",
        decode: dec_ldr_literal,
    },
    // C4.1.92 Logical (immediate): sf opc 100100 N immr imms Rn Rd
    Entry {
        mask: 0x1F80_0000,
        pattern: 0x1200_0000,
        name: "AND/ORR/EOR/ANDS (imm)",
        decode: dec_logical_imm,
    },
    // C4.1.95 Logical (shifted register): sf opc 01010 shift N Rm imm6 Rn Rd
    Entry {
        mask: 0x1F00_0000,
        pattern: 0x0A00_0000,
        name: "AND/ORR/EOR/ANDS... (shifted reg)",
        decode: dec_logical_shifted,
    },
    // C4.1.92 Bitfield: sf opc 100110 N immr imms Rn Rd
    Entry {
        mask: 0x1F80_0000,
        pattern: 0x1300_0000,
        name: "SBFM/BFM/UBFM",
        decode: dec_bitfield,
    },
    // C4.1.92 Extract: sf 00 100111 N 0 Rm imms Rn Rd
    Entry {
        mask: 0x7FA0_0000,
        pattern: 0x1380_0000,
        name: "EXTR",
        decode: dec_extr,
    },
    // C4.1.95 Data-processing (2 source), shifts: sf 0 0 11010110 Rm 0010 op2 Rn Rd
    Entry {
        mask: 0x7FE0_F000,
        pattern: 0x1AC0_2000,
        name: "LSLV/LSRV/ASRV/RORV",
        decode: |insn| {
            Some(Instr::ShiftVar {
                sf: bit(insn, 31),
                ty: ShiftType::from_bits(bits(insn, 10, 2)),
                rd: reg(insn, 0),
                rn: reg(insn, 5),
                rm: reg(insn, 16),
            })
        },
    },
    // C4.1.89 Conditional branch (immediate): 0101010 0 imm19 0 cond
    Entry {
        mask: 0xFF00_0010,
        pattern: 0x5400_0000,
        name: "B.cond",
        decode: |insn| {
            Some(Instr::CondBranch {
                cond: bits(insn, 0, 4) as u8,
                offset: sign_extend(bits(insn, 5, 19), 19) * 4,
            })
        },
    },
    // C4.1.89 Compare and branch: sf 011010 op imm19 Rt
    Entry {
        mask: 0x7E00_0000,
        pattern: 0x3400_0000,
        name: "CBZ/CBNZ",
        decode: |insn| {
            Some(Instr::CompareBranch {
                sf: bit(insn, 31),
                nonzero: bit(insn, 24),
                rt: reg(insn, 0),
                offset: sign_extend(bits(insn, 5, 19), 19) * 4,
            })
        },
    },
    // C4.1.89 Test and branch: b5 011011 op b40 imm14 Rt
    Entry {
        mask: 0x7E00_0000,
        pattern: 0x3600_0000,
        name: "TBZ/TBNZ",
        decode: |insn| {
            Some(Instr::TestBranch {
                bit: ((bits(insn, 31, 1) << 5) | bits(insn, 19, 5)) as u8,
                nonzero: bit(insn, 24),
                rt: reg(insn, 0),
                offset: sign_extend(bits(insn, 5, 14), 14) * 4,
            })
        },
    },
    // C4.1.95 Conditional select: sf op 0 11010100 Rm cond 0 o2 Rn Rd
    Entry {
        mask: 0x3FE0_0800,
        pattern: 0x1A80_0000,
        name: "CSEL/CSINC/CSINV/CSNEG",
        decode: |insn| {
            Some(Instr::CondSelect {
                sf: bit(insn, 31),
                cond: bits(insn, 12, 4) as u8,
                invert: bit(insn, 30),
                increment: bit(insn, 10),
                rd: reg(insn, 0),
                rn: reg(insn, 5),
                rm: reg(insn, 16),
            })
        },
    },
    // C4.1.95 Conditional compare: sf op 1 11010010 Rm|imm5 cond i 0 Rn 0 nzcv
    Entry {
        mask: 0x3FE0_0410,
        pattern: 0x3A40_0000,
        name: "CCMP/CCMN",
        decode: |insn| {
            Some(Instr::CondCompare {
                sf: bit(insn, 31),
                sub: bit(insn, 30),
                cond: bits(insn, 12, 4) as u8,
                rn: reg(insn, 5),
                rm_or_imm: reg(insn, 16),
                is_imm: bit(insn, 11),
                nzcv: bits(insn, 0, 4) as u8,
            })
        },
    },
];

fn dec_move_wide(insn: u32) -> Option<Instr> {
    let sf = bit(insn, 31);
    let hw = bits(insn, 21, 2);
    if !sf && hw >= 2 {
        return None; // reservado em 32 bits
    }
    let kind = match bits(insn, 29, 2) {
        0b00 => MoveWideKind::Movn,
        0b10 => MoveWideKind::Movz,
        0b11 => MoveWideKind::Movk,
        _ => return None,
    };
    Some(Instr::MoveWide {
        sf,
        kind,
        rd: reg(insn, 0),
        imm16: bits(insn, 5, 16) as u16,
        shift: (hw * 16) as u8,
    })
}

fn dec_addsub_imm(insn: u32) -> Option<Instr> {
    let sh = bit(insn, 22);
    let imm = (bits(insn, 10, 12) as u64) << if sh { 12 } else { 0 };
    Some(Instr::AddSubImm {
        sf: bit(insn, 31),
        sub: bit(insn, 30),
        set_flags: bit(insn, 29),
        rd: reg(insn, 0),
        rn: reg(insn, 5),
        imm,
    })
}

fn dec_addsub_shifted(insn: u32) -> Option<Instr> {
    let sf = bit(insn, 31);
    let shift = ShiftType::from_bits(bits(insn, 22, 2));
    let amount = bits(insn, 10, 6);
    if shift == ShiftType::Ror || (!sf && amount >= 32) {
        return None; // reservado
    }
    Some(Instr::AddSubShifted {
        sf,
        sub: bit(insn, 30),
        set_flags: bit(insn, 29),
        rd: reg(insn, 0),
        rn: reg(insn, 5),
        rm: reg(insn, 16),
        shift,
        amount: amount as u8,
    })
}

/// Estende o sinal de um campo de `len` bits.
#[inline]
fn sign_extend(val: u32, len: u32) -> i64 {
    let shift = 64 - len;
    ((val as i64) << shift) >> shift
}

fn dec_b(insn: u32) -> Option<Instr> {
    Some(Instr::B {
        link: bit(insn, 31),
        offset: sign_extend(bits(insn, 0, 26), 26) * 4,
    })
}

fn dec_branch_reg(insn: u32) -> Option<Instr> {
    let kind = match bits(insn, 21, 2) {
        0 => BranchRegKind::Br,
        1 => BranchRegKind::Blr,
        _ => BranchRegKind::Ret,
    };
    Some(Instr::BranchReg {
        kind,
        rn: reg(insn, 5),
    })
}

fn dec_ldst_uimm(insn: u32) -> Option<Instr> {
    let size = 1u8 << bits(insn, 30, 2);
    Some(Instr::LoadStore {
        load: bit(insn, 22),
        size,
        rt: reg(insn, 0),
        addr: AddrMode::Offset {
            rn: reg(insn, 5),
            imm: bits(insn, 10, 12) as u64 * size as u64,
        },
    })
}

fn dec_ldst_imm9(insn: u32) -> Option<Instr> {
    let (rn, rt) = (reg(insn, 5), reg(insn, 0));
    let imm = sign_extend(bits(insn, 12, 9), 9);
    let addr = match bits(insn, 10, 2) {
        0b00 => AddrMode::Unscaled { rn, imm },
        0b01 => AddrMode::PostIndex { rn, imm },
        0b11 => AddrMode::PreIndex { rn, imm },
        _ => return None, // 10 = LDTR/STTR (não privilegiado), ainda não
    };
    // Writeback com Rn == Rt (Rn != SP) é CONSTRAINED UNPREDICTABLE;
    // escolhemos a opção permitida "UNDEFINED".
    if matches!(addr, AddrMode::PreIndex { .. } | AddrMode::PostIndex { .. })
        && rn == rt
        && rn != 31
    {
        return None;
    }
    Some(Instr::LoadStore {
        load: bit(insn, 22),
        size: 1 << bits(insn, 30, 2),
        rt,
        addr,
    })
}

fn dec_ldr_literal(insn: u32) -> Option<Instr> {
    Some(Instr::LoadStore {
        load: true,
        size: if bit(insn, 30) { 8 } else { 4 },
        rt: reg(insn, 0),
        addr: AddrMode::Literal {
            offset: sign_extend(bits(insn, 5, 19), 19) * 4,
        },
    })
}

fn dec_logical_imm(insn: u32) -> Option<Instr> {
    let sf = bit(insn, 31);
    let n = bit(insn, 22);
    if !sf && n {
        return None;
    }
    let (imm, _) = decode_bit_masks(n, bits(insn, 10, 6), bits(insn, 16, 6), true, sf)?;
    Some(Instr::LogicalImm {
        sf,
        op: LogicOp::from_bits(bits(insn, 29, 2)),
        rd: reg(insn, 0),
        rn: reg(insn, 5),
        imm,
    })
}

fn dec_logical_shifted(insn: u32) -> Option<Instr> {
    let sf = bit(insn, 31);
    let amount = bits(insn, 10, 6);
    if !sf && amount >= 32 {
        return None;
    }
    Some(Instr::LogicalShifted {
        sf,
        op: LogicOp::from_bits(bits(insn, 29, 2)),
        invert: bit(insn, 21),
        rd: reg(insn, 0),
        rn: reg(insn, 5),
        rm: reg(insn, 16),
        shift: ShiftType::from_bits(bits(insn, 22, 2)),
        amount: amount as u8,
    })
}

fn dec_bitfield(insn: u32) -> Option<Instr> {
    let sf = bit(insn, 31);
    let n = bit(insn, 22);
    let (immr, imms) = (bits(insn, 16, 6), bits(insn, 10, 6));
    if sf != n || (!sf && (immr >= 32 || imms >= 32)) {
        return None;
    }
    let kind = match bits(insn, 29, 2) {
        0 => BitfieldKind::Sbfm,
        1 => BitfieldKind::Bfm,
        2 => BitfieldKind::Ubfm,
        _ => return None,
    };
    let (wmask, tmask) = decode_bit_masks(n, imms, immr, false, sf)?;
    Some(Instr::Bitfield {
        sf,
        kind,
        rd: reg(insn, 0),
        rn: reg(insn, 5),
        immr: immr as u8,
        imms: imms as u8,
        wmask,
        tmask,
    })
}

fn dec_extr(insn: u32) -> Option<Instr> {
    let sf = bit(insn, 31);
    let lsb = bits(insn, 10, 6);
    if sf != bit(insn, 22) || (!sf && lsb >= 32) {
        return None;
    }
    Some(Instr::Extr {
        sf,
        rd: reg(insn, 0),
        rn: reg(insn, 5),
        rm: reg(insn, 16),
        lsb: lsb as u8,
    })
}

/// Procura a primeira entrada que casa com `insn`.
pub fn lookup(insn: u32) -> Option<&'static Entry> {
    TABLE.iter().find(|e| insn & e.mask == e.pattern)
}

/// Decodifica uma instrução. `None` = não alocada, reservada ou ainda não implementada.
pub fn decode(insn: u32) -> Option<Instr> {
    lookup(insn).and_then(|e| (e.decode)(insn))
}

#[cfg(test)]
mod tests {
    use super::*;

    // Codificações de referência geradas com `llvm-mc -triple=aarch64 -show-encoding`.

    #[test]
    fn table_has_no_overlaps() {
        // Duas entradas se sobrepõem se existe uma instrução que casa com ambas:
        // isto é, os padrões concordam nos bits que as duas máscaras fixam.
        for (i, a) in TABLE.iter().enumerate() {
            assert_eq!(a.pattern & !a.mask, 0, "{}: padrão fora da máscara", a.name);
            for b in &TABLE[i + 1..] {
                let common = a.mask & b.mask;
                assert_ne!(
                    a.pattern & common,
                    b.pattern & common,
                    "{} e {} se sobrepõem",
                    a.name,
                    b.name
                );
            }
        }
    }

    #[test]
    fn move_wide() {
        use MoveWideKind::*;
        let mw = |sf, kind, rd, imm16, shift| {
            Some(Instr::MoveWide {
                sf,
                kind,
                rd,
                imm16,
                shift,
            })
        };
        // movz x0, #0x1234
        assert_eq!(decode(0xD282_4680), mw(true, Movz, 0, 0x1234, 0));
        // movz x1, #0xbeef, lsl #16
        assert_eq!(decode(0xD2B7_DDE1), mw(true, Movz, 1, 0xBEEF, 16));
        // movz w2, #7, lsl #16
        assert_eq!(decode(0x52A0_00E2), mw(false, Movz, 2, 7, 16));
        // movn x0, #0
        assert_eq!(decode(0x9280_0000), mw(true, Movn, 0, 0, 0));
        // movk x2, #0xbeef, lsl #48
        assert_eq!(decode(0xF2F7_DDE2), mw(true, Movk, 2, 0xBEEF, 48));
        // movz w0, #1, lsl #32 é reservado (hw=2 com sf=0)
        assert_eq!(decode(0x52C0_0020), None);
        // opc=01 não alocado
        assert_eq!(decode(0xB280_0000), None);
    }

    #[test]
    fn add_sub_imm() {
        // add x0, x1, #1, lsl #12
        assert_eq!(
            decode(0x9140_0420),
            Some(Instr::AddSubImm {
                sf: true,
                sub: false,
                set_flags: false,
                rd: 0,
                rn: 1,
                imm: 0x1000
            })
        );
        // sub sp, sp, #32
        assert_eq!(
            decode(0xD100_83FF),
            Some(Instr::AddSubImm {
                sf: true,
                sub: true,
                set_flags: false,
                rd: 31,
                rn: 31,
                imm: 32
            })
        );
        // sub w3, w4, #1
        assert_eq!(
            decode(0x5100_0483),
            Some(Instr::AddSubImm {
                sf: false,
                sub: true,
                set_flags: false,
                rd: 3,
                rn: 4,
                imm: 1
            })
        );
        // subs x0, x1, #5
        assert_eq!(
            decode(0xF100_1420),
            Some(Instr::AddSubImm {
                sf: true,
                sub: true,
                set_flags: true,
                rd: 0,
                rn: 1,
                imm: 5
            })
        );
    }

    #[test]
    fn add_sub_shifted() {
        // sub w5, w6, w7, asr #31
        assert_eq!(
            decode(0x4B87_7CC5),
            Some(Instr::AddSubShifted {
                sf: false,
                sub: true,
                set_flags: false,
                rd: 5,
                rn: 6,
                rm: 7,
                shift: ShiftType::Asr,
                amount: 31
            })
        );
        // cmp x1, x2 (= subs xzr, x1, x2)
        assert_eq!(
            decode(0xEB02_003F),
            Some(Instr::AddSubShifted {
                sf: true,
                sub: true,
                set_flags: true,
                rd: 31,
                rn: 1,
                rm: 2,
                shift: ShiftType::Lsl,
                amount: 0
            })
        );
        // shift=ROR é reservado
        assert_eq!(decode(0x8BC2_0020), None);
        // imm6 >= 32 com sf=0 é reservado: add w0, w1, w2, lsl #32
        assert_eq!(decode(0x0B02_8020), None);
    }

    #[test]
    fn branches_imm() {
        // b #8
        assert_eq!(
            decode(0x1400_0002),
            Some(Instr::B {
                link: false,
                offset: 8
            })
        );
        // b #-4
        assert_eq!(
            decode(0x17FF_FFFF),
            Some(Instr::B {
                link: false,
                offset: -4
            })
        );
        // bl #16
        assert_eq!(
            decode(0x9400_0004),
            Some(Instr::B {
                link: true,
                offset: 16
            })
        );
        // limites: imm26 = 0x2000000 → -128 MiB
        assert_eq!(
            decode(0x1600_0000),
            Some(Instr::B {
                link: false,
                offset: -(128 << 20)
            })
        );
    }

    #[test]
    fn branches_reg() {
        use BranchRegKind::*;
        // ret, ret x5, br x3, blr x4
        assert_eq!(
            decode(0xD65F_03C0),
            Some(Instr::BranchReg { kind: Ret, rn: 30 })
        );
        assert_eq!(
            decode(0xD65F_00A0),
            Some(Instr::BranchReg { kind: Ret, rn: 5 })
        );
        assert_eq!(
            decode(0xD61F_0060),
            Some(Instr::BranchReg { kind: Br, rn: 3 })
        );
        assert_eq!(
            decode(0xD63F_0080),
            Some(Instr::BranchReg { kind: Blr, rn: 4 })
        );
        // RETAA (PAC, ARMv8.3) não é aceito como RET: bits 11..10 != 0
        assert_eq!(decode(0xD65F_0BFF), None);
    }

    #[test]
    fn load_store() {
        use AddrMode::*;
        let ls = |load, size, rt, addr| {
            Some(Instr::LoadStore {
                load,
                size,
                rt,
                addr,
            })
        };
        // ldr x0, [x1, #8]
        assert_eq!(
            decode(0xF940_0420),
            ls(true, 8, 0, Offset { rn: 1, imm: 8 })
        );
        // ldr w0, [x1, #4]
        assert_eq!(
            decode(0xB940_0420),
            ls(true, 4, 0, Offset { rn: 1, imm: 4 })
        );
        // str x2, [sp, #16]
        assert_eq!(
            decode(0xF900_0BE2),
            ls(false, 8, 2, Offset { rn: 31, imm: 16 })
        );
        // ldr x0, [x1, #8]!
        assert_eq!(
            decode(0xF840_8C20),
            ls(true, 8, 0, PreIndex { rn: 1, imm: 8 })
        );
        // ldr x0, [x1], #-8
        assert_eq!(
            decode(0xF85F_8420),
            ls(true, 8, 0, PostIndex { rn: 1, imm: -8 })
        );
        // str x0, [sp, #-16]!
        assert_eq!(
            decode(0xF81F_0FE0),
            ls(false, 8, 0, PreIndex { rn: 31, imm: -16 })
        );
        // str w0, [x1], #4
        assert_eq!(
            decode(0xB800_4420),
            ls(false, 4, 0, PostIndex { rn: 1, imm: 4 })
        );
        // ldur x0, [x1, #-8]
        assert_eq!(
            decode(0xF85F_8020),
            ls(true, 8, 0, Unscaled { rn: 1, imm: -8 })
        );
        // strb w0, [x1, #3]
        assert_eq!(
            decode(0x3900_0C20),
            ls(false, 1, 0, Offset { rn: 1, imm: 3 })
        );
        // ldrh w0, [x1, #6]
        assert_eq!(
            decode(0x7940_0C20),
            ls(true, 2, 0, Offset { rn: 1, imm: 6 })
        );
        // ldr x0, #8 / ldr w0, #-4 (literal)
        assert_eq!(decode(0x5800_0040), ls(true, 8, 0, Literal { offset: 8 }));
        assert_eq!(decode(0x18FF_FFE0), ls(true, 4, 0, Literal { offset: -4 }));
        // ldr x1, [x1], #8: writeback com Rn == Rt → rejeitado
        assert_eq!(decode(0xF840_8421), None);
        // ldr q0, [x1] (SIMD, V=1) ainda não
        assert_eq!(decode(0x3DC0_0020), None);
        // ldrsw x0, [x1] (opc=10) ainda não
        assert_eq!(decode(0xB980_0020), None);
    }

    #[test]
    fn svc() {
        assert_eq!(decode(0xD400_0001), Some(Instr::Svc { imm: 0 }));
        // svc #0x27 (svcOutputDebugString no Horizon)
        assert_eq!(decode(0xD400_04E1), Some(Instr::Svc { imm: 0x27 }));
        // hvc #0 não é SVC
        assert_eq!(decode(0xD400_0002), None);
    }

    #[test]
    fn logical() {
        // and x0, x1, #0xff
        assert_eq!(
            decode(0x9240_1C20),
            Some(Instr::LogicalImm {
                sf: true,
                op: LogicOp::And,
                rd: 0,
                rn: 1,
                imm: 0xFF
            })
        );
        // bic x0, x1, x2, lsl #8
        assert_eq!(
            decode(0x8A22_2020),
            Some(Instr::LogicalShifted {
                sf: true,
                op: LogicOp::And,
                invert: true,
                rd: 0,
                rn: 1,
                rm: 2,
                shift: ShiftType::Lsl,
                amount: 8
            })
        );
        // N=1 em 32 bits (and w0, w1, #imm) é reservado
        assert_eq!(decode(0x1240_1C20), None);
        // imms todo 1 é reservado
        assert_eq!(decode(0x9240_FC20), None);
    }

    #[test]
    fn bitfield_reserved() {
        // ubfm com sf=1 e N=0
        assert_eq!(decode(0xD33C_EC20), None);
        // ubfm w0, w1, #32, #31 (immr >= 32 em 32 bits)
        assert_eq!(decode(0x5320_7C20), None);
        // opc=11 não alocado
        assert_eq!(decode(0xF340_0000), None);
    }

    #[test]
    fn unknown_is_none() {
        assert_eq!(decode(0x0000_0000), None); // UDF #0
        assert_eq!(decode(0xFFFF_FFFF), None);
    }
}
