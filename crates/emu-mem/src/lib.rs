//! Espaço de endereçamento virtual do processo emulado (Fase 2).
//!
//! - Páginas de 4 KiB, cada uma com permissões R/W/X e um "estado" (o tipo de
//!   memória do Horizon: código, heap, pilha, TLS...).
//! - `map`/`unmap`/`protect` operam em faixas alinhadas.
//! - Acessos inválidos viram [`MemFault`] (nunca panic). A busca de instrução
//!   exige X; leitura exige R; escrita exige W.
//! - `query` devolve a região contígua com o mesmo estado/permissão, como o
//!   `svcQueryMemory` do Horizon.
//!
//! Tipos de memória e permissões seguem os valores da libnx (`svc.h`).

use std::collections::BTreeMap;

use emu_cpu::{Access, Bus, MemFault};
use thiserror::Error;

pub const PAGE_SIZE: u64 = 0x1000;
const PAGE_MASK: u64 = PAGE_SIZE - 1;
/// Fim do espaço de endereçamento de 39 bits usado por aplicativos.
pub const ADDRESS_SPACE_END: u64 = 1 << 39;

/// Permissões de página (mesmos bits do Horizon: R=1, W=2, X=4).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct Perm(pub u8);

impl Perm {
    pub const NONE: Perm = Perm(0);
    pub const R: Perm = Perm(1);
    pub const W: Perm = Perm(2);
    pub const X: Perm = Perm(4);
    pub const RW: Perm = Perm(3);
    pub const RX: Perm = Perm(5);

    pub fn contains(self, other: Perm) -> bool {
        self.0 & other.0 == other.0
    }
}

/// Tipo de memória (byte baixo do `MemoryState` do Horizon).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(u32)]
pub enum MemState {
    Unmapped = 0x00,
    Normal = 0x02,
    CodeStatic = 0x03,
    CodeMutable = 0x04,
    Heap = 0x05,
    SharedMem = 0x06,
    ThreadLocal = 0x0C,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum MemError {
    #[error("endereço ou tamanho não alinhado a 4 KiB: {addr:#x} + {size:#x}")]
    Unaligned { addr: u64, size: u64 },
    #[error("faixa fora do espaço de endereçamento: {addr:#x} + {size:#x}")]
    OutOfRange { addr: u64, size: u64 },
    #[error("já existe memória mapeada em {0:#x}")]
    AlreadyMapped(u64),
    #[error("não há memória mapeada em {0:#x}")]
    NotMapped(u64),
}

struct Page {
    data: Box<[u8; PAGE_SIZE as usize]>,
    perm: Perm,
    state: MemState,
}

/// Uma região contígua, como reportada por `query`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Region {
    pub addr: u64,
    pub size: u64,
    pub perm: Perm,
    pub state: MemState,
}

#[derive(Default)]
pub struct AddressSpace {
    /// Número da página → página.
    pages: BTreeMap<u64, Page>,
}

fn check_range(addr: u64, size: u64) -> Result<(), MemError> {
    if addr & PAGE_MASK != 0 || size & PAGE_MASK != 0 || size == 0 {
        return Err(MemError::Unaligned { addr, size });
    }
    match addr.checked_add(size) {
        Some(end) if end <= ADDRESS_SPACE_END => Ok(()),
        _ => Err(MemError::OutOfRange { addr, size }),
    }
}

impl AddressSpace {
    pub fn new() -> Self {
        Self::default()
    }

    /// Mapeia páginas zeradas. Falha se alguma já estiver mapeada.
    pub fn map(
        &mut self,
        addr: u64,
        size: u64,
        perm: Perm,
        state: MemState,
    ) -> Result<(), MemError> {
        check_range(addr, size)?;
        let (first, count) = (addr / PAGE_SIZE, size / PAGE_SIZE);
        if let Some((&p, _)) = self.pages.range(first..first + count).next() {
            return Err(MemError::AlreadyMapped(p * PAGE_SIZE));
        }
        for p in first..first + count {
            self.pages.insert(
                p,
                Page {
                    data: Box::new([0; PAGE_SIZE as usize]),
                    perm,
                    state,
                },
            );
        }
        Ok(())
    }

