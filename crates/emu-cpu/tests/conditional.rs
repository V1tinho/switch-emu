//! B.cond, CBZ/CBNZ, TBZ/TBNZ, CSEL/CSINC/CSINV/CSNEG, CCMP/CCMN.
//! Codificações geradas com `llvm-mc -triple=aarch64 -show-encoding`.

mod common;
use common::*;
use emu_cpu::Nzcv;

fn flags(nzcv: u8) -> Nzcv {
    Nzcv::from_nibble(nzcv)
}

#[test]
fn b_cond_taken_and_not_taken() {
    // b.eq #8 com Z=1 → desvia
    let (cpu, _) = run1(0x5400_0040, |c, _| c.nzcv = flags(0b0100));
    assert_eq!(cpu.pc, BASE + 8);
    // b.eq #8 com Z=0 → segue
    let (cpu, _) = run1(0x5400_0040, |_, _| {});
    assert_eq!(cpu.pc, BASE + 4);
    // b.ne #-8 com Z=0 → desvia para trás
    let (cpu, _) = run1(0x54FF_FFC1, |_, _| {});
    assert_eq!(cpu.pc, BASE - 8);
    // b.lt #12 com N=1, V=0
    let (cpu, _) = run1(0x5400_006B, |c, _| c.nzcv = flags(0b1000));
    assert_eq!(cpu.pc, BASE + 12);
    // b.al #4
    let (cpu, _) = run1(0x5400_002E, |_, _| {});
    assert_eq!(cpu.pc, BASE + 4);
}

#[test]
fn cbz_cbnz() {
    // cbz x0, #8
    assert_eq!(run1(0xB400_0040, |_, _| {}).0.pc, BASE + 8);
    assert_eq!(run1(0xB400_0040, |c, _| c.regs[0] = 1).0.pc, BASE + 4);
    // cbnz w1, #-4: só os 32 bits baixos contam
    assert_eq!(run1(0x35FF_FFE1, |c, _| c.regs[1] = 1 << 32).0.pc, BASE + 4);
    assert_eq!(run1(0x35FF_FFE1, |c, _| c.regs[1] = 7).0.pc, BASE - 4);
}

#[test]
fn tbz_tbnz() {
    // tbz x2, #40, #8
    assert_eq!(run1(0xB640_0042, |_, _| {}).0.pc, BASE + 8);
    assert_eq!(run1(0xB640_0042, |c, _| c.regs[2] = 1 << 40).0.pc, BASE + 4);
    // tbnz w3, #3, #-8
    assert_eq!(run1(0x371F_FFC3, |c, _| c.regs[3] = 8).0.pc, BASE - 8);
}

fn sel(insn: u32, nzcv: u8) -> u64 {
    run1(insn, |c, _| {
        c.regs[0] = 0xDEAD;
        c.regs[1] = 10;
        c.regs[2] = 20;
        c.nzcv = flags(nzcv);
    })
    .0
    .x(0)
}

#[test]
fn conditional_select_family() {
    // csel x0, x1, x2, eq
    assert_eq!(sel(0x9A82_0020, 0b0100), 10);
    assert_eq!(sel(0x9A82_0020, 0b0000), 20);
    // csinc w0, w1, w2, ne: falso → w2 + 1
    assert_eq!(sel(0x1A82_1420, 0b0100), 21);
    // csinv x0, x1, x2, ge: falso (N != V) → !x2
    assert_eq!(sel(0xDA82_A020, 0b1000), !20);
    // csneg x0, x1, x2, lt: falso → -x2
    assert_eq!(sel(0xDA82_B420, 0b0000), -20i64 as u64);
    // cset w0, hi (= csinc w0, wzr, wzr, ls)
    assert_eq!(sel(0x1A9F_97E0, 0b0010), 1);
    assert_eq!(sel(0x1A9F_97E0, 0b0110), 0);
}

#[test]
fn conditional_compare() {
    // ccmp x1, x2, #4, ne: condição falsa (Z=1) → NZCV = 0b0100
    let (cpu, _) = run1(0xFA42_1024, |c, _| {
        c.regs[1] = 5;
        c.regs[2] = 9;
        c.nzcv = flags(0b0100);
    });
    assert_eq!(cpu.nzcv, flags(0b0100));
    // condição verdadeira (Z=0) → flags de 5 - 9 (N=1, C=0)
    let (cpu, _) = run1(0xFA42_1024, |c, _| {
        c.regs[1] = 5;
        c.regs[2] = 9;
    });
    assert_eq!(cpu.nzcv, flags(0b1000));
    // ccmn w1, #5, #2, eq com Z=1 → flags de w1 + 5, com w1 = -5 → Z=1 C=1
    let (cpu, _) = run1(0x3A45_0822, |c, _| {
        c.regs[1] = 0xFFFF_FFFB;
        c.nzcv = flags(0b0100);
    });
    assert_eq!(cpu.nzcv, flags(0b0110));
}

#[test]
fn countdown_loop() {
    // Soma 1+2+...+10 com um laço de verdade:
    //   movz x0, #0        ; soma
    //   movz x1, #10       ; contador
    // loop:
    //   add  x0, x0, x1
    //   sub  x1, x1, #1
    //   cbnz x1, loop      ; -8
    let code = [
        0xD280_0000,
        0xD280_0141,
        0x8B01_0000,
        0xD100_0421,
        0xB5FF_FFC1,
    ];
    let (mut cpu, mut mem) = setup(&code);
    steps(&mut cpu, &mut mem, 2 + 3 * 10);
    assert_eq!(cpu.x(0), 55);
    assert_eq!(cpu.pc, BASE + 20);
}
