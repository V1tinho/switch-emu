//! MRS/MSR, barreiras, DC ZVA, exclusivos, RBIT/REV/CLZ/CLS, ADC/SBC.
//! Codificações geradas com `llvm-mc -triple=aarch64 -show-encoding`.

mod common;
use common::*;
use emu_cpu::{Bus, Exception, Nzcv};

const DATA: u64 = BASE + 0x800;

#[test]
fn thread_pointer_registers() {
    // mrs x0, tpidrro_el0
    assert_eq!(
        run1(0xD53B_D060, |c, _| c.tpidrro_el0 = 0x7000).0.x(0),
        0x7000
    );
    // msr tpidr_el0, x2 ; mrs x1, tpidr_el0
    let (mut cpu, mut mem) = setup(&[0xD51B_D042, 0xD53B_D041]);
    cpu.regs[2] = 0xABCD;
    steps(&mut cpu, &mut mem, 2);
    assert_eq!(cpu.tpidr_el0, 0xABCD);
    assert_eq!(cpu.x(1), 0xABCD);
}

#[test]
fn tpidrro_is_read_only_in_el0() {
    // msr tpidrro_el0, x0 é indefinido em EL0
    let e = step_err(0xD51B_D060, |_, _| {});
    assert!(matches!(e, Exception::Undefined { .. }));
    // Registrador de sistema desconhecido também: mrs x0, midr_el1
    assert!(matches!(
        step_err(0xD538_0000, |_, _| {}),
        Exception::Undefined { .. }
    ));
}

#[test]
fn counter_advances_per_instruction() {
    // nop ; nop ; mrs x3, cntvct_el0 ; mrs x4, cntfrq_el0
    let (mut cpu, mut mem) = setup(&[0xD503_201F, 0xD503_201F, 0xD53B_E043, 0xD53B_E004]);
    steps(&mut cpu, &mut mem, 4);
    assert_eq!(cpu.x(3), 3);
    assert_eq!(cpu.x(4), 19_200_000);
}

#[test]
fn fp_control_and_nzcv() {
    // msr fpsr, x6 ; mrs x5, fpcr ; msr nzcv, x8 ; mrs x7, nzcv
    let (mut cpu, mut mem) = setup(&[0xD51B_4426, 0xD53B_4405, 0xD51B_4208, 0xD53B_4207]);
    cpu.regs[6] = 0x1F;
    cpu.fpcr = 0x0300_0000;
    cpu.regs[8] = 0x6000_0000; // Z e C
    steps(&mut cpu, &mut mem, 4);
    assert_eq!(cpu.fpsr, 0x1F);
    assert_eq!(cpu.x(5), 0x0300_0000);
    assert_eq!(cpu.nzcv, Nzcv::from_nibble(0b0110));
    assert_eq!(cpu.x(7), 0x6000_0000);
}

#[test]
fn barriers_and_cache_maintenance_are_harmless() {
    // dmb ish ; dsb sy ; isb ; dc cvac, x0 ; ic ivau, x1
    let code = [
        0xD503_3BBF,
        0xD503_3F9F,
        0xD503_3FDF,
        0xD50B_7A20,
        0xD50B_7521,
    ];
    let (mut cpu, mut mem) = setup(&code);
    steps(&mut cpu, &mut mem, 5);
    assert_eq!(cpu.pc, BASE + 20);
}

#[test]
fn dc_zva_zeroes_64_byte_block() {
    // mrs x9, dczid_el0 ; dc zva, x2
    let (mut cpu, mut mem) = setup(&[0xD53B_00E9, 0xD50B_7422]);
    cpu.regs[2] = DATA + 0x47; // dentro do bloco [DATA+0x40, DATA+0x80)
    for i in 0..0xC0 {
        mem.write_uint(DATA + i, 1, 0xFF).unwrap();
    }
    steps(&mut cpu, &mut mem, 2);
    assert_eq!(cpu.x(9), 4);
    assert_eq!(mem.read_uint(DATA + 0x3F, 1).unwrap(), 0xFF);
    assert_eq!(mem.read_uint(DATA + 0x40, 8).unwrap(), 0);
    assert_eq!(mem.read_uint(DATA + 0x78, 8).unwrap(), 0);
    assert_eq!(mem.read_uint(DATA + 0x80, 1).unwrap(), 0xFF);
}

#[test]
fn exclusive_pair_succeeds_then_fails() {
    // ldxr x0, [x1] ; add x0, x0, #1 ; stxr w2, x0, [x1] ; stxr w2, x0, [x1]
    let code = [0xC85F_7C20, 0x9100_0400, 0xC802_7C20, 0xC802_7C20];
    let (mut cpu, mut mem) = setup(&code);
    cpu.regs[1] = DATA;
    mem.write_uint(DATA, 8, 41).unwrap();
    steps(&mut cpu, &mut mem, 3);
    assert_eq!(cpu.x(2), 0, "primeiro STXR tem sucesso");
    assert_eq!(mem.read_uint(DATA, 8).unwrap(), 42);
    cpu.regs[0] = 99;
    steps(&mut cpu, &mut mem, 1);
    assert_eq!(cpu.x(2), 1, "monitor já foi consumido");
    assert_eq!(mem.read_uint(DATA, 8).unwrap(), 42);
}

