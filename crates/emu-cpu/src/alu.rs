//! Primitivas aritméticas do pseudocódigo do ARM ARM.

use crate::state::Nzcv;

/// Tipo de shift dos operandos em registrador (campo `shift`, bits 23..22).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShiftType {
    Lsl,
    Lsr,
    Asr,
    Ror,
}

impl ShiftType {
    pub fn from_bits(b: u32) -> Self {
        match b & 3 {
            0 => Self::Lsl,
            1 => Self::Lsr,
            2 => Self::Asr,
            _ => Self::Ror,
        }
    }
}

/// Máscara para a largura do operando (32 ou 64 bits).
#[inline]
pub fn width_mask(is64: bool) -> u64 {
    if is64 { u64::MAX } else { u32::MAX as u64 }
}

/// `ShiftReg()`: aplica o shift dentro da largura do operando.
/// `amount` precisa ser menor que a largura (o decoder garante).
pub fn shift(val: u64, ty: ShiftType, amount: u32, is64: bool) -> u64 {
    if is64 {
        match ty {
            ShiftType::Lsl => val << amount,
            ShiftType::Lsr => val >> amount,
            ShiftType::Asr => ((val as i64) >> amount) as u64,
            ShiftType::Ror => val.rotate_right(amount),
        }
    } else {
        let v = val as u32;
        (match ty {
            ShiftType::Lsl => v << amount,
            ShiftType::Lsr => v >> amount,
            ShiftType::Asr => ((v as i32) >> amount) as u32,
            ShiftType::Ror => v.rotate_right(amount),
        }) as u64
    }
}

/// `AddWithCarry(x, y, carry_in)`: resultado e flags NZCV.
/// SUB é `x + !y + 1`.
pub fn add_with_carry(x: u64, y: u64, carry_in: bool, is64: bool) -> (u64, Nzcv) {
    let c = carry_in as u64;
    if is64 {
        let (s1, c1) = x.overflowing_add(y);
        let (res, c2) = s1.overflowing_add(c);
        let v = ((x ^ res) & (y ^ res)) >> 63 != 0;
        let flags = Nzcv {
            n: (res as i64) < 0,
            z: res == 0,
            c: c1 || c2,
            v,
        };
        (res, flags)
    } else {
        let (x, y) = (x as u32 as u64, y as u32 as u64);
        let wide = x + y + c;
        let res = wide as u32;
        let v = ((x as u32 ^ res) & (y as u32 ^ res)) >> 31 != 0;
        let flags = Nzcv {
            n: (res as i32) < 0,
            z: res == 0,
            c: wide >> 32 != 0,
            v,
        };
        (res as u64, flags)
    }
}

/// `Ones(n)`: n bits 1 menos significativos (n ≤ 64).
#[inline]
pub fn ones(n: u32) -> u64 {
    if n >= 64 { u64::MAX } else { (1u64 << n) - 1 }
}

/// `DecodeBitMasks()` do ARM ARM: decodifica os campos N:immr:imms das
/// instruções lógicas (imediato) e de bitfield em `(wmask, tmask)`.
///
/// O imediato lógico é um padrão de `esize` bits (2, 4, ..., 64) com
/// `s+1` bits 1 consecutivos, rotacionado `r` vezes e repetido até a largura.
/// `None` = codificação reservada.
pub fn decode_bit_masks(
    n: bool,
    imms: u32,
    immr: u32,
    immediate: bool,
    is64: bool,
) -> Option<(u64, u64)> {
    let combined = ((n as u32) << 6) | (!imms & 0x3F);
    if combined < 2 {
        return None; // len < 1
    }
    let len = 31 - combined.leading_zeros();
    let esize = 1u32 << len;
    if esize > if is64 { 64 } else { 32 } {
        return None;
    }
    let levels = esize - 1;
    if immediate && (imms & levels) == levels {
        return None; // todos os bits 1 não é representável
    }
    let s = imms & levels;
    let r = immr & levels;
    let d = s.wrapping_sub(r) & levels;
    let emask = ones(esize);
    let welem = ones(s + 1);
    let welem = if r == 0 {
        welem
    } else {
        ((welem >> r) | (welem << (esize - r))) & emask
    };
    let telem = ones(d + 1);
    let replicate = |e: u64| {
        (0..64)
            .step_by(esize as usize)
            .fold(0u64, |acc, i| acc | (e << i))
    };
    let dmask = ones(if is64 { 64 } else { 32 });
    Some((replicate(welem) & dmask, replicate(telem) & dmask))
}

/// Tipo de extensão de registrador (campo `option`, 3 bits): usado por
/// ADD/SUB (extended register) e por load/store com offset em registrador.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExtendType {
    Uxtb,
    Uxth,
    Uxtw,
    Uxtx,
    Sxtb,
    Sxth,
    Sxtw,
    Sxtx,
}

impl ExtendType {
    pub fn from_bits(b: u32) -> Self {
        match b & 7 {
            0 => Self::Uxtb,
            1 => Self::Uxth,
            2 => Self::Uxtw,
            3 => Self::Uxtx,
            4 => Self::Sxtb,
            5 => Self::Sxth,
            6 => Self::Sxtw,
            _ => Self::Sxtx,
        }
    }
}

