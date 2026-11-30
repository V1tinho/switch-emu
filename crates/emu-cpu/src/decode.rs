//! Decoder AArch64 baseado em tabela de máscara/padrão.
//!
//! Cada entrada diz: "se `insn & mask == pattern`, esta é a classe X". A
//! função da entrada extrai os campos e pode rejeitar codificações
//! reservadas (retornando `None`). O decoder só identifica a instrução;
//! a execução fica em `exec.rs`. Separar os dois deixa testar cada um à parte.
//!
//! Os padrões vêm do ARM ARM (DDI 0487), capítulo C4 "A64 Instruction Set Encoding".

use crate::alu::{ExtendType, ShiftType, decode_bit_masks};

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
    /// LDR/STR/LDRS* de um registrador inteiro.
    /// `size` em bytes (1, 2, 4, 8). Rt=31 é ZR. `ext` só importa em loads.
    LoadStore {
        load: bool,
        size: u8,
        ext: LoadExt,
        rt: u8,
        addr: AddrMode,
    },
    /// LDP/STP/LDPSW (e LDNP/STNP, que aqui são iguais). `size` = 4 ou 8.
    LoadStorePair {
        load: bool,
        size: u8,
        ext: LoadExt,
        rt: u8,
        rt2: u8,
        addr: AddrMode,
    },
    /// Não faz nada: NOP, YIELD e outras dicas, e PRFM (prefetch).
    Nop,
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
    /// ADR (`Rd = PC + imm`) / ADRP (`Rd = (PC & !0xFFF) + imm * 4096`).
    Adr { page: bool, rd: u8, imm: i64 },
    /// MADD/MSUB: `Rd = Ra ± Rn * Rm` (MUL/MNEG são aliases com Ra = ZR).
    MulAdd {
        sf: bool,
        sub: bool,
        rd: u8,
        rn: u8,
        rm: u8,
        ra: u8,
    },
    /// SMADDL/SMSUBL/UMADDL/UMSUBL: `Xd = Xa ± Wn * Wm` (32x32 → 64).
    MulLong {
        signed: bool,
        sub: bool,
        rd: u8,
        rn: u8,
        rm: u8,
        ra: u8,
    },
    /// SMULH/UMULH: 64 bits altos do produto de 128 bits.
    MulHigh {
        signed: bool,
        rd: u8,
        rn: u8,
        rm: u8,
    },
    /// UDIV/SDIV. Divisão por zero dá 0 (não gera exceção no AArch64).
    Div {
        sf: bool,
        signed: bool,
        rd: u8,
        rn: u8,
        rm: u8,
    },
    /// ADD/ADDS/SUB/SUBS (extended register): Rm estendido e deslocado (0–4).
    /// Rn e (sem flags) Rd usam SP para 31.
    AddSubExt {
        sf: bool,
        sub: bool,
        set_flags: bool,
        rd: u8,
        rn: u8,
        rm: u8,
        extend: ExtendType,
        shift: u8,
    },
    /// MRS Xt, <sysreg>.
    Mrs { rt: u8, reg: SysReg },
    /// MSR <sysreg>, Xt.
    Msr { rt: u8, reg: SysReg },
    /// DMB/DSB/ISB (sem efeito num interpretador de um núcleo) e CLREX.
    Barrier { clrex: bool },
    /// DC ZVA: zera um bloco de 64 bytes (tamanho anunciado em DCZID_EL0).
    DcZva { rt: u8 },
    /// LDXR/STXR/LDAXR/STLXR (e pares), LDAR/STLR.
    /// `size` é o tamanho de cada elemento (1, 2, 4, 8). Rn=31 é SP.
    Exclusive {
        kind: ExclusiveKind,
        pair: bool,
        size: u8,
        rs: u8,
        rt: u8,
        rt2: u8,
        rn: u8,
    },
    /// RBIT/REV16/REV32/REV/CLZ/CLS.
    DataProc1 {
        sf: bool,
        op: DataProc1Op,
        rd: u8,
        rn: u8,
    },
    /// ADC/ADCS/SBC/SBCS: soma/subtração com o carry atual.
    AddSubCarry {
        sf: bool,
        sub: bool,
        set_flags: bool,
        rd: u8,
        rn: u8,
        rm: u8,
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
    /// `[Rn, Rm{, extend {#shift}}]`: offset em registrador, estendido e deslocado.
    RegOffset {
        rn: u8,
        rm: u8,
        extend: ExtendType,
        shift: u8,
    },
}