    /// Desmapeia. Falha (sem alterar nada) se alguma página não estiver mapeada.
    pub fn unmap(&mut self, addr: u64, size: u64) -> Result<(), MemError> {
        self.require_mapped(addr, size)?;
        for p in addr / PAGE_SIZE..(addr + size) / PAGE_SIZE {
            self.pages.remove(&p);
        }
        Ok(())
    }

    /// Troca as permissões de páginas já mapeadas.
    pub fn protect(&mut self, addr: u64, size: u64, perm: Perm) -> Result<(), MemError> {
        self.require_mapped(addr, size)?;
        for p in addr / PAGE_SIZE..(addr + size) / PAGE_SIZE {
            self.pages.get_mut(&p).expect("verificado acima").perm = perm;
        }
        Ok(())
    }

    fn require_mapped(&self, addr: u64, size: u64) -> Result<(), MemError> {
        check_range(addr, size)?;
        for p in addr / PAGE_SIZE..(addr + size) / PAGE_SIZE {
            if !self.pages.contains_key(&p) {
                return Err(MemError::NotMapped(p * PAGE_SIZE));
            }
        }
        Ok(())
    }

    pub fn is_mapped(&self, addr: u64) -> bool {
        self.pages.contains_key(&(addr / PAGE_SIZE))
    }

    /// Região contígua que contém `addr` (mapeada com o mesmo estado e
    /// permissão, ou o buraco não mapeado ao redor).
    pub fn query(&self, addr: u64) -> Region {
        let page = addr / PAGE_SIZE;
        let last_page = ADDRESS_SPACE_END / PAGE_SIZE;
        if page >= last_page {
            return Region {
                addr: ADDRESS_SPACE_END,
                size: u64::MAX - ADDRESS_SPACE_END + 1,
                perm: Perm::NONE,
                state: MemState::Unmapped,
            };
        }
        if let Some(pg) = self.pages.get(&page) {
            let key = (pg.perm, pg.state);
            let same = |p: u64| self.pages.get(&p).map(|x| (x.perm, x.state)) == Some(key);
            let mut start = page;
            while start > 0 && same(start - 1) {
                start -= 1;
            }
            let mut end = page + 1;
            while same(end) {
                end += 1;
            }
            Region {
                addr: start * PAGE_SIZE,
                size: (end - start) * PAGE_SIZE,
                perm: key.0,
                state: key.1,
            }
        } else {
            let start = self
                .pages
                .range(..page)
                .next_back()
                .map_or(0, |(&p, _)| p + 1);
            let end = self
                .pages
                .range(page..)
                .next()
                .map_or(last_page, |(&p, _)| p);
            Region {
                addr: start * PAGE_SIZE,
                size: (end - start) * PAGE_SIZE,
                perm: Perm::NONE,
                state: MemState::Unmapped,
            }
        }
    }

    /// Copia bytes atravessando páginas. `need = None` ignora permissões
    /// (acesso do kernel/loader); páginas não mapeadas sempre falham.
    fn access(
        &mut self,
        addr: u64,
        len: usize,
        need: Option<Perm>,
        access: Access,
        mut f: impl FnMut(&mut [u8], usize),
    ) -> Result<(), MemFault> {
        let fault = MemFault { addr, len, access };
        let end = addr.checked_add(len as u64).ok_or(fault)?;
        // Verifica tudo antes de tocar em qualquer byte: um acesso que cruza
        // para uma página inválida não pode ser executado pela metade.
        let mut a = addr & !PAGE_MASK;
        while a < end {
            match self.pages.get(&(a / PAGE_SIZE)) {
                Some(p) if need.is_none_or(|n| p.perm.contains(n)) => {}
                _ => return Err(fault),
            }
            a += PAGE_SIZE;
        }
        let mut done = 0usize;
        let mut cur = addr;
        while done < len {
            let page = self
                .pages
                .get_mut(&(cur / PAGE_SIZE))
                .expect("verificado acima");
            let off = (cur & PAGE_MASK) as usize;
            let n = (PAGE_SIZE as usize - off).min(len - done);
            f(&mut page.data[off..off + n], done);
            done += n;
            cur += n as u64;
        }
        Ok(())
    }

