//! ADR/ADRP e hints.
//! Codificações geradas com `llvm-mc -triple=aarch64 -show-encoding`.

mod common;
use common::*;

#[test]
fn adr() {
    // adr x0, #12
    assert_eq!(run1(0x1000_0060, |_, _| {}).0.x(0), BASE + 12);
    // adr x1, #-4
    assert_eq!(run1(0x10FF_FFE1, |_, _| {}).0.x(1), BASE - 4);
}

#[test]
fn adrp_uses_page_of_pc() {
    // adrp x2, #4096, executado num PC que não é início de página
    let (mut cpu, mut mem) = setup(&[0xD503_201F, 0xB000_0002]);
    steps(&mut cpu, &mut mem, 2);
    assert_eq!(cpu.x(2), (BASE & !0xFFF) + 0x1000);
    // adrp x3, #-8192
    let (cpu, _) = run1(0xD0FF_FFE3, |_, _| {});
    assert_eq!(cpu.x(3), (BASE & !0xFFF) - 0x2000);
}

#[test]
fn hints_are_nops() {
    // nop, yield, hint #34 (bti c)
    let (mut cpu, mut mem) = setup(&[0xD503_201F, 0xD503_203F, 0xD503_245F]);
    let before = cpu.clone();
    steps(&mut cpu, &mut mem, 3);
    assert_eq!(cpu.pc, BASE + 12);
    assert_eq!(cpu.regs, before.regs);
}