#[test]
fn clrex_and_other_address_break_monitor() {
    // ldaxr w5, [x6] ; clrex ; stlxr w7, w8, [x9]
    let (mut cpu, mut mem) = setup(&[0x885F_FCC5, 0xD503_3F5F, 0x8807_FD28]);
    cpu.regs[6] = DATA;
    cpu.regs[9] = DATA;
    steps(&mut cpu, &mut mem, 3);
    assert_eq!(cpu.x(7), 1);
    // ldxr x0, [x1] ; stxr w2, x3, [x4] com outro endereço
    let (mut cpu, mut mem) = setup(&[0xC85F_7C20, 0xC802_7C83]);
    cpu.regs[1] = DATA;
    cpu.regs[4] = DATA + 8;
    steps(&mut cpu, &mut mem, 2);
    assert_eq!(cpu.x(2), 1);
}

#[test]
fn byte_halfword_and_pair_exclusives() {
    // ldxrb w0, [x1] ; stxrh w2, w3, [x4] (tamanho diferente → falha)
    let (mut cpu, mut mem) = setup(&[0x085F_7C20, 0x4802_7C83]);
    cpu.regs[1] = DATA;
    cpu.regs[4] = DATA;
    mem.write_uint(DATA, 2, 0x1234).unwrap();
    steps(&mut cpu, &mut mem, 2);
    assert_eq!(cpu.x(0), 0x34);
    assert_eq!(cpu.x(2), 1);
    // ldaxp x0, x1, [x2] ; stlxp w3, x4, x5, [x6]
    let (mut cpu, mut mem) = setup(&[0xC87F_8440, 0xC823_94C4]);
    cpu.regs[2] = DATA;
    cpu.regs[6] = DATA;
    cpu.regs[4] = 7;
    cpu.regs[5] = 8;
    mem.write_uint(DATA, 8, 1).unwrap();
    mem.write_uint(DATA + 8, 8, 2).unwrap();
    steps(&mut cpu, &mut mem, 2);
    assert_eq!((cpu.x(0), cpu.x(1), cpu.x(3)), (1, 2, 0));
    assert_eq!(mem.read_uint(DATA + 8, 8).unwrap(), 8);
}

#[test]
fn load_acquire_store_release() {
    // ldar x0, [x1] ; stlr w2, [x3]
    let (mut cpu, mut mem) = setup(&[0xC8DF_FC20, 0x889F_FC62]);
    cpu.regs[1] = DATA;
    cpu.regs[3] = DATA + 16;
    cpu.regs[2] = 0xFFFF_FFFF_0000_0055;
    mem.write_uint(DATA, 8, 0x77).unwrap();
    steps(&mut cpu, &mut mem, 2);
    assert_eq!(cpu.x(0), 0x77);
    assert_eq!(mem.read_uint(DATA + 16, 8).unwrap(), 0x55);
    assert_eq!(cpu.exclusive, None);
}

fn op(insn: u32, x1: u64, x2: u64, nzcv: u8) -> u64 {
    run1(insn, |c, _| {
        c.regs[1] = x1;
        c.regs[2] = x2;
        c.nzcv = Nzcv::from_nibble(nzcv);
    })
    .0
    .x(0)
}

#[test]
fn bit_counting_and_reversal() {
    assert_eq!(op(0xDAC0_1020, 1, 0, 0), 63); // clz x0, x1
    assert_eq!(op(0xDAC0_1020, 0, 0, 0), 64);
    assert_eq!(op(0x5AC0_1020, 0x8000, 0, 0), 16); // clz w0, w1
    assert_eq!(op(0xDAC0_1420, 1, 0, 0), 62); // cls x0, x1
    assert_eq!(op(0xDAC0_1420, u64::MAX, 0, 0), 63);
    assert_eq!(op(0xDAC0_1420, 0xFF00 << 48, 0, 0), 7);
    assert_eq!(op(0x5AC0_0020, 1, 0, 0), 0x8000_0000); // rbit w0, w1
    assert_eq!(
        op(0xDAC0_0C20, 0x0102_0304_0506_0708, 0, 0),
        0x0807_0605_0403_0201
    ); // rev x0
    assert_eq!(op(0x5AC0_0820, 0xAAAA_1122_3344, 0, 0), 0x4433_2211); // rev w0
    assert_eq!(
        op(0xDAC0_0420, 0x0102_0304_0506_0708, 0, 0),
        0x0201_0403_0605_0807
    ); // rev16
    assert_eq!(
        op(0xDAC0_0820, 0x0102_0304_0506_0708, 0, 0),
        0x0403_0201_0807_0605
    ); // rev32
}

#[test]
fn add_and_subtract_with_carry() {
    assert_eq!(op(0x9A02_0020, 5, 6, 0b0010), 12); // adc x0, x1, x2 com C=1
    assert_eq!(op(0x9A02_0020, 5, 6, 0), 11);
    assert_eq!(op(0xDA02_0020, 10, 3, 0b0010), 7); // sbc com C=1 (sem empréstimo)
    assert_eq!(op(0xDA02_0020, 10, 3, 0), 6); // sbc com C=0
    assert_eq!(op(0xDA01_03E0, 0, 0, 0b0010), 0); // ngc x0, x1 com x1=0, C=1
    // adcs w0, w1, w2: 0xFFFFFFFF + 0 + 1 → 0, Z=1 C=1
    let (cpu, _) = run1(0x3A02_0020, |c, _| {
        c.regs[1] = 0xFFFF_FFFF;
        c.nzcv = Nzcv::from_nibble(0b0010);
    });
    assert_eq!(cpu.x(0), 0);
    assert_eq!(cpu.nzcv, Nzcv::from_nibble(0b0110));
}