    /// Leitura do kernel/loader (ignora permissões).
    pub fn read_privileged(&mut self, addr: u64, buf: &mut [u8]) -> Result<(), MemFault> {
        let len = buf.len();
        self.access(addr, len, None, Access::Read, |page, at| {
            buf[at..at + page.len()].copy_from_slice(page)
        })
    }

    /// Escrita do kernel/loader (ignora permissões).
    pub fn write_privileged(&mut self, addr: u64, data: &[u8]) -> Result<(), MemFault> {
        self.access(addr, data.len(), None, Access::Write, |page, at| {
            let n = page.len();
            page.copy_from_slice(&data[at..at + n])
        })
    }

    /// Quantidade de memória mapeada, em bytes.
    pub fn mapped_bytes(&self) -> u64 {
        self.pages.len() as u64 * PAGE_SIZE
    }
}

impl Bus for AddressSpace {
    fn read(&mut self, addr: u64, buf: &mut [u8]) -> Result<(), MemFault> {
        let len = buf.len();
        self.access(addr, len, Some(Perm::R), Access::Read, |page, at| {
            buf[at..at + page.len()].copy_from_slice(page)
        })
    }

    fn write(&mut self, addr: u64, data: &[u8]) -> Result<(), MemFault> {
        self.access(
            addr,
            data.len(),
            Some(Perm::W),
            Access::Write,
            |page, at| {
                let n = page.len();
                page.copy_from_slice(&data[at..at + n])
            },
        )
    }

