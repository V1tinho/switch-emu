//! Shifts e bitfield: LSL/LSR/ASR/ROR (imediato e registrador), UBFX/SBFX,
//! BFI/BFXIL, extensões UXT*/SXT*, EXTR.
//! Codificações geradas com `llvm-mc -triple=aarch64 -show-encoding`.

mod common;
use common::*;

fn one(insn: u32, rd_init: u64, x1: u64, x2: u64) -> u64 {
    run1(insn, |c, _| {
        c.regs[0] = rd_init;
        c.regs[1] = x1;
        c.regs[2] = x2;
    })
    .0
    .x(0)
}

#[test]
fn immediate_shifts() {
    assert_eq!(one(0xD37C_EC20, 0, 0x1234, 0), 0x12340); // lsl x0, x1, #4
    assert_eq!(one(0xD344_FC20, 0, 0x1234, 0), 0x123); // lsr x0, x1, #4
    assert_eq!(one(0x937F_FC20, 0, 1 << 63, 0), u64::MAX); // asr x0, x1, #63
    assert_eq!(one(0x5301_0020, 0, 3, 0), 0x8000_0000); // lsl w0, w1, #31
    assert_eq!(one(0x1304_7C20, 0, 0x8000_0000, 0), 0xF800_0000); // asr w0, w1, #4
    assert_eq!(one(0x1381_1020, 0, 0x1, 0), 0x1000_0000); // ror w0, w1, #4
}

#[test]
fn bitfield_extract() {
    // ubfx x0, x1, #8, #4
    assert_eq!(one(0xD348_2C20, 0, 0xABCD, 0), 0xB);
    // sbfx x0, x1, #8, #4: 0xB = 0b1011 → negativo
    assert_eq!(one(0x9348_2C20, 0, 0xABCD, 0), -5i64 as u64);
}

#[test]
fn extensions() {
    assert_eq!(one(0x5300_1C20, 0, 0x1FF, 0), 0xFF); // uxtb w0, w1
    assert_eq!(one(0x5300_3C20, 0, 0x1_8765, 0), 0x8765); // uxth w0, w1
    assert_eq!(one(0x9340_7C20, 0, 0x8000_0000, 0), 0xFFFF_FFFF_8000_0000); // sxtw x0, w1
    assert_eq!(one(0x9340_1C20, 0, 0x80, 0), -128i64 as u64); // sxtb x0, w1
}

#[test]
fn bitfield_insert_keeps_destination() {
    // bfi x0, x1, #8, #4: insere os 4 bits baixos de x1 em x0[11:8]
    assert_eq!(one(0xB378_0C20, 0xFFFF_FFFF, 0x5, 0), 0xFFFF_F5FF);
    // bfxil w0, w1, #4, #8: x0[7:0] = x1[11:4]
    assert_eq!(one(0x3304_2C20, 0xFFFF_FF00, 0xABC, 0), 0xFFFF_FFAB);
}

#[test]
fn extr() {
    // extr x0, x1, x2, #8 → (x1:x2) >> 8
    assert_eq!(
        one(0x93C2_2020, 0, 0xAA, 0x1122_3344_5566_7788),
        0xAA11_2233_4455_6677
    );
}

#[test]
fn shift_by_register_is_modulo_width() {
    assert_eq!(one(0x9AC2_2020, 0, 1, 65), 2); // lsl x0, x1, x2 (65 % 64 = 1)
    assert_eq!(one(0x1AC2_2420, 0, 0x8000_0000, 33), 0x4000_0000); // lsr w0, w1, w2
    assert_eq!(one(0x9AC2_2820, 0, 1 << 63, 4), 0xF8u64 << 56); // asr x0, x1, x2
    assert_eq!(one(0x9AC2_2C20, 0, 1, 1), 1 << 63); // ror x0, x1, x2
}
