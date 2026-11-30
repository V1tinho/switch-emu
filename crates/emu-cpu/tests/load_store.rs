//! LDR/STR: offset sem sinal, unscaled, pré/pós-índice, literal, tamanhos 1/2/4/8.

mod common;
use common::*;
use emu_cpu::{Access, Bus, Exception};

const DATA: u64 = BASE + 0x800;

#[test]
fn ldr_unsigned_offset() {
    // ldr x0, [x1, #8]
    let (cpu, _) = run1(0xF940_0420, |c, m| {
        c.regs[1] = DATA;
        m.write_uint(DATA + 8, 8, 0x1122_3344_5566_7788).unwrap();
    });
    assert_eq!(cpu.x(0), 0x1122_3344_5566_7788);
    assert_eq!(cpu.x(1), DATA, "sem writeback");
    assert_eq!(cpu.pc, BASE + 4);
}

#[test]
fn ldr_w_zero_extends() {
    // ldr w0, [x1, #4]
    let (cpu, _) = run1(0xB940_0420, |c, m| {
        c.regs[0] = u64::MAX;
        c.regs[1] = DATA;
        m.write_uint(DATA + 4, 8, 0xFFFF_FFFF_8000_0001).unwrap();
    });
    assert_eq!(cpu.x(0), 0x8000_0001);
}

#[test]
fn str_to_sp_offset() {
    // str x2, [sp, #16]
    let (cpu, mut mem) = run1(0xF900_0BE2, |c, _| {
        c.sp = DATA;
        c.regs[2] = 0xDEAD_BEEF_CAFE_F00D;
    });
    assert_eq!(mem.read_uint(DATA + 16, 8).unwrap(), 0xDEAD_BEEF_CAFE_F00D);
    assert_eq!(cpu.sp, DATA);
}

#[test]
fn str_w_writes_only_4_bytes() {
    // str w2, [x3, #12]
    let (_, mut mem) = run1(0xB900_0C62, |c, m| {
        c.regs[2] = 0xAAAA_AAAA_1234_5678;
        c.regs[3] = DATA;
        m.write_uint(DATA + 12, 8, u64::MAX).unwrap();
    });
    assert_eq!(mem.read_uint(DATA + 12, 8).unwrap(), 0xFFFF_FFFF_1234_5678);
}

#[test]
fn byte_and_halfword() {
    // strb w0, [x1, #3]
    let (_, mut mem) = run1(0x3900_0C20, |c, _| {
        c.regs[0] = 0x1FF;
        c.regs[1] = DATA;
    });
    assert_eq!(mem.read_uint(DATA + 3, 2).unwrap(), 0x00FF);
    // ldrh w0, [x1, #6]
    let (cpu, _) = run1(0x7940_0C20, |c, m| {
        c.regs[1] = DATA;
        m.write_uint(DATA + 6, 4, 0xABCD_8765).unwrap();
    });
    assert_eq!(cpu.x(0), 0x8765);
}

#[test]
fn pre_index_writes_back() {
    // ldr x0, [x1, #8]!
    let (cpu, _) = run1(0xF840_8C20, |c, m| {
        c.regs[1] = DATA;
        m.write_uint(DATA + 8, 8, 77).unwrap();
    });
    assert_eq!(cpu.x(0), 77);
    assert_eq!(cpu.x(1), DATA + 8);
}

#[test]
fn post_index_writes_back() {
    // ldr x0, [x1], #-8
    let (cpu, _) = run1(0xF85F_8420, |c, m| {
        c.regs[1] = DATA;
        m.write_uint(DATA, 8, 55).unwrap();
    });
    assert_eq!(cpu.x(0), 55);
    assert_eq!(cpu.x(1), DATA - 8);
    // str w0, [x1], #4
    let (cpu, mut mem) = run1(0xB800_4420, |c, _| {
        c.regs[0] = 0x4242;
        c.regs[1] = DATA;
    });
    assert_eq!(mem.read_uint(DATA, 4).unwrap(), 0x4242);
    assert_eq!(cpu.x(1), DATA + 4);
}

#[test]
fn push_with_sp_pre_index() {
    // str x0, [sp, #-16]!  (o "push" típico de prólogo)
    let (cpu, mut mem) = run1(0xF81F_0FE0, |c, _| {
        c.sp = DATA;
        c.regs[0] = 99;
    });
    assert_eq!(cpu.sp, DATA - 16);
    assert_eq!(mem.read_uint(DATA - 16, 8).unwrap(), 99);
}

#[test]
fn ldur_negative_offset() {
    // ldur x0, [x1, #-8]
    let (cpu, _) = run1(0xF85F_8020, |c, m| {
        c.regs[1] = DATA;
        m.write_uint(DATA - 8, 8, 1234).unwrap();
    });
    assert_eq!(cpu.x(0), 1234);
    assert_eq!(cpu.x(1), DATA);
}

#[test]
fn ldr_literal_is_pc_relative() {
    // 0x0: ldr x0, #8   → lê BASE + 8
    // 0x4: (qualquer coisa)
    // 0x8: .quad 0x0123456789abcdef
    let code = [0x5800_0040, 0xD503_201F, 0x89AB_CDEF, 0x0123_4567];
    let (mut cpu, mut mem) = setup(&code);
    steps(&mut cpu, &mut mem, 1);
    assert_eq!(cpu.x(0), 0x0123_4567_89AB_CDEF);
}

#[test]
fn str_from_xzr_writes_zero() {
    // str xzr, [x1]  → grava zero
    let (_, mut mem) = run1(0xF900_003F, |c, m| {
        c.regs[1] = DATA;
        m.write_uint(DATA, 8, u64::MAX).unwrap();
    });
    assert_eq!(mem.read_uint(DATA, 8).unwrap(), 0);
}

#[test]
fn fault_leaves_registers_untouched() {
    // ldr x0, [x1, #8]! com x1 fora da memória
    let e = step_err(0xF840_8C20, |c, _| c.regs[1] = 0x10);
    match e {
        Exception::Memory { pc, fault } => {
            assert_eq!(pc, BASE);
            assert_eq!(fault.addr, 0x18);
            assert_eq!(fault.access, Access::Read);
        }
        other => panic!("esperava fault, veio {other:?}"),
    }
    // E o registrador base não pode ter sido alterado pelo writeback:
    let (mut cpu, mut mem) = setup(&[0xF840_8C20]);
    cpu.regs[1] = 0x10;
    assert!(cpu.step(&mut mem).is_err());
    assert_eq!(cpu.x(1), 0x10);
}

#[test]
fn store_fault_is_write_access() {
    // str x2, [sp, #16] com SP inválido
    let e = step_err(0xF900_0BE2, |c, _| c.sp = 0);
    assert!(matches!(e, Exception::Memory { fault, .. } if fault.access == Access::Write));
}