    fn fetch(&mut self, addr: u64) -> Result<u32, MemFault> {
        let mut b = [0u8; 4];
        self.access(addr, 4, Some(Perm::X), Access::Fetch, |page, at| {
            b[at..at + page.len()].copy_from_slice(page)
        })?;
        Ok(u32::from_le_bytes(b))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const A: u64 = 0x1000_0000;

    #[test]
    fn map_read_write() {
        let mut m = AddressSpace::new();
        m.map(A, 0x2000, Perm::RW, MemState::Heap).unwrap();
        // Escrita que cruza a fronteira entre as duas páginas.
        m.write_uint(A + 0xFFC, 8, 0x1122_3344_5566_7788).unwrap();
        assert_eq!(m.read_uint(A + 0xFFC, 8).unwrap(), 0x1122_3344_5566_7788);
        assert_eq!(m.read_uint(A + 0x1000, 4).unwrap(), 0x1122_3344);
        assert_eq!(
            m.read_uint(A + 0x500, 8).unwrap(),
            0,
            "páginas começam zeradas"
        );
        assert_eq!(m.mapped_bytes(), 0x2000);
    }

    #[test]
    fn permissions_are_enforced() {
        let mut m = AddressSpace::new();
        m.map(A, 0x1000, Perm::R, MemState::CodeStatic).unwrap();
        m.map(A + 0x1000, 0x1000, Perm::RX, MemState::CodeStatic)
            .unwrap();
        assert!(m.read_uint(A, 4).is_ok());
        let e = m.write_uint(A, 4, 1).unwrap_err();
        assert_eq!(e.access, Access::Write);
        let e = m.fetch(A).unwrap_err();
        assert_eq!(
            e,
            MemFault {
                addr: A,
                len: 4,
                access: Access::Fetch
            }
        );
        assert!(m.fetch(A + 0x1000).is_ok());
        // O kernel ignora permissões.
        m.write_privileged(A, &[1, 2, 3, 4]).unwrap();
        assert_eq!(m.read_uint(A, 4).unwrap(), 0x0403_0201);
    }

    #[test]
    fn crossing_into_bad_page_changes_nothing() {
        let mut m = AddressSpace::new();
        m.map(A, 0x1000, Perm::RW, MemState::Heap).unwrap();
        m.map(A + 0x1000, 0x1000, Perm::R, MemState::Heap).unwrap();
        assert!(m.write_uint(A + 0xFFE, 4, u64::MAX).is_err());
        assert_eq!(
            m.read_uint(A + 0xFFE, 2).unwrap(),
            0,
            "nada pode ter sido escrito"
        );
        // Não mapeado e overflow de endereço.
        assert!(m.read_uint(A + 0x2000, 1).is_err());
        assert!(m.read_uint(u64::MAX - 2, 8).is_err());
    }

    #[test]
    fn map_errors() {
        let mut m = AddressSpace::new();
        assert_eq!(
            m.map(A + 1, 0x1000, Perm::RW, MemState::Heap),
            Err(MemError::Unaligned {
                addr: A + 1,
                size: 0x1000
            })
        );
        assert!(matches!(
            m.map(A, 0, Perm::RW, MemState::Heap),
            Err(MemError::Unaligned { .. })
        ));
        assert!(matches!(
            m.map(ADDRESS_SPACE_END, 0x1000, Perm::RW, MemState::Heap),
            Err(MemError::OutOfRange { .. })
        ));
        m.map(A + 0x1000, 0x1000, Perm::RW, MemState::Heap).unwrap();
        assert_eq!(
            m.map(A, 0x3000, Perm::RW, MemState::Heap),
            Err(MemError::AlreadyMapped(A + 0x1000))
        );
        assert!(!m.is_mapped(A), "falha não deixa mapeamento parcial");
    }

    #[test]
    fn unmap_and_protect() {
        let mut m = AddressSpace::new();
        m.map(A, 0x3000, Perm::RW, MemState::Heap).unwrap();
        assert_eq!(m.unmap(A, 0x4000), Err(MemError::NotMapped(A + 0x3000)));
        assert!(m.is_mapped(A), "unmap com erro não altera nada");
        m.unmap(A + 0x1000, 0x1000).unwrap();
        assert!(!m.is_mapped(A + 0x1000));
        assert!(m.read_uint(A + 0x1000, 1).is_err());
        m.protect(A, 0x1000, Perm::RX).unwrap();
        assert!(m.write_uint(A, 1, 0).is_err());
        assert!(m.fetch(A).is_ok());
        assert_eq!(
            m.protect(A, 0x2000, Perm::R),
            Err(MemError::NotMapped(A + 0x1000))
        );
    }

    #[test]
    fn query_regions() {
        let mut m = AddressSpace::new();
        m.map(A, 0x2000, Perm::RX, MemState::CodeStatic).unwrap();
        m.map(A + 0x2000, 0x1000, Perm::R, MemState::CodeStatic)
            .unwrap();
        m.map(A + 0x5000, 0x1000, Perm::RW, MemState::Heap).unwrap();
        assert_eq!(
            m.query(A + 0x1234),
            Region {
                addr: A,
                size: 0x2000,
                perm: Perm::RX,
                state: MemState::CodeStatic
            }
        );
        assert_eq!(m.query(A + 0x2000).size, 0x1000);
        // Buraco entre A+0x3000 e A+0x5000.
        assert_eq!(
            m.query(A + 0x4000),
            Region {
                addr: A + 0x3000,
                size: 0x2000,
                perm: Perm::NONE,
                state: MemState::Unmapped
            }
        );
        // Do começo do espaço até a primeira página.
        assert_eq!(m.query(0).size, A);
        // Depois da última página até o fim do espaço de 39 bits.
        let tail = m.query(A + 0x6000);
        assert_eq!(tail.addr + tail.size, ADDRESS_SPACE_END);
        // Fora do espaço de endereçamento.
        assert_eq!(m.query(ADDRESS_SPACE_END + 5).state, MemState::Unmapped);
    }
}
