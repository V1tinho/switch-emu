//! B, BL, BR, BLR, RET.

mod common;
use common::*;

#[test]
fn b_forward_and_backward() {
    // b #8
    let (cpu, _) = run1(0x1400_0002, |_, _| {});
    assert_eq!(cpu.pc, BASE + 8);
    assert_eq!(cpu.x(30), 0, "B não escreve LR");
    // b #-4
    let (cpu, _) = run1(0x17FF_FFFF, |_, _| {});
    assert_eq!(cpu.pc, BASE - 4);
}

#[test]
fn bl_sets_link_register() {
    // bl #16
    let (cpu, _) = run1(0x9400_0004, |_, _| {});
    assert_eq!(cpu.pc, BASE + 16);
    assert_eq!(cpu.x(30), BASE + 4);
}

#[test]
fn ret_and_br() {
    // ret (x30)
    let (cpu, _) = run1(0xD65F_03C0, |c, _| c.regs[30] = 0x4444);
    assert_eq!(cpu.pc, 0x4444);
    // ret x5
    let (cpu, _) = run1(0xD65F_00A0, |c, _| c.regs[5] = 0x5550);
    assert_eq!(cpu.pc, 0x5550);
    // br x3
    let (cpu, _) = run1(0xD61F_0060, |c, _| c.regs[3] = 0x3330);
    assert_eq!(cpu.pc, 0x3330);
    assert_eq!(cpu.x(30), 0);
}

#[test]
fn blr_reads_target_before_writing_lr() {
    // blr x4
    let (cpu, _) = run1(0xD63F_0080, |c, _| c.regs[4] = 0x8000);
    assert_eq!(cpu.pc, 0x8000);
    assert_eq!(cpu.x(30), BASE + 4);
    // blr x30
    let (cpu, _) = run1(0xD63F_03C0, |c, _| c.regs[30] = 0x9000);
    assert_eq!(cpu.pc, 0x9000);
    assert_eq!(cpu.x(30), BASE + 4);
}

#[test]
fn call_and_return() {
    // 0x00: movz x0, #1
    // 0x04: bl   func          (+12 → 0x10)
    // 0x08: add  x0, x0, #100
    // 0x0c: b    #0            (laço infinito = "fim")
    // 0x10: func: add x0, x0, #10
    // 0x14: ret
    let code = [
        0xD280_0020, // movz x0, #1
        0x9400_0003, // bl #12
        0x9101_9000, // add x0, x0, #100
        0x1400_0000, // b #0
        0x9100_2800, // add x0, x0, #10
        0xD65F_03C0, // ret
    ];
    let (mut cpu, mut mem) = setup(&code);
    steps(&mut cpu, &mut mem, 5);
    assert_eq!(cpu.pc, BASE + 0xC);
    assert_eq!(cpu.x(0), 111);
    assert_eq!(cpu.x(30), BASE + 8);
}

#[test]
fn svc_traps_with_pc_advanced() {
    use emu_cpu::Step;
    // svc #0x27
    let (mut cpu, mut mem) = setup(&[0xD400_04E1]);
    assert_eq!(cpu.step(&mut mem), Ok(Step::Svc(0x27)));
    assert_eq!(cpu.pc, BASE + 4);
}
