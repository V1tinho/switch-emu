//! AND/ORR/EOR/BIC/ORN/EON/ANDS/BICS (imediato e registrador).
//! Codificações geradas com `llvm-mc -triple=aarch64 -show-encoding`.

mod common;
use common::*;
use emu_cpu::Nzcv;

fn two(insn: u32, a: u64, b: u64) -> emu_cpu::Cpu {
    run1(insn, |c, _| {
        c.regs[1] = a;
        c.regs[2] = b;
    })
    .0
}

#[test]
fn shifted_register_ops() {
    // and x0, x1, x2
    assert_eq!(two(0x8A02_0020, 0xF0F0, 0xFF00).x(0), 0xF000);
    // mov x0, x2 (orr x0, xzr, x2)
    assert_eq!(two(0xAA02_03E0, 0, 0x1234).x(0), 0x1234);
    // bic x0, x1, x2, lsl #8
    assert_eq!(two(0x8A22_2020, 0xFFFF, 0x0F).x(0), 0xF0FF);
    // orn w0, w1, w2: alto zerado
    assert_eq!(two(0x2A22_0020, 0, 0xFFFF_0000).x(0), 0x0000_FFFF);
    // eon x0, x1, x2
    assert_eq!(two(0xCA22_0020, 0xFF, 0x0F).x(0), !0xF0u64);
}

#[test]
fn eor_with_ror() {
    // eor w5, w6, w7, ror #4
    let (cpu, _) = run1(0x4AC7_10C5, |c, _| {
        c.regs[6] = 0;
        c.regs[7] = 0x1;
    });
    assert_eq!(cpu.x(5), 0x1000_0000);
}

#[test]
fn ands_and_bics_flags() {
    // ands x0, x1, x2: resultado negativo → N=1, C e V zerados
    let (cpu, _) = run1(0xEA02_0020, |c, _| {
        c.regs[1] = u64::MAX;
        c.regs[2] = 1 << 63;
        c.nzcv = Nzcv {
            n: false,
            z: false,
            c: true,
            v: true,
        };
    });
    assert_eq!(cpu.x(0), 1 << 63);
    assert_eq!(
        cpu.nzcv,
        Nzcv {
            n: true,
            z: false,
            c: false,
            v: false
        }
    );
    // bics w0, w1, w2 → 0 → Z=1
    let (cpu, _) = run1(0x6A22_0020, |c, _| {
        c.regs[1] = 0xF;
        c.regs[2] = 0xF;
    });
    assert_eq!(cpu.x(0), 0);
    assert!(cpu.nzcv.z);
}

#[test]
fn immediate_ops() {
    // and x0, x1, #0xff
    assert_eq!(two(0x9240_1C20, 0x1234, 0).x(0), 0x34);
    // mov w0, #0x55555555 (orr w0, wzr, #...)
    assert_eq!(two(0x3200_F3E0, 0, 0).x(0), 0x5555_5555);
    // eor x0, x1, #0xfffffffffffffffe
    assert_eq!(two(0xD27F_F820, 1, 0).x(0), u64::MAX);
    // orr x0, x1, #0x0000ffff0000ffff
    assert_eq!(two(0xB200_3C20, 0xAB << 16, 0).x(0), 0x0000_FFFF_00AB_FFFF);
}

#[test]
fn ands_imm_32_flags() {
    // ands w0, w1, #0x80000000
    let (cpu, _) = run1(0x7201_0020, |c, _| c.regs[1] = 0xFFFF_FFFF_8000_0000);
    assert_eq!(cpu.x(0), 0x8000_0000);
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
fn and_imm_can_write_sp() {
    // and sp, x1, #0xf0
    let (cpu, _) = run1(0x927C_0C3F, |c, _| c.regs[1] = 0x1FF);
    assert_eq!(cpu.sp, 0xF0);
}
