//! Formato NRO (executável de homebrew) e a seção de assets anexada a ele.
//!
//! Fontes públicas: headers `nro.h` e `nacp.h` da libnx (switchbrew/libnx) e a
//! leitura em `common/menu-entry.c` do nx-hbmenu. Layout:
//!
//! ```text
//! 0x00  NroStart   { u32 unused; u32 mod_offset; u8 padding[8] }
//! 0x10  NroHeader  { u32 magic "NRO0"; u32 version; u32 size; u32 flags;
//!                    NroSegment segments[3] (text, ro, data: u32 off, u32 size);
//!                    u32 bss_size; ... build_id[0x20] ... }
//! size  NroAssetHeader { u32 magic "ASET"; u32 version (0);
//!                        icon, nacp, romfs: { u64 offset; u64 size } }
//! ```
//!
//! Os offsets dos assets são relativos ao início do `NroAssetHeader`, ou seja,
//! a `NroHeader.size`. O ícone é um JPEG.
//!
//! Por enquanto só lemos metadados (para o launcher). Carregar segmentos,
//! relocações, pilha e TLS é o resto da Fase 3.

use thiserror::Error;

use crate::nacp::Nacp;

const NRO_MAGIC: &[u8; 4] = b"NRO0";
const ASET_MAGIC: &[u8; 4] = b"ASET";
const NRO_HEADER_OFFSET: usize = 0x10;
const ASSET_HEADER_SIZE: usize = 8 + 3 * 16;

#[derive(Debug, Error, PartialEq, Eq)]
pub enum NroError {
    #[error("arquivo pequeno demais para ser um NRO")]
    TooSmall,
    #[error("assinatura NRO0 não encontrada")]
    BadMagic,
    #[error("o tamanho declarado do NRO ({0:#x}) passa do fim do arquivo")]
    BadSize(u32),
    #[error("seção de asset fora do arquivo")]
    AssetOutOfBounds,
}

/// Segmento de código/dados dentro do arquivo.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Segment {
    pub file_offset: u32,
    pub size: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NroHeader {
    /// Tamanho da parte executável. Os assets começam aqui.
    pub size: u32,
    pub text: Segment,
    pub ro: Segment,
    pub data: Segment,
    pub bss_size: u32,
}

/// Assets opcionais que o homebrew carrega junto: ícone, NACP e RomFS.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NroAssets {
    /// JPEG (em geral 256x256).
    pub icon: Option<Vec<u8>>,
    pub nacp: Option<Nacp>,
    /// Faixa do RomFS no arquivo (offset absoluto, tamanho), se existir.
    pub romfs: Option<(u64, u64)>,
}

fn u32_at(b: &[u8], off: usize) -> Option<u32> {
    Some(u32::from_le_bytes(b.get(off..off + 4)?.try_into().ok()?))
}

fn u64_at(b: &[u8], off: usize) -> Option<u64> {
    Some(u64::from_le_bytes(b.get(off..off + 8)?.try_into().ok()?))
}

/// Lê o cabeçalho do NRO.
pub fn parse_header(file: &[u8]) -> Result<NroHeader, NroError> {
    let h = file
        .get(NRO_HEADER_OFFSET..NRO_HEADER_OFFSET + 0x30)
        .ok_or(NroError::TooSmall)?;
    if &h[0..4] != NRO_MAGIC {
        return Err(NroError::BadMagic);
    }
    let r = |off| u32_at(h, off).expect("dentro do slice de 0x30 bytes");
    let size = r(0x08);
    if size as usize > file.len() {
        return Err(NroError::BadSize(size));
    }
    let seg = |i: usize| Segment {
        file_offset: r(0x10 + i * 8),
        size: r(0x14 + i * 8),
    };
    Ok(NroHeader {
        size,
        text: seg(0),
        ro: seg(1),
        data: seg(2),
        bss_size: r(0x28),
    })
}

