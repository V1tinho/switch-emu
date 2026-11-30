//! Interface entre a CPU e a memória.
//!
//! A CPU só conhece este trait. A memória virtual paginada de verdade
//! (com permissões R/W/X) chega na Fase 2, no crate `emu-mem`. Aqui fica
//! uma [`FlatMemory`] simples, usada pelos testes e pelo `run-bin`.

use thiserror::Error;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Access {
    Read,
    Write,
    Fetch,
}

/// Acesso inválido. Vira um fault tratável, nunca um panic.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
#[error("fault de memória: {access:?} em {addr:#x} ({len} bytes)")]
pub struct MemFault {
    pub addr: u64,
    pub len: usize,
    pub access: Access,
}

pub trait Bus {
    fn read(&mut self, addr: u64, buf: &mut [u8]) -> Result<(), MemFault>;
    fn write(&mut self, addr: u64, data: &[u8]) -> Result<(), MemFault>;

    /// Busca de instrução (32 bits, little-endian). A Fase 2 vai separar a
    /// permissão X da R; por enquanto delega para `read`.
    fn fetch(&mut self, addr: u64) -> Result<u32, MemFault> {
        let mut b = [0; 4];
        self.read(addr, &mut b).map_err(|f| MemFault {
            access: Access::Fetch,
            ..f
        })?;
        Ok(u32::from_le_bytes(b))
    }

    /// Lê `size` bytes (1, 2, 4 ou 8) little-endian, estendido com zeros.
    fn read_uint(&mut self, addr: u64, size: usize) -> Result<u64, MemFault> {
        debug_assert!(matches!(size, 1 | 2 | 4 | 8));
        let mut b = [0u8; 8];
        self.read(addr, &mut b[..size])?;
        Ok(u64::from_le_bytes(b))
    }

    /// Escreve os `size` bytes menos significativos de `val`.
    fn write_uint(&mut self, addr: u64, size: usize, val: u64) -> Result<(), MemFault> {
        debug_assert!(matches!(size, 1 | 2 | 4 | 8));
        self.write(addr, &val.to_le_bytes()[..size])
    }
}

/// Uma região contígua de RAM começando em `base`.
#[derive(Debug, Clone)]
pub struct FlatMemory {
    base: u64,
    data: Vec<u8>,
}

impl FlatMemory {
    pub fn new(base: u64, size: usize) -> Self {
        Self {
            base,
            data: vec![0; size],
        }
    }

    pub fn base(&self) -> u64 {
        self.base
    }

    pub fn size(&self) -> usize {
        self.data.len()
    }

    /// Copia `bytes` para `addr` (atalho para carregar programas).
    pub fn load(&mut self, addr: u64, bytes: &[u8]) -> Result<(), MemFault> {
        self.write(addr, bytes)
    }

    fn range(
        &self,
        addr: u64,
        len: usize,
        access: Access,
    ) -> Result<std::ops::Range<usize>, MemFault> {
        let fault = MemFault { addr, len, access };
        let off = addr.checked_sub(self.base).ok_or(fault)?;
        let start = usize::try_from(off).map_err(|_| fault)?;
        let end = start.checked_add(len).ok_or(fault)?;
        if end > self.data.len() {
            return Err(fault);
        }
        Ok(start..end)
    }
}

impl Bus for FlatMemory {
    fn read(&mut self, addr: u64, buf: &mut [u8]) -> Result<(), MemFault> {
        let r = self.range(addr, buf.len(), Access::Read)?;
        buf.copy_from_slice(&self.data[r]);
        Ok(())
    }

    fn write(&mut self, addr: u64, data: &[u8]) -> Result<(), MemFault> {
        let r = self.range(addr, data.len(), Access::Write)?;
        self.data[r].copy_from_slice(data);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn little_endian_roundtrip() {
        let mut m = FlatMemory::new(0x1000, 0x100);
        m.write_uint(0x1010, 8, 0x1122_3344_5566_7788).unwrap();
        assert_eq!(m.read_uint(0x1010, 1).unwrap(), 0x88);
        assert_eq!(m.read_uint(0x1010, 4).unwrap(), 0x5566_7788);
        assert_eq!(m.read_uint(0x1010, 8).unwrap(), 0x1122_3344_5566_7788);
        assert_eq!(m.fetch(0x1014).unwrap(), 0x1122_3344);
    }

    #[test]
    fn out_of_range_is_fault_not_panic() {
        let mut m = FlatMemory::new(0x1000, 0x100);
        assert_eq!(
            m.read_uint(0xFFC, 4),
            Err(MemFault {
                addr: 0xFFC,
                len: 4,
                access: Access::Read
            })
        );
        // Atravessa o fim da região.
        assert!(m.write_uint(0x10FC, 8, 0).is_err());
        assert_eq!(m.fetch(0x2000).unwrap_err().access, Access::Fetch);
        // Overflow de endereço.
        assert!(m.read_uint(u64::MAX, 8).is_err());
    }
}
