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
    fn shifts() {
        assert_eq!(shift(1, ShiftType::Lsl, 63, true), 1 << 63);
        assert_eq!(shift(0x8000_0000, ShiftType::Asr, 31, false), 0xFFFF_FFFF);
        assert_eq!(shift(1 << 63, ShiftType::Asr, 63, true), u64::MAX);
        assert_eq!(shift(0xF0, ShiftType::Lsr, 4, true), 0xF);
        assert_eq!(shift(1, ShiftType::Ror, 1, false), 0x8000_0000);
        assert_eq!(shift(0x1_0000_0001, ShiftType::Lsl, 1, false), 2);
    }
}