/// Lê os assets anexados depois do NRO. Um NRO sem seção ASET (ou com
/// assinatura/versão diferente) devolve `NroAssets::default()`.
pub fn parse_assets(file: &[u8]) -> Result<NroAssets, NroError> {
    let header = parse_header(file)?;
    let base = header.size as usize;
    let Some(aset) = file.get(base..base + ASSET_HEADER_SIZE) else {
        return Ok(NroAssets::default());
    };
    if &aset[0..4] != ASET_MAGIC || u32_at(aset, 4) != Some(0) {
        return Ok(NroAssets::default());
    }
    let section = |i: usize| -> Result<Option<(u64, u64)>, NroError> {
        let off = u64_at(aset, 8 + i * 16).unwrap_or(0);
        let size = u64_at(aset, 16 + i * 16).unwrap_or(0);
        if off == 0 || size == 0 {
            return Ok(None);
        }
        let start = (base as u64)
            .checked_add(off)
            .ok_or(NroError::AssetOutOfBounds)?;
        let end = start.checked_add(size).ok_or(NroError::AssetOutOfBounds)?;
        if end > file.len() as u64 {
            return Err(NroError::AssetOutOfBounds);
        }
        Ok(Some((start, size)))
    };
    let slice = |r: (u64, u64)| &file[r.0 as usize..(r.0 + r.1) as usize];

    Ok(NroAssets {
        icon: section(0)?.map(|r| slice(r).to_vec()),
        nacp: section(1)?.and_then(|r| Nacp::parse(slice(r))),
        romfs: section(2)?,
    })
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// Monta um NRO sintético: cabeçalho + código fake + assets opcionais.
    pub fn build_nro(icon: Option<&[u8]>, nacp: Option<&[u8]>) -> Vec<u8> {
        let code_size = 0x100u32;
        let mut f = vec![0u8; code_size as usize];
        f[0x10..0x14].copy_from_slice(NRO_MAGIC);
        f[0x18..0x1C].copy_from_slice(&code_size.to_le_bytes());
        // text em 0x0 (0x80 bytes), ro em 0x80 (0x40), data em 0xC0 (0x40)
        for (i, (off, sz)) in [(0u32, 0x80u32), (0x80, 0x40), (0xC0, 0x40)]
            .iter()
            .enumerate()
        {
            f[0x20 + i * 8..0x24 + i * 8].copy_from_slice(&off.to_le_bytes());
            f[0x24 + i * 8..0x28 + i * 8].copy_from_slice(&sz.to_le_bytes());
        }
        f[0x38..0x3C].copy_from_slice(&0x1000u32.to_le_bytes()); // bss
        if icon.is_none() && nacp.is_none() {
            return f;
        }
        let mut aset = vec![0u8; ASSET_HEADER_SIZE];
        aset[0..4].copy_from_slice(ASET_MAGIC);
        let mut payload = Vec::new();
        for (i, data) in [icon, nacp].iter().enumerate() {
            if let Some(d) = data {
                let off = (ASSET_HEADER_SIZE + payload.len()) as u64;
                aset[8 + i * 16..16 + i * 16].copy_from_slice(&off.to_le_bytes());
                aset[16 + i * 16..24 + i * 16].copy_from_slice(&(d.len() as u64).to_le_bytes());
                payload.extend_from_slice(d);
            }
        }
        f.extend_from_slice(&aset);
        f.extend_from_slice(&payload);
        f
    }

    #[test]
    fn header_fields() {
        let f = build_nro(None, None);
        let h = parse_header(&f).unwrap();
        assert_eq!(h.size, 0x100);
        assert_eq!(
            h.text,
            Segment {
                file_offset: 0,
                size: 0x80
            }
        );
        assert_eq!(
            h.ro,
            Segment {
                file_offset: 0x80,
                size: 0x40
            }
        );
        assert_eq!(
            h.data,
            Segment {
                file_offset: 0xC0,
                size: 0x40
            }
        );
        assert_eq!(h.bss_size, 0x1000);
    }

    #[test]
    fn rejects_garbage() {
        assert_eq!(parse_header(&[0; 8]), Err(NroError::TooSmall));
        assert_eq!(parse_header(&[0; 0x100]), Err(NroError::BadMagic));
        let mut f = build_nro(None, None);
        f.truncate(0x80);
        assert_eq!(parse_header(&f), Err(NroError::BadSize(0x100)));
    }

    #[test]
    fn no_assets_is_ok() {
        let f = build_nro(None, None);
        assert_eq!(parse_assets(&f).unwrap(), NroAssets::default());
    }

    #[test]
    fn icon_and_nacp() {
        let nacp = crate::nacp::tests::build_nacp("Meu Homebrew", "Autor", "1.2.3");
        let f = build_nro(Some(b"\xFF\xD8jpeg"), Some(&nacp));
        let a = parse_assets(&f).unwrap();
        assert_eq!(a.icon.as_deref(), Some(&b"\xFF\xD8jpeg"[..]));
        let n = a.nacp.unwrap();
        assert_eq!(n.title(), Some("Meu Homebrew"));
        assert_eq!(n.author(), Some("Autor"));
        assert_eq!(n.display_version, "1.2.3");
        assert_eq!(a.romfs, None);
    }

    #[test]
    fn asset_out_of_bounds_is_error() {
        let mut f = build_nro(Some(b"abc"), None);
        f.truncate(f.len() - 1);
        assert_eq!(parse_assets(&f), Err(NroError::AssetOutOfBounds));
    }
}