/// Como um load preenche o registrador destino.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LoadExt {
    /// LDR/LDRB/LDRH: estende com zeros.
    Zero,
    /// LDRSB/LDRSH para Wt: estende o sinal até 32 bits e zera os 32 altos.
    SignW,
    /// LDRSB/LDRSH/LDRSW para Xt: estende o sinal até 64 bits.
    SignX,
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

/// Registradores de sistema acessíveis em EL0 que o emulador conhece.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SysReg {
    TpidrEl0,
    TpidrroEl0,
    CntfrqEl0,
    CntpctEl0,
    CntvctEl0,
    Fpcr,
    Fpsr,
    Nzcv,
    DczidEl0,
    CtrEl0,
}

/// Chave de 15 bits (o0:op1:CRn:CRm:op2) de MRS/MSR, com op0 = 2 + o0.
const fn sysreg_key(op0: u32, op1: u32, crn: u32, crm: u32, op2: u32) -> u32 {
    ((op0 - 2) << 14) | (op1 << 11) | (crn << 7) | (crm << 3) | op2
}

impl SysReg {
    fn from_key(k: u32) -> Option<Self> {
        const TPIDR: u32 = sysreg_key(3, 3, 13, 0, 2);
        const TPIDRRO: u32 = sysreg_key(3, 3, 13, 0, 3);
        const CNTFRQ: u32 = sysreg_key(3, 3, 14, 0, 0);
        const CNTPCT: u32 = sysreg_key(3, 3, 14, 0, 1);
        const CNTVCT: u32 = sysreg_key(3, 3, 14, 0, 2);
        const FPCR: u32 = sysreg_key(3, 3, 4, 4, 0);
        const FPSR: u32 = sysreg_key(3, 3, 4, 4, 1);
        const NZCV: u32 = sysreg_key(3, 3, 4, 2, 0);
        const DCZID: u32 = sysreg_key(3, 3, 0, 0, 7);
        const CTR: u32 = sysreg_key(3, 3, 0, 0, 1);
        Some(match k {
            TPIDR => Self::TpidrEl0,
            TPIDRRO => Self::TpidrroEl0,
            CNTFRQ => Self::CntfrqEl0,
            CNTPCT => Self::CntpctEl0,
            CNTVCT => Self::CntvctEl0,
            FPCR => Self::Fpcr,
            FPSR => Self::Fpsr,
            NZCV => Self::Nzcv,
            DCZID => Self::DczidEl0,
            CTR => Self::CtrEl0,
            _ => return None,
        })
    }