/// `ExtendReg()`: estende os bits baixos de `val` e desloca para a esquerda.
pub fn extend_reg(val: u64, ty: ExtendType, shift: u32) -> u64 {
    let v = match ty {
        ExtendType::Uxtb => val as u8 as u64,
        ExtendType::Uxth => val as u16 as u64,
        ExtendType::Uxtw => val as u32 as u64,
        ExtendType::Uxtx | ExtendType::Sxtx => val,
        ExtendType::Sxtb => val as i8 as i64 as u64,
        ExtendType::Sxth => val as i16 as i64 as u64,
        ExtendType::Sxtw => val as i32 as i64 as u64,
    };
    v << shift
}

#[cfg(test)]
mod tests {
    use super::*;

    fn nzcv(n: bool, z: bool, c: bool, v: bool) -> Nzcv {
        Nzcv { n, z, c, v }
    }

    #[test]
    fn add_flags_64() {
        assert_eq!(
            add_with_carry(1, 2, false, true),
            (3, nzcv(false, false, false, false))
        );
        assert_eq!(
            add_with_carry(u64::MAX, 1, false, true),
            (0, nzcv(false, true, true, false))
        );
        assert_eq!(
            add_with_carry(i64::MAX as u64, 1, false, true),
            (1 << 63, nzcv(true, false, false, true))
        );
    }

    #[test]
    fn sub_flags_via_not_plus_one() {
        // 5 - 5: Z=1, C=1 (sem borrow)
        assert_eq!(
            add_with_carry(5, !5, true, true),
            (0, nzcv(false, true, true, false))
        );
        // 3 - 5: N=1, C=0 (borrow)
        let (r, f) = add_with_carry(3, !5, true, true);
        assert_eq!(r as i64, -2);
        assert_eq!(f, nzcv(true, false, false, false));
        // i32::MIN - 1 em 32 bits: overflow
        let (r, f) = add_with_carry(0x8000_0000, !1u64, true, false);
        assert_eq!(r, 0x7FFF_FFFF);
        assert_eq!(f, nzcv(false, false, true, true));
    }

    #[test]
    fn add_flags_32_ignores_upper_bits() {
        let (r, f) = add_with_carry(0xFFFF_FFFF_FFFF_FFFF, 1, false, false);
        assert_eq!(r, 0);
        assert_eq!(f, nzcv(false, true, true, false));
    }

    #[test]
    fn bit_masks_logical_immediates() {
        // Casos conferidos com llvm-mc (campos N/immr/imms das codificações).
        let w = |n, immr, imms, is64| decode_bit_masks(n, imms, immr, true, is64).map(|m| m.0);
        // and x0, x1, #0xff: N=1 immr=0 imms=7
        assert_eq!(w(true, 0, 7, true), Some(0xFF));
        // orr w0, wzr, #0x55555555: N=0 immr=0 imms=0b111100
        assert_eq!(w(false, 0, 0x3C, false), Some(0x5555_5555));
        // eor x0, x1, #0xfffffffffffffffe: N=1 immr=63 imms=62
        assert_eq!(w(true, 63, 62, true), Some(0xFFFF_FFFF_FFFF_FFFE));
        // ands w0, w1, #0x80000000: N=0 immr=1 imms=0
        assert_eq!(w(false, 1, 0, false), Some(0x8000_0000));
        // orr x0, x1, #0x0000ffff0000ffff: N=0 immr=0 imms=0b001111
        assert_eq!(w(false, 0, 0x0F, true), Some(0x0000_FFFF_0000_FFFF));
        // Reservados: todos 1 dentro do elemento; N=1 em 32 bits
        assert_eq!(w(true, 0, 63, true), None);
        assert_eq!(w(true, 0, 7, false), None);
    }

    #[test]
    fn bit_masks_bitfield() {
        // lsr x0, x1, #4 = ubfm x0, x1, #4, #63
        let (wm, tm) = decode_bit_masks(true, 63, 4, false, true).unwrap();
        assert_eq!(wm, u64::MAX >> 4 | 0xF << 60);
        assert_eq!(tm, u64::MAX >> 4);
        // lsl x0, x1, #4 = ubfm x0, x1, #60, #59
        let (wm, tm) = decode_bit_masks(true, 59, 60, false, true).unwrap();
        assert_eq!(wm, u64::MAX << 4);
        assert_eq!(tm, u64::MAX);
    }

    #[test]
    fn shifts() {
        assert_eq!(shift(1, ShiftType::Lsl, 63, true), 1 << 63);
        assert_eq!(shift(0x8000_0000, ShiftType::Asr, 31, false), 0xFFFF_FFFF);
        assert_eq!(shift(1 << 63, ShiftType::Asr, 63, true), u64::MAX);
        assert_eq!(shift(0xF0, ShiftType::Lsr, 4, true), 0xF);
        assert_eq!(shift(1, ShiftType::Ror, 1, false), 0x8000_0000);
        assert_eq!(shift(0x1_0000_0001, ShiftType::Lsl, 1, false), 2);
    }
}
