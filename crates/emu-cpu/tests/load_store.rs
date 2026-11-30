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

#[test]
fn signed_loads() {
    let prep = |c: &mut emu_cpu::Cpu, m: &mut emu_cpu::FlatMemory| {
        c.regs[0] = u64::MAX;
        c.regs[1] = DATA;
        m.write_uint(DATA, 8, 0x8001_8081_FFFF_FF80).unwrap();
    };
    // ldrsb w0, [x1]: 0x80 → 0xFFFFFF80, alto zerado
    assert_eq!(run1(0x39C0_0020, prep).0.x(0), 0xFFFF_FF80);
    // ldrsb x0, [x1, #1]: 0xFF → -1
    assert_eq!(run1(0x3980_0420, prep).0.x(0), u64::MAX);
    // ldrsh x0, [x1, #2]: 0xFFFF → -1
    assert_eq!(run1(0x7980_0420, prep).0.x(0), u64::MAX);
    // ldrsw x0, [x1, #4]: 0x80018081 → negativo
    assert_eq!(run1(0xB980_0420, prep).0.x(0), 0xFFFF_FFFF_8001_8081);
    // ldrsh w0, [x1], #2: pós-índice com extensão
    let (cpu, _) = run1(0x78C0_2420, prep);
    assert_eq!(cpu.x(0), 0xFFFF_FF80);
    assert_eq!(cpu.x(1), DATA + 2);
}

#[test]
fn ldrsw_literal_and_ldursw() {
    // ldrsw x0, #8
    let code = [0x9800_0040, 0xD503_201F, 0xFFFF_FFFE];
    let (mut cpu, mut mem) = setup(&code);
    steps(&mut cpu, &mut mem, 1);
    assert_eq!(cpu.x(0), -2i64 as u64);
    // ldursw x0, [x1, #-4]
    let (cpu, _) = run1(0xB89F_C020, |c, m| {
        c.regs[1] = DATA;
        m.write_uint(DATA - 4, 4, 0x8000_0000).unwrap();
    });
    assert_eq!(cpu.x(0), 0xFFFF_FFFF_8000_0000);
}

#[test]
fn register_offset() {
    // ldr x0, [x1, x2, lsl #3]
    let (cpu, _) = run1(0xF862_7820, |c, m| {
        c.regs[1] = DATA;
        c.regs[2] = 3;
        m.write_uint(DATA + 24, 8, 0xABC).unwrap();
    });
    assert_eq!(cpu.x(0), 0xABC);
    // ldr w0, [x1, w2, sxtw #2]: índice negativo
    let (cpu, _) = run1(0xB862_D820, |c, m| {
        c.regs[1] = DATA;
        c.regs[2] = 0xFFFF_FFFF; // w2 = -1
        m.write_uint(DATA - 4, 4, 77).unwrap();
    });
    assert_eq!(cpu.x(0), 77);
    // ldr x0, [x1, w2, uxtw]: ignora os 32 bits altos de x2
    let (cpu, _) = run1(0xF862_4820, |c, m| {
        c.regs[1] = DATA;
        c.regs[2] = 0xFFFF_FFFF_0000_0010;
        m.write_uint(DATA + 16, 8, 5).unwrap();
    });
    assert_eq!(cpu.x(0), 5);
    // str x0, [x1, x2]
    let (_, mut mem) = run1(0xF822_6820, |c, _| {
        c.regs[0] = 0x99;
        c.regs[1] = DATA;
        c.regs[2] = 8;
    });
    assert_eq!(mem.read_uint(DATA + 8, 8).unwrap(), 0x99);
    // strh w0, [x1, w2, uxtw #1]
    let (_, mut mem) = run1(0x7822_5820, |c, _| {
        c.regs[0] = 0x1_2345;
        c.regs[1] = DATA;
        c.regs[2] = 2;
    });
    assert_eq!(mem.read_uint(DATA + 4, 4).unwrap(), 0x2345);
    // ldrb w0, [x1, x2]
    let (cpu, _) = run1(0x3862_6820, |c, m| {
        c.regs[1] = DATA;
        c.regs[2] = 1;
        m.write_uint(DATA, 2, 0xAB00).unwrap();
    });
    assert_eq!(cpu.x(0), 0xAB);
}

#[test]
fn stp_ldp_prologue_epilogue() {
    // stp x29, x30, [sp, #-16]! ; ldp x29, x30, [sp], #16
    let (mut cpu, mut mem) = setup(&[0xA9BF_7BFD, 0xA8C1_7BFD]);
    cpu.sp = DATA;
    cpu.regs[29] = 0x2929;
    cpu.regs[30] = 0x3030;
    steps(&mut cpu, &mut mem, 1);
    assert_eq!(cpu.sp, DATA - 16);
    assert_eq!(mem.read_uint(DATA - 16, 8).unwrap(), 0x2929);
    assert_eq!(mem.read_uint(DATA - 8, 8).unwrap(), 0x3030);
    cpu.regs[29] = 0;
    cpu.regs[30] = 0;
    steps(&mut cpu, &mut mem, 1);
    assert_eq!(cpu.sp, DATA);
    assert_eq!((cpu.x(29), cpu.x(30)), (0x2929, 0x3030));
}

#[test]
fn pair_variants() {
    // stp w1, w2, [x0, #8]
    let (cpu, mut mem) = run1(0x2901_0801, |c, _| {
        c.regs[0] = DATA;
        c.regs[1] = 0xAAAA_AAAA_0000_0001;
        c.regs[2] = 2;
    });
    assert_eq!(mem.read_uint(DATA + 8, 8).unwrap(), 0x0000_0002_0000_0001);
    assert_eq!(cpu.x(0), DATA);
    // ldp x3, x4, [x0, #-16]
    let (cpu, _) = run1(0xA97F_1003, |c, m| {
        c.regs[0] = DATA;
        m.write_uint(DATA - 16, 8, 3).unwrap();
        m.write_uint(DATA - 8, 8, 4).unwrap();
    });
    assert_eq!((cpu.x(3), cpu.x(4)), (3, 4));
    // ldpsw x0, x1, [x2, #8]
    let (cpu, _) = run1(0x6941_0440, |c, m| {
        c.regs[2] = DATA;
        m.write_uint(DATA + 8, 8, 0x0000_0005_FFFF_FFFF).unwrap();
    });
    assert_eq!((cpu.x(0), cpu.x(1)), (u64::MAX, 5));
}

#[test]
fn ldp_fault_on_second_word_changes_nothing() {
    // ldp x3, x4, [x0, #-16] com o segundo elemento fora da memória
    let end = BASE + SIZE as u64;
    let (mut cpu, mut mem) = setup(&[0xA97F_1003]);
    cpu.regs[0] = end + 8; // ea = end - 8 (válido), ea2 = end (inválido)
    cpu.regs[3] = 0x33;
    assert!(cpu.step(&mut mem).is_err());
    assert_eq!(cpu.x(3), 0x33);
    assert_eq!(cpu.pc, BASE);
}

#[test]
fn prfm_is_nop() {
    let (cpu, _) = run1(0xF980_0000, |c, _| c.regs[0] = 0);
    assert_eq!(cpu.pc, BASE + 4);
}
