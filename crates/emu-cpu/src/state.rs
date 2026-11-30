//! Estado arquitetural visível ao programa (EL0, AArch64).

/// Flags de condição do PSTATE (ARM ARM, D1.4 "Process state").
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Nzcv {
    pub n: bool,
    pub z: bool,
    pub c: bool,
    pub v: bool,
}

impl Nzcv {
    /// Representação no formato do registrador de sistema `NZCV` (bits 31..28).
    pub fn bits(self) -> u32 {
        (self.n as u32) << 31
            | (self.z as u32) << 30
            | (self.c as u32) << 29
            | (self.v as u32) << 28
    }
}

impl Nzcv {
    /// Monta a partir dos bits 31..28 (formato do registrador NZCV).
    pub fn from_bits(b: u64) -> Self {
        Self::from_nibble((b >> 28) as u8 & 0xF)
    }

    /// Monta a partir do campo de 4 bits `nzcv` (N no bit 3) usado por CCMP/CCMN.
    pub fn from_nibble(b: u8) -> Self {
        Self {
            n: b & 8 != 0,
            z: b & 4 != 0,
            c: b & 2 != 0,
            v: b & 1 != 0,
        }
    }

    /// `ConditionHolds(cond)` do ARM ARM. `cond` são os 4 bits da instrução.
    pub fn condition_holds(self, cond: u8) -> bool {
        let base = match cond >> 1 {
            0 => self.z,                      // EQ / NE
            1 => self.c,                      // CS / CC
            2 => self.n,                      // MI / PL
            3 => self.v,                      // VS / VC
            4 => self.c && !self.z,           // HI / LS
            5 => self.n == self.v,            // GE / LT
            6 => self.n == self.v && !self.z, // GT / LE
            _ => true,                        // AL (e NV, que também é "sempre")
        };
        // O bit 0 inverte a condição, exceto para 1111 (NV), que é sempre verdadeiro.
        if cond & 1 == 1 && cond != 0b1111 {
            !base
        } else {
            base
        }
    }
}

/// Registradores da CPU.
///
/// O índice 31 nas instruções significa `XZR` ou `SP` conforme a instrução;
/// por isso X31 não existe aqui e os acessos passam por [`Cpu::x`] / [`Cpu::x_or_sp`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cpu {
    /// X0–X30 (X29 = FP, X30 = LR por convenção).
    pub regs: [u64; 31],
    /// SP_EL0.
    pub sp: u64,
    pub pc: u64,
    pub nzcv: Nzcv,
    /// V0–V31 (SIMD/FP, 128 bits). Ainda não usados por nenhuma instrução.
    pub v: [u128; 32],
    /// TPIDR_EL0: livre para o programa (leitura e escrita).
    pub tpidr_el0: u64,
    /// TPIDRRO_EL0: só leitura em EL0; o Horizon põe aqui o endereço do TLS da thread.
    pub tpidrro_el0: u64,
    pub fpcr: u64,
    pub fpsr: u64,
    /// Instruções executadas. Serve de relógio (CNTVCT_EL0 / svcGetSystemTick).
    pub ticks: u64,
    /// Monitor exclusivo local (LDXR/STXR): endereço e tamanho marcados.
    pub exclusive: Option<(u64, u8)>,
}

impl Default for Cpu {
    fn default() -> Self {
        Self::new()
    }
}

impl Cpu {
    pub fn new() -> Self {
        Self {
            regs: [0; 31],
            sp: 0,
            pc: 0,
            nzcv: Nzcv::default(),
            v: [0; 32],
            tpidr_el0: 0,
            tpidrro_el0: 0,
            fpcr: 0,
            fpsr: 0,
            ticks: 0,
            exclusive: None,
        }
    }

    /// Lê Xn, onde 31 = XZR (sempre zero).
    #[inline]
    pub fn x(&self, n: u8) -> u64 {
        if n == 31 { 0 } else { self.regs[n as usize] }
    }

    /// Escreve Xn, onde 31 = XZR (escrita descartada).
    #[inline]
    pub fn set_x(&mut self, n: u8, val: u64) {
        if n != 31 {
            self.regs[n as usize] = val;
        }
    }

    /// Lê Xn, onde 31 = SP.
    #[inline]
    pub fn x_or_sp(&self, n: u8) -> u64 {
        if n == 31 {
            self.sp
        } else {
            self.regs[n as usize]
        }
    }

    /// Escreve Xn, onde 31 = SP.
    #[inline]
    pub fn set_x_or_sp(&mut self, n: u8, val: u64) {
        if n == 31 {
            self.sp = val;
        } else {
            self.regs[n as usize] = val;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reg31_is_zr_or_sp() {
        let mut cpu = Cpu::new();
        cpu.set_x(31, 123);
        assert_eq!(cpu.x(31), 0);
        assert_eq!(cpu.sp, 0);
        cpu.set_x_or_sp(31, 0x8000);
        assert_eq!(cpu.sp, 0x8000);
        assert_eq!(cpu.x_or_sp(31), 0x8000);
        assert_eq!(cpu.x(31), 0);
        cpu.set_x(30, 7);
        assert_eq!(cpu.x(30), 7);
        assert_eq!(cpu.x_or_sp(30), 7);
    }

    #[test]
    fn conditions() {
        let f = |nzcv: u8| Nzcv::from_nibble(nzcv);
        // Z=1: EQ verdadeiro, NE falso
        assert!(f(0b0100).condition_holds(0b0000));
        assert!(!f(0b0100).condition_holds(0b0001));
        // HI = C && !Z
        assert!(f(0b0010).condition_holds(0b1000));
        assert!(!f(0b0110).condition_holds(0b1000));
        // LT = N != V
        assert!(f(0b1000).condition_holds(0b1011));
        assert!(!f(0b1001).condition_holds(0b1011));
        // GT = !Z && N == V
        assert!(f(0b1001).condition_holds(0b1100));
        assert!(!f(0b0100).condition_holds(0b1100));
        // AL e NV sempre verdadeiros
        assert!(f(0).condition_holds(0b1110));
        assert!(f(0).condition_holds(0b1111));
    }

    #[test]
    fn nzcv_bits() {
        let f = Nzcv {
            n: true,
            z: false,
            c: true,
            v: false,
        };
        assert_eq!(f.bits(), 0xA000_0000);
    }
}
