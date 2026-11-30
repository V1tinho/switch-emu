//! MOVZ e ADD/SUB. Codificações geradas com `llvm-mc -triple=aarch64 -show-encoding`.

mod common;
use common::*;
use emu_cpu::{Exception, Nzcv};

#[test]
fn movz_64_and_32() {
    // movz x0, #0x1234
    let (cpu, _) = run1(0xD282_4680, |c, _| c.regs[0] = u64::MAX);
    assert_eq!(cpu.x(0), 0x1234, "MOVZ zera os outros bits");
    assert_eq!(cpu.pc, BASE + 4);
    // movz x1, #0xbeef, lsl #16
    let (cpu, _) = run1(0xD2B7_DDE1, |_, _| {});
    assert_eq!(cpu.x(1), 0xBEEF_0000);
    // movz w2, #7, lsl #16: escrita em Wn zera os 32 bits altos
    let (cpu, _) = run1(0x52A0_00E2, |c, _| c.regs[2] = u64::MAX);
    assert_eq!(cpu.x(2), 0x7_0000);
}

#[test]
fn add_imm() {
    // add x0, x1, #4
    let (cpu, _) = run1(0x9100_1020, |c, _| c.regs[1] = 10);
    assert_eq!(cpu.x(0), 14);
    // add x0, x1, #1, lsl #12
    let (cpu, _) = run1(0x9140_0420, |c, _| c.regs[1] = 1);
    assert_eq!(cpu.x(0), 0x1001);
    // ADD sem flags não altera NZCV
    assert_eq!(cpu.nzcv, Nzcv::default());
}

#[test]
fn add_sub_imm_with_sp() {
    // add sp, sp, #16
    let (cpu, _) = run1(0x9100_43FF, |c, _| c.sp = 0x1000);
    assert_eq!(cpu.sp, 0x1010);
    // sub sp, sp, #32
    let (cpu, _) = run1(0xD100_83FF, |c, _| c.sp = 0x1000);
    assert_eq!(cpu.sp, 0x0FE0);
}

#[test]
fn sub_imm_32_wraps() {
    // sub w3, w4, #1 com w4 = 0 → 0xFFFF_FFFF (alto zerado)
    let (cpu, _) = run1(0x5100_0483, |c, _| c.regs[4] = 0xAAAA_0000_0000_0000);
    assert_eq!(cpu.x(3), 0xFFFF_FFFF);
}

#[test]
fn adds_subs_set_flags() {
    // adds x0, x1, #1 com x1 = u64::MAX → 0, Z=1 C=1
    let (cpu, _) = run1(0xB100_0420, |c, _| c.regs[1] = u64::MAX);
    assert_eq!(cpu.x(0), 0);
    assert_eq!(
        cpu.nzcv,
        Nzcv {
            n: false,
            z: true,
            c: true,
            v: false
        }
    );
    // subs x0, x1, #5 com x1 = 3 → -2, N=1 C=0
    let (cpu, _) = run1(0xF100_1420, |c, _| c.regs[1] = 3);
    assert_eq!(cpu.x(0) as i64, -2);
    assert_eq!(
        cpu.nzcv,
        Nzcv {
            n: true,
            z: false,
            c: false,
            v: false
        }
    );
}

#[test]
fn add_sub_shifted_reg() {
    // add x0, x1, x2
    let (cpu, _) = run1(0x8B02_0020, |c, _| {
        c.regs[1] = 40;
        c.regs[2] = 2;
    });
    assert_eq!(cpu.x(0), 42);
    // add x0, x1, x2, lsl #3
    let (cpu, _) = run1(0x8B02_0C20, |c, _| {
        c.regs[1] = 1;
        c.regs[2] = 5;
    });
    assert_eq!(cpu.x(0), 41);
    // sub x5, x6, x7, lsr #2
    let (cpu, _) = run1(0xCB47_08C5, |c, _| {
        c.regs[6] = 100;
        c.regs[7] = 16;
    });
    assert_eq!(cpu.x(5), 96);
    // sub w5, w6, w7, asr #31: w7 negativo → asr = -1 → w6 + 1
    let (cpu, _) = run1(0x4B87_7CC5, |c, _| {
        c.regs[6] = 9;
        c.regs[7] = 0x8000_0000;
    });
    assert_eq!(cpu.x(5), 10);
}

#[test]
fn cmp_writes_only_flags() {
    // cmp x1, x2 (subs xzr, x1, x2): registrador 31 = XZR, não SP
    let (cpu, _) = run1(0xEB02_003F, |c, _| {
        c.regs[1] = 7;
        c.regs[2] = 7;
        c.sp = 0x5000;
    });
    assert_eq!(cpu.sp, 0x5000);
    assert_eq!(
        cpu.nzcv,
        Nzcv {
            n: false,
            z: true,
            c: true,
            v: false
        }
    );
}

#[test]
fn adds_32_overflow() {
    // adds w0, w1, w2: 0x7FFFFFFF + 1 → V=1, N=1
    let (cpu, _) = run1(0x2B02_0020, |c, _| {
        c.regs[1] = 0x7FFF_FFFF;
        c.regs[2] = 1;
    });
    assert_eq!(cpu.x(0), 0x8000_0000);
    assert_eq!(
        cpu.nzcv,
        Nzcv {
            n: true,
            z: false,
            c: false,
            v: true
        }
    );
}

#[test]
fn undefined_instruction_is_exception() {
    let e = step_err(0x0000_0000, |_, _| {});
    assert_eq!(e, Exception::Undefined { pc: BASE, insn: 0 });
}

#[test]
fn fetch_outside_memory_is_fault() {
    let (mut cpu, mut mem) = setup(&[]);
    cpu.pc = 0x10;
    assert!(matches!(
        cpu.step(&mut mem),
        Err(Exception::Memory { pc: 0x10, .. })
    ));
}

#[test]
fn movn() {
    // movn x0, #0  → -1
    let (cpu, _) = run1(0x9280_0000, |_, _| {});
    assert_eq!(cpu.x(0), u64::MAX);
    // movn w1, #1, lsl #16 → !(0x10000) em 32 bits, alto zerado
    let (cpu, _) = run1(0x12A0_0021, |c, _| c.regs[1] = u64::MAX);
    assert_eq!(cpu.x(1), 0xFFFE_FFFF);
}

#[test]
fn movk_keeps_other_bits() {
    // movk x2, #0xbeef, lsl #48
    let (cpu, _) = run1(0xF2F7_DDE2, |c, _| c.regs[2] = 0x1111_2222_3333_4444);
    assert_eq!(cpu.x(2), 0xBEEF_2222_3333_4444);
    // movk w3, #0x1234: alto de X3 zerado (escrita em W)
    let (cpu, _) = run1(0x7282_4683, |c, _| c.regs[3] = 0xFFFF_FFFF_AAAA_BBBB);
    assert_eq!(cpu.x(3), 0xAAAA_1234);
}