    /// EL0 pode escrever neste registrador?
    fn writable(self) -> bool {
        matches!(self, Self::TpidrEl0 | Self::Fpcr | Self::Fpsr | Self::Nzcv)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExclusiveKind {
    /// LDXR/LDAXR: lê e marca o monitor.
    LoadExclusive,
    /// STXR/STLXR: escreve só se o monitor ainda estiver marcado; Ws = 0 (ok) ou 1.
    StoreExclusive,
    /// LDAR: load com semântica de aquisição (aqui, um load comum).
    LoadAcquire,
    /// STLR: store com semântica de liberação (aqui, um store comum).
    StoreRelease,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DataProc1Op {
    Rbit,
    Rev16,
    /// REV32 (64 bits): inverte os bytes de cada palavra de 32 bits.
    Rev32,
    /// REV: inverte todos os bytes da largura do operando.
    Rev,
    Clz,
    Cls,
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
    Entry {
        mask: 0x3F00_0000,
        pattern: 0x3900_0000,
        name: "LDR/STR (imm, unsigned offset)",
        decode: dec_ldst_uimm,
    },
    // Load/store register (imm9): size 111 0 00 opc 0 imm9 idx Rn Rt
    // idx: 00 = unscaled (LDUR/STUR), 01 = post-index, 11 = pre-index
    Entry {
        mask: 0x3F20_0C00,
        pattern: 0x3800_0000,
        name: "LDUR/STUR",
        decode: dec_ldst_imm9,
    },
    Entry {
        mask: 0x3F20_0400,
        pattern: 0x3800_0400,
        name: "LDR/STR (imm, pre/post-index)",
        decode: dec_ldst_imm9,
    },
    // Load/store register (register offset): size 111 0 00 opc 1 Rm option S 10 Rn Rt
    Entry {
        mask: 0x3F20_0C00,
        pattern: 0x3820_0800,
        name: "LDR/STR (register offset)",
        decode: dec_ldst_regoff,
    },
    // Load register (literal): opc 011 V=0 00 imm19 Rt
    // opc: 00 LDR Wt, 01 LDR Xt, 10 LDRSW, 11 PRFM
    Entry {
        mask: 0x3F00_0000,
        pattern: 0x1800_0000,
        name: "LDR (literal)",
        decode: dec_ldr_literal,
    },
    // Load/store pair: opc 101 V=0 0 idx L imm7 Rt2 Rn Rt
    // idx: 00 no-allocate (LDNP/STNP), 01 post, 10 offset, 11 pre
    Entry {
        mask: 0x3E00_0000,
        pattern: 0x2800_0000,
        name: "LDP/STP",
        decode: dec_ldst_pair,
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
    // C4.1.92 PC-rel. addressing: op immlo 10000 immhi Rd
    Entry {
        mask: 0x1F00_0000,
        pattern: 0x1000_0000,
        name: "ADR/ADRP",
        decode: |insn| {
            let imm = sign_extend((bits(insn, 5, 19) << 2) | bits(insn, 29, 2), 21);
            Some(Instr::Adr {
                page: bit(insn, 31),
                rd: reg(insn, 0),
                imm,
            })
        },
    },
    // C4.1.90 Hints: 11010101 00000011 0010 CRm op2 11111
    // NOP, YIELD, WFE, WFI, SEV... e também as dicas de PAC/BTI, que no
    // ARMv8.0 (Cortex-A57) não fazem nada.
    Entry {
        mask: 0xFFFF_F01F,
        pattern: 0xD503_201F,
        name: "HINT (NOP)",
        decode: |_| Some(Instr::Nop),
    },
    // C4.1.95 Data-processing (3 source): sf op54 11011 op31 Rm o0 Ra Rn Rd
    Entry {
        mask: 0x7FE0_0000,
        pattern: 0x1B00_0000,
        name: "MADD/MSUB",
        decode: |insn| {
            Some(Instr::MulAdd {
                sf: bit(insn, 31),
                sub: bit(insn, 15),
                rd: reg(insn, 0),
                rn: reg(insn, 5),
                rm: reg(insn, 16),
                ra: reg(insn, 10),
            })
        },
    },
    Entry {
        mask: 0xFF60_0000,
        pattern: 0x9B20_0000,
        name: "SMADDL/SMSUBL/UMADDL/UMSUBL",
        decode: |insn| {
            Some(Instr::MulLong {
                signed: !bit(insn, 23),
                sub: bit(insn, 15),
                rd: reg(insn, 0),
                rn: reg(insn, 5),
                rm: reg(insn, 16),
                ra: reg(insn, 10),
            })
        },
    },
    Entry {
        mask: 0xFF60_8000,
        pattern: 0x9B40_0000,
        name: "SMULH/UMULH",
        decode: |insn| {
            Some(Instr::MulHigh {
                signed: !bit(insn, 23),
                rd: reg(insn, 0),
                rn: reg(insn, 5),
                rm: reg(insn, 16),
            })
        },
    },
    // C4.1.95 Data-processing (2 source), divisão: sf 0 0 11010110 Rm 00001 o1 Rn Rd
    Entry {
        mask: 0x7FE0_F800,
        pattern: 0x1AC0_0800,
        name: "UDIV/SDIV",
        decode: |insn| {
            Some(Instr::Div {
                sf: bit(insn, 31),
                signed: bit(insn, 10),
                rd: reg(insn, 0),
                rn: reg(insn, 5),
                rm: reg(insn, 16),
            })
        },
    },
    // C4.1.95 Add/subtract (extended register): sf op S 01011 00 1 Rm option imm3 Rn Rd
    Entry {
        mask: 0x1FE0_0000,
        pattern: 0x0B20_0000,
        name: "ADD/SUB (extended reg)",
        decode: |insn| {
            let shift = bits(insn, 10, 3);
            if shift > 4 {
                return None;
            }
            Some(Instr::AddSubExt {
                sf: bit(insn, 31),
                sub: bit(insn, 30),
                set_flags: bit(insn, 29),
                rd: reg(insn, 0),
                rn: reg(insn, 5),
                rm: reg(insn, 16),
                extend: ExtendType::from_bits(bits(insn, 13, 3)),
                shift: shift as u8,
            })
        },
    },
    // C4.1.90 System register move: 1101010100 L 1 o0 op1 CRn CRm op2 Rt
    Entry {
        mask: 0xFFF0_0000,
        pattern: 0xD530_0000,
        name: "MRS",
        decode: |insn| {
            Some(Instr::Mrs {
                rt: reg(insn, 0),
                reg: SysReg::from_key(bits(insn, 5, 15))?,
            })
        },
    },
    Entry {
        mask: 0xFFF0_0000,
        pattern: 0xD510_0000,
        name: "MSR (registrador)",
        decode: |insn| {
            let sysreg = SysReg::from_key(bits(insn, 5, 15))?;
            sysreg.writable().then_some(Instr::Msr {
                rt: reg(insn, 0),
                reg: sysreg,
            })
        },
    },
    // C4.1.90 Barriers: 11010101 00000011 0011 CRm op2 11111
    Entry {
        mask: 0xFFFF_F01F,
        pattern: 0xD503_301F,
        name: "CLREX/DSB/DMB/ISB",
        decode: |insn| match bits(insn, 5, 3) {
            0b010 => Some(Instr::Barrier { clrex: true }),
            0b100..=0b110 => Some(Instr::Barrier { clrex: false }),
            _ => None,
        },
    },
    // C4.1.90 SYS: 1101010100 0 01 op1 CRn CRm op2 Rt (DC/IC de manutenção de cache)
    Entry {
        mask: 0xFFF8_0000,
        pattern: 0xD508_0000,
        name: "SYS (DC/IC)",
        decode: |insn| {
            // DC ZVA = op1 3, CRn 7, CRm 4, op2 1. O resto (limpeza/invalidação
            // de cache) não tem efeito observável num interpretador.
            if bits(insn, 5, 14) == (3 << 11) | (7 << 7) | (4 << 3) | 1 {
                Some(Instr::DcZva { rt: reg(insn, 0) })
            } else {
                Some(Instr::Nop)
            }
        },
    },
    // C4.1.94 Load/store exclusive e ordered: size 001000 o2 L o1 Rs o0 Rt2 Rn Rt
    Entry {
        mask: 0x3F00_0000,
        pattern: 0x0800_0000,
        name: "LDXR/STXR/LDAR/STLR",
        decode: dec_exclusive,
    },
    // C4.1.95 Data-processing (1 source): sf 1 0 11010110 00000 opcode Rn Rd
    Entry {
        mask: 0x7FFF_0000,
        pattern: 0x5AC0_0000,
        name: "RBIT/REV/CLZ/CLS",
        decode: |insn| {
            let sf = bit(insn, 31);
            let op = match (bits(insn, 10, 6), sf) {
                (0, _) => DataProc1Op::Rbit,
                (1, _) => DataProc1Op::Rev16,
                (2, true) => DataProc1Op::Rev32,
                (2, false) | (3, true) => DataProc1Op::Rev,
                (4, _) => DataProc1Op::Clz,
                (5, _) => DataProc1Op::Cls,
                _ => return None,
            };
            Some(Instr::DataProc1 {
                sf,
                op,
                rd: reg(insn, 0),
                rn: reg(insn, 5),
            })
        },
    },
    // C4.1.95 Add/subtract (with carry): sf op S 11010000 Rm 000000 Rn Rd
    Entry {
        mask: 0x1FE0_FC00,
        pattern: 0x1A00_0000,
        name: "ADC/SBC",
        decode: |insn| {
            Some(Instr::AddSubCarry {
                sf: bit(insn, 31),
                sub: bit(insn, 30),
                set_flags: bit(insn, 29),
                rd: reg(insn, 0),
                rn: reg(insn, 5),
                rm: reg(insn, 16),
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

/// Interpreta `size:opc` dos loads/stores de um registrador (inteiro).
/// `Err(())` = codificação não alocada; `Ok(None)` = PRFM (prefetch).
fn ldst_op(size: u32, opc: u32) -> Result<Option<(bool, LoadExt)>, ()> {
    match (opc, size) {
        (0, _) => Ok(Some((false, LoadExt::Zero))),
        (1, _) => Ok(Some((true, LoadExt::Zero))),
        (2, 3) => Ok(None),
        (2, _) => Ok(Some((true, LoadExt::SignX))),
        (3, 0 | 1) => Ok(Some((true, LoadExt::SignW))),
        _ => Err(()),
    }
}

fn mk_ldst(insn: u32, addr: AddrMode) -> Option<Instr> {
    let size = bits(insn, 30, 2);
    let rt = reg(insn, 0);
    let Some((load, ext)) = ldst_op(size, bits(insn, 22, 2)).ok()? else {
        // PRFM: dica de cache. Com writeback não existe.
        return match addr {
            AddrMode::PreIndex { .. } | AddrMode::PostIndex { .. } => None,
            _ => Some(Instr::Nop),
        };
    };
    // Writeback com Rn == Rt (Rn != SP) é CONSTRAINED UNPREDICTABLE;
    // escolhemos a opção permitida "UNDEFINED".
    if let AddrMode::PreIndex { rn, .. } | AddrMode::PostIndex { rn, .. } = addr
        && rn == rt
        && rn != 31
    {
        return None;
    }
    Some(Instr::LoadStore {
        load,
        size: 1 << size,
        ext,
        rt,
        addr,
    })
}

fn dec_ldst_uimm(insn: u32) -> Option<Instr> {
    let scale = bits(insn, 30, 2);
    let addr = AddrMode::Offset {
        rn: reg(insn, 5),
        imm: (bits(insn, 10, 12) as u64) << scale,
    };
    mk_ldst(insn, addr)
}

fn dec_ldst_imm9(insn: u32) -> Option<Instr> {
    let rn = reg(insn, 5);
    let imm = sign_extend(bits(insn, 12, 9), 9);
    let addr = match bits(insn, 10, 2) {
        0b00 => AddrMode::Unscaled { rn, imm },
        0b01 => AddrMode::PostIndex { rn, imm },
        0b11 => AddrMode::PreIndex { rn, imm },
        _ => return None, // 10 = LDTR/STTR (não privilegiado), ainda não
    };
    mk_ldst(insn, addr)
}

fn dec_ldst_regoff(insn: u32) -> Option<Instr> {
    let option = bits(insn, 13, 3);
    if option & 0b010 == 0 {
        return None; // só UXTW, LSL (UXTX), SXTW e SXTX são válidos
    }
    let addr = AddrMode::RegOffset {
        rn: reg(insn, 5),
        rm: reg(insn, 16),
        extend: ExtendType::from_bits(option),
        shift: if bit(insn, 12) {
            bits(insn, 30, 2) as u8
        } else {
            0
        },
    };
    mk_ldst(insn, addr)
}

fn dec_ldr_literal(insn: u32) -> Option<Instr> {
    let (size, ext) = match bits(insn, 30, 2) {
        0 => (4, LoadExt::Zero),
        1 => (8, LoadExt::Zero),
        2 => (4, LoadExt::SignX),
        _ => return Some(Instr::Nop), // PRFM (literal)
    };
    Some(Instr::LoadStore {
        load: true,
        size,
        ext,
        rt: reg(insn, 0),
        addr: AddrMode::Literal {
            offset: sign_extend(bits(insn, 5, 19), 19) * 4,
        },
    })
}

fn dec_ldst_pair(insn: u32) -> Option<Instr> {
    let load = bit(insn, 22);
    let (size, ext) = match bits(insn, 30, 2) {
        0 => (4u8, LoadExt::Zero),
        1 if load => (4, LoadExt::SignX), // LDPSW (com L=0 seria STGP, MTE)
        2 => (8, LoadExt::Zero),
        _ => return None,
    };
    let (rt, rt2, rn) = (reg(insn, 0), reg(insn, 10), reg(insn, 5));
    let imm = sign_extend(bits(insn, 15, 7), 7) * size as i64;
    let addr = match bits(insn, 23, 2) {
        0b00 | 0b10 => AddrMode::Unscaled { rn, imm },
        0b01 => AddrMode::PostIndex { rn, imm },
        _ => AddrMode::PreIndex { rn, imm },
    };
    // CONSTRAINED UNPREDICTABLE → UNDEFINED: load com Rt == Rt2, ou
    // writeback com a base igual a um dos registradores transferidos.
    let writeback = matches!(addr, AddrMode::PreIndex { .. } | AddrMode::PostIndex { .. });
    if (load && rt == rt2) || (writeback && rn != 31 && (rn == rt || rn == rt2)) {
        return None;
    }
    Some(Instr::LoadStorePair {
        load,
        size,
        ext,
        rt,
        rt2,
        addr,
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

fn dec_exclusive(insn: u32) -> Option<Instr> {
    let (o2, load, o1, o0) = (bit(insn, 23), bit(insn, 22), bit(insn, 21), bit(insn, 15));
    let size_bits = bits(insn, 30, 2);
    let (kind, pair, size) = match (o2, o1) {
        // LDXR/LDAXR/STXR/STLXR
        (false, false) => {
            let k = if load {
                ExclusiveKind::LoadExclusive
            } else {
                ExclusiveKind::StoreExclusive
            };
            (k, false, 1u8 << size_bits)
        }
        // LDXP/LDAXP/STXP/STLXP: só elementos de 32 ou 64 bits
        (false, true) if size_bits >= 2 => {
            let k = if load {
                ExclusiveKind::LoadExclusive
            } else {
                ExclusiveKind::StoreExclusive
            };
            (k, true, 1u8 << size_bits)
        }
        // LDAR/STLR (o0 = 1). Com o0 = 0 são LDLAR/STLLR (ARMv8.1).
        (true, false) if o0 => {
            let k = if load {
                ExclusiveKind::LoadAcquire
            } else {
                ExclusiveKind::StoreRelease
            };
            (k, false, 1u8 << size_bits)
        }
        // CAS/CASP e o resto são ARMv8.1+, que o Cortex-A57 não tem.
        _ => return None,
    };
    Some(Instr::Exclusive {
        kind,
        pair,
        size,
        rs: reg(insn, 16),
        rt: reg(insn, 0),
        rt2: reg(insn, 10),
        rn: reg(insn, 5),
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
                ext: LoadExt::Zero,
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
        // ldrsw x0, [x1, #4]
        assert_eq!(
            decode(0xB980_0420),
            Some(Instr::LoadStore {
                load: true,
                size: 4,
                ext: LoadExt::SignX,
                rt: 0,
                addr: Offset { rn: 1, imm: 4 }
            })
        );
        // ldr w0, [x1, w2, sxtw #2]
        assert_eq!(
            decode(0xB862_D820),
            ls(
                true,
                4,
                0,
                RegOffset {
                    rn: 1,
                    rm: 2,
                    extend: ExtendType::Sxtw,
                    shift: 2
                }
            )
        );
        // prfm pldl1keep, [x0] vira NOP
        assert_eq!(decode(0xF980_0000), Some(Instr::Nop));
        // ldrsw com opc=11 não alocado
        assert_eq!(decode(0xB9C0_0020), None);
        // register offset com option=000 (UXTB) não alocado
        assert_eq!(decode(0xF862_0820), None);
    }

    #[test]
    fn pairs() {
        use AddrMode::*;
        // stp x29, x30, [sp, #-16]!
        assert_eq!(
            decode(0xA9BF_7BFD),
            Some(Instr::LoadStorePair {
                load: false,
                size: 8,
                ext: LoadExt::Zero,
                rt: 29,
                rt2: 30,
                addr: PreIndex { rn: 31, imm: -16 }
            })
        );
        // ldpsw x0, x1, [x2, #8]
        assert_eq!(
            decode(0x6941_0440),
            Some(Instr::LoadStorePair {
                load: true,
                size: 4,
                ext: LoadExt::SignX,
                rt: 0,
                rt2: 1,
                addr: Unscaled { rn: 2, imm: 8 }
            })
        );
        // ldp x0, x0, [x1]: Rt == Rt2 em load → rejeitado
        assert_eq!(decode(0xA940_0020), None);
        // stp x0, x1, [x0, #16]!: writeback com Rn == Rt → rejeitado
        assert_eq!(decode(0xA981_0400), None);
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
