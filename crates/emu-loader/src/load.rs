//! Carrega um NRO no espaço de endereçamento (Fase 3).
//!
//! Como o hbloader faz: o NRO é copiado inteiro para a memória (o offset de
//! cada segmento no arquivo é também o offset na memória), o BSS vem logo
//! depois dos dados, e cada segmento recebe sua permissão:
//! text = R-X, ro = R--, data + bss = RW-.
//!
//! Relocações: num NRO quem se reloca é o próprio programa (o `crt0` da libnx
//! chama `__nx_dynamic` com o endereço do MOD0). O loader não toca nelas.

use emu_mem::{AddressSpace, MemError, MemState, PAGE_SIZE, Perm};
use thiserror::Error;

use crate::nro::{NroError, Segment, parse_header};

#[derive(Debug, Error, PartialEq, Eq)]
pub enum LoadError {
    #[error(transparent)]
    Nro(#[from] NroError),
    #[error("segmento {name} não está alinhado a 4 KiB ou fora de ordem")]
    BadSegment { name: &'static str },
    #[error("NRO sem código, ou com tamanho ({size:#x}) maior que os segmentos declarados")]
    BadSize { size: u32 },
    #[error("erro ao mapear memória: {0}")]
    Map(#[from] MemError),
}

/// Onde o NRO ficou na memória.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoadedNro {
    pub base: u64,
    /// Ponto de entrada: o início do segmento de texto.
    pub entry: u64,
    /// Tamanho total mapeado (text + ro + data + bss), alinhado a 4 KiB.
    pub size: u64,
    /// Endereço do cabeçalho MOD0, se o NRO declara um.
    pub mod0: Option<u64>,
}

fn align_up(v: u64) -> u64 {
    v.div_ceil(PAGE_SIZE) * PAGE_SIZE
}

pub fn load_nro(file: &[u8], mem: &mut AddressSpace, base: u64) -> Result<LoadedNro, LoadError> {
    let h = parse_header(file)?;
    let check = |s: Segment, name: &'static str, expected_start: u64| {
        let (off, size) = (s.file_offset as u64, s.size as u64);
        if off % PAGE_SIZE != 0 || off != expected_start || off + size > h.size as u64 {
            Err(LoadError::BadSegment { name })
        } else {
            Ok(())
        }
    };
    check(h.text, "text", 0)?;
    check(h.ro, "ro", align_up(h.text.size as u64))?;
    check(
        h.data,
        "data",
        h.ro.file_offset as u64 + align_up(h.ro.size as u64),
    )?;

    let mapped_end = h.data.file_offset as u64 + align_up(h.data.size as u64 + h.bss_size as u64);
    if h.text.size == 0 || h.size as u64 > mapped_end {
        return Err(LoadError::BadSize { size: h.size });
    }

    let text = (base, align_up(h.text.size as u64));
    let ro = (base + h.ro.file_offset as u64, align_up(h.ro.size as u64));
    let data_start = base + h.data.file_offset as u64;
    let data_size = align_up(h.data.size as u64 + h.bss_size as u64);

    let mut mapped = Vec::new();
    let result = (|| {
        for (addr, size, perm, state) in [
            (text.0, text.1, Perm::RX, MemState::CodeStatic),
            (ro.0, ro.1, Perm::R, MemState::CodeStatic),
            (data_start, data_size, Perm::RW, MemState::CodeMutable),
        ] {
            if size > 0 {
                mem.map(addr, size, perm, state)?;
                mapped.push((addr, size));
            }
        }
        Ok::<(), LoadError>(())
    })();
    if let Err(e) = result {
        // Não deixa um NRO carregado pela metade.
        for (a, s) in mapped {
            let _ = mem.unmap(a, s);
        }
        return Err(e);
    }

    // Copia o arquivo (até o fim declarado do NRO; os assets ficam de fora).
    mem.write_privileged(base, &file[..h.size as usize])
        .expect("as faixas acabaram de ser mapeadas");

    let mod_offset = u32::from_le_bytes(file[4..8].try_into().expect("4 bytes")) as u64;
    let mod0 = (mod_offset != 0
        && file.get(mod_offset as usize..mod_offset as usize + 4) == Some(b"MOD0"))
    .then_some(base + mod_offset);

    Ok(LoadedNro {
        base,
        entry: base,
        size: data_start - base + data_size,
        mod0,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use emu_cpu::{Access, Bus};

    const BASE: u64 = 0x800_0000;

    /// NRO com text = 0x1000, ro = 0x1000, data = 0x800 (+ bss 0x1800).
    fn sample() -> Vec<u8> {
        let mut f = vec![0u8; 0x2800];
        f[0..4].copy_from_slice(&0x1400_0020u32.to_le_bytes()); // b +0x80
        f[4..8].copy_from_slice(&0x100u32.to_le_bytes()); // MOD0 em 0x100
        f[0x10..0x14].copy_from_slice(b"NRO0");
        f[0x18..0x1C].copy_from_slice(&0x2800u32.to_le_bytes());
        for (i, (off, sz)) in [(0u32, 0x1000u32), (0x1000, 0x1000), (0x2000, 0x800)]
            .iter()
            .enumerate()
        {
            f[0x20 + i * 8..0x24 + i * 8].copy_from_slice(&off.to_le_bytes());
            f[0x24 + i * 8..0x28 + i * 8].copy_from_slice(&sz.to_le_bytes());
        }
        f[0x38..0x3C].copy_from_slice(&0x1800u32.to_le_bytes());
        f[0x100..0x104].copy_from_slice(b"MOD0");
        f[0x1000] = 0xAA; // ro
        f[0x2000] = 0xBB; // data
        f
    }

    #[test]
    fn maps_segments_with_permissions() {
        let mut m = AddressSpace::new();
        let l = load_nro(&sample(), &mut m, BASE).unwrap();
        assert_eq!(
            l,
            LoadedNro {
                base: BASE,
                entry: BASE,
                size: 0x4000,
                mod0: Some(BASE + 0x100)
            }
        );
        assert_eq!(m.fetch(BASE).unwrap(), 0x1400_0020);
        assert_eq!(m.read_uint(BASE + 0x1000, 1).unwrap(), 0xAA);
        assert_eq!(m.read_uint(BASE + 0x2000, 1).unwrap(), 0xBB);
        // text não é gravável; ro não é executável nem gravável; data não é executável.
        assert!(m.write_uint(BASE, 1, 0).is_err());
        assert_eq!(m.fetch(BASE + 0x1000).unwrap_err().access, Access::Fetch);
        assert!(m.write_uint(BASE + 0x1000, 1, 0).is_err());
        assert!(m.fetch(BASE + 0x2000).is_err());
        // BSS: zerado, gravável, até o fim do mapeamento.
        assert_eq!(m.read_uint(BASE + 0x3FF8, 8).unwrap(), 0);
        m.write_uint(BASE + 0x3FF8, 8, 5).unwrap();
        assert!(!m.is_mapped(BASE + 0x4000));
        assert_eq!(m.query(BASE).state, MemState::CodeStatic);
        assert_eq!(m.query(BASE + 0x2000).state, MemState::CodeMutable);
    }

    #[test]
    fn rejects_nro_whose_size_is_not_covered_by_segments() {
        // Cabeçalho válido, mas todos os segmentos vazios (só metadados).
        let mut f = sample();
        for off in (0x20..0x3C).step_by(4) {
            f[off..off + 4].copy_from_slice(&0u32.to_le_bytes());
        }
        let mut m = AddressSpace::new();
        assert_eq!(
            load_nro(&f, &mut m, BASE),
            Err(LoadError::BadSize { size: 0x2800 })
        );
        assert_eq!(m.mapped_bytes(), 0);
        // Tamanho declarado além do fim de data + bss.
        let mut f = sample();
        f[0x34..0x38].copy_from_slice(&0x100u32.to_le_bytes()); // data = 0x100
        f[0x38..0x3C].copy_from_slice(&0u32.to_le_bytes()); // sem bss
        assert!(
            load_nro(&f, &mut AddressSpace::new(), BASE).is_ok(),
            "0x2800 <= 0x3000"
        );
        f[0x18..0x1C].copy_from_slice(&0x3800u32.to_le_bytes());
        f.resize(0x3800, 0);
        assert_eq!(
            load_nro(&f, &mut AddressSpace::new(), BASE),
            Err(LoadError::BadSize { size: 0x3800 })
        );
    }

    #[test]
    fn rejects_misaligned_segments() {
        let mut f = sample();
        f[0x28..0x2C].copy_from_slice(&0x1100u32.to_le_bytes()); // ro fora de lugar
        assert_eq!(
            load_nro(&f, &mut AddressSpace::new(), BASE),
            Err(LoadError::BadSegment { name: "ro" })
        );
    }

    #[test]
    fn mapping_conflict_leaves_nothing_behind() {
        let mut m = AddressSpace::new();
        m.map(BASE + 0x3000, 0x1000, Perm::RW, MemState::Heap)
            .unwrap();
        assert!(matches!(
            load_nro(&sample(), &mut m, BASE),
            Err(LoadError::Map(_))
        ));
        assert!(!m.is_mapped(BASE));
        assert!(!m.is_mapped(BASE + 0x1000));
        assert!(
            m.is_mapped(BASE + 0x3000),
            "o mapeamento que já existia continua"
        );
    }
}
