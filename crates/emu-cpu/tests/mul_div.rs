//! MUL/MADD/MSUB/MNEG, SMULL/UMADDL/SMSUBL, SMULH/UMULH, UDIV/SDIV,
//! ADD/SUB (extended register).
//! Codificações geradas com `llvm-mc -triple=aarch64 -show-encoding`.

mod common;
use common::*;
use emu_cpu::Nzcv;

fn op(insn: u32, x1: u64, x2: u64, x3: u64) -> u64 {
    run1(insn, |c, _| {
        c.regs[1] = x1;
        c.regs[2] = x2;
        c.regs[3] = x3;
    })
    .0
    .x(0)
}

#[test]
fn mul_family() {
    assert_eq!(op(0x9B02_7C20, 6, 7, 0), 42); // mul x0, x1, x2
    assert_eq!(op(0x9B02_7C20, u64::MAX, 2, 0), u64::MAX - 1); // mod 2^64
    assert_eq!(op(0x1B02_0C20, 0x1_0000, 0x1_0000, 5), 5); // madd w0: 2^32 trunca
    assert_eq!(op(0x9B02_8C20, 3, 4, 100), 88); // msub x0, x1, x2, x3
    assert_eq!(op(0x9B02_FC20, 3, 4, 0), -12i64 as u64); // mneg x0, x1, x2
}

#[test]
fn long_multiplies() {
    // smull x0, w1, w2: -2 * 3 em 32 bits estendidos
    assert_eq!(op(0x9B22_7C20, 0xFFFF_FFFE, 3, 0), -6i64 as u64);
    // umaddl x0, w1, w2, x3: 0xFFFFFFFF * 2 + 1
    assert_eq!(op(0x9BA2_0C20, 0xFFFF_FFFF, 2, 1), 0x1_FFFF_FFFF);
    // smsubl x0, w1, w2, x3: 10 - (-1 * 5) = 15
    assert_eq!(op(0x9B22_8C20, 0xFFFF_FFFF, 5, 10), 15);
}

#[test]
fn multiply_high() {
    // umulh x0, x1, x2: (2^64 - 1)^2 >> 64 = 2^64 - 2
    assert_eq!(op(0x9BC2_7C20, u64::MAX, u64::MAX, 0), u64::MAX - 1);
    // smulh x0, x1, x2: (-1) * (-1) = 1 → alto = 0
    assert_eq!(op(0x9B42_7C20, u64::MAX, u64::MAX, 0), 0);
    // smulh: -2^63 * 2 = -2^64 → alto = -1
    assert_eq!(op(0x9B42_7C20, 1 << 63, 2, 0), u64::MAX);
}

#[test]
fn division() {
    assert_eq!(op(0x9AC2_0820, 100, 7, 0), 14); // udiv x0, x1, x2
    assert_eq!(op(0x9AC2_0820, 100, 0, 0), 0); // divisão por zero → 0
    assert_eq!(
        op(0x1AC2_0C20, -100i32 as u32 as u64, 7, 0),
        -14i32 as u32 as u64
    ); // sdiv w0
    // sdiv w0: i32::MIN / -1 = i32::MIN (sem trap)
    assert_eq!(op(0x1AC2_0C20, 0x8000_0000, 0xFFFF_FFFF, 0), 0x8000_0000);
    assert_eq!(op(0x1AC2_0C20, 5, 0, 0), 0);
}

#[test]
fn extended_register() {
    // add x0, x1, w2, uxtw
    assert_eq!(op(0x8B22_4020, 10, 0xFFFF_FFFF_0000_0005, 0), 15);
    // sub x0, x1, w2, sxtw #3: 100 - (-1 * 8)
    assert_eq!(op(0xCB22_CC20, 100, 0xFFFF_FFFF, 0), 108);
    // adds w0, w1, w2, uxtb
    assert_eq!(op(0x2B22_0020, 1, 0x1FF, 0), 0x100);
}

#[test]
fn extended_register_uses_sp() {
    // add x0, sp, x2, lsl #2
    let (cpu, _) = run1(0x8B22_6BE0, |c, _| {
        c.sp = 0x1000;
        c.regs[2] = 4;
    });
    assert_eq!(cpu.x(0), 0x1010);
    // add sp, sp, x1
    let (cpu, _) = run1(0x8B21_63FF, |c, _| {
        c.sp = 0x1000;
        c.regs[1] = 0x20;
    });
    assert_eq!(cpu.sp, 0x1020);
    // cmp x1, w2, sxth: 5 - (-1) → flags de 6 (nenhuma) com C=0 (empréstimo)
    let (cpu, _) = run1(0xEB22_A03F, |c, _| {
        c.regs[1] = 5;
        c.regs[2] = 0xFFFF;
    });
    assert_eq!(cpu.nzcv, Nzcv::from_nibble(0b0000));
}
