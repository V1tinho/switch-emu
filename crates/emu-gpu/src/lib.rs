//! Superfícies da GPU (Maxwell): por enquanto, só a conversão de memória
//! "block-linear" para linear, usada para mostrar o framebuffer na tela.
//!
//! Formato (o mesmo que `_convertToBlocklinear` em `display/framebuffer.c` da
//! libnx escreve): a imagem é dividida em blocos de 64 bytes de largura por
//! `8 << block_height_log2` linhas. Cada bloco é uma pilha de GOBs (64 bytes x
//! 8 linhas = 512 bytes). Dentro do GOB, os 32 setores de 16 bytes ficam na
//! ordem "16Bx2": o setor `i` vem da posição linear
//! `x = ((i << 3) & 0x10) | ((i << 1) & 0x20)`, `y = ((i >> 1) & 6) | (i & 1)`.

pub const GOB_WIDTH: usize = 64;
pub const GOB_HEIGHT: usize = 8;
pub const GOB_SIZE: usize = GOB_WIDTH * GOB_HEIGHT;

/// Posição (x em bytes, y em linhas) do setor `i` (0..32) dentro do GOB.
#[inline]
fn sector_origin(i: usize) -> (usize, usize) {
    (
        ((i << 3) & 0x10) | ((i << 1) & 0x20),
        ((i >> 1) & 6) | (i & 1),
    )
}

/// Tamanho em bytes de uma superfície block-linear com esse `pitch` e altura.
pub fn block_linear_size(pitch: usize, height: usize, block_height_log2: u32) -> usize {
    let block_h = GOB_HEIGHT << block_height_log2;
    pitch.div_ceil(GOB_WIDTH) * GOB_WIDTH * height.div_ceil(block_h) * block_h
}

/// Converte `src` (block-linear) para linear com `pitch` bytes por linha.
/// `pitch` precisa ser múltiplo de 64. Linhas além de `height` são ignoradas.
pub fn deswizzle(src: &[u8], pitch: usize, height: usize, block_height_log2: u32) -> Vec<u8> {
    let mut out = vec![0u8; pitch * height];
    let gobs_per_block = 1usize << block_height_log2;
    let block_h = GOB_HEIGHT << block_height_log2;
    let width_blocks = pitch / GOB_WIDTH;
    let height_blocks = height.div_ceil(block_h);
    let mut gob = 0usize;
    for block_y in 0..height_blocks {
        for block_x in 0..width_blocks {
            for gob_y in 0..gobs_per_block {
                let base = gob * GOB_SIZE;
                gob += 1;
                let y0 = block_y * block_h + gob_y * GOB_HEIGHT;
                if y0 >= height || base + GOB_SIZE > src.len() {
                    continue;
                }
                for i in 0..32 {
                    let (sx, sy) = sector_origin(i);
                    let y = y0 + sy;
                    if y >= height {
                        continue;
                    }
                    let dst = y * pitch + block_x * GOB_WIDTH + sx;
                    out[dst..dst + 16].copy_from_slice(&src[base + i * 16..base + i * 16 + 16]);
                }
            }
        }
    }
    out
}

/// O inverso de [`deswizzle`] (mesmo algoritmo da libnx). Útil em testes.
pub fn swizzle(linear: &[u8], pitch: usize, height: usize, block_height_log2: u32) -> Vec<u8> {
    let mut out = vec![0u8; block_linear_size(pitch, height, block_height_log2)];
    let gobs_per_block = 1usize << block_height_log2;
    let block_h = GOB_HEIGHT << block_height_log2;
    let mut gob = 0usize;
    for block_y in 0..height.div_ceil(block_h) {
        for block_x in 0..pitch / GOB_WIDTH {
            for gob_y in 0..gobs_per_block {
                let base = gob * GOB_SIZE;
                gob += 1;
                let y0 = block_y * block_h + gob_y * GOB_HEIGHT;
                if y0 >= height {
                    continue;
                }
                for i in 0..32 {
                    let (sx, sy) = sector_origin(i);
                    let y = y0 + sy;
                    if y < height {
                        let s = y * pitch + block_x * GOB_WIDTH + sx;
                        out[base + i * 16..base + i * 16 + 16].copy_from_slice(&linear[s..s + 16]);
                    }
                }
            }
        }
    }
    out
}

/// Formatos de pixel do Android/Switch que sabemos converter (`PIXEL_FORMAT_*`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PixelFormat {
    Rgba8888,
    Rgbx8888,
    Rgb565,
    Bgra8888,
}

impl PixelFormat {
    pub fn from_android(f: u32) -> Option<Self> {
        Some(match f {
            1 => Self::Rgba8888,
            2 => Self::Rgbx8888,
            4 => Self::Rgb565,
            5 => Self::Bgra8888,
            _ => return None,
        })
    }

    pub fn bytes_per_pixel(self) -> usize {
        match self {
            Self::Rgb565 => 2,
            _ => 4,
        }
    }
}

/// Converte uma imagem linear (com `pitch`) para RGBA8 compacto (largura x altura x 4).
pub fn to_rgba8(
    src: &[u8],
    pitch: usize,
    width: usize,
    height: usize,
    fmt: PixelFormat,
) -> Vec<u8> {
    let bpp = fmt.bytes_per_pixel();
    let mut out = Vec::with_capacity(width * height * 4);
    for y in 0..height {
        let row = &src[y * pitch..y * pitch + width * bpp];
        for px in row.chunks_exact(bpp) {
            match fmt {
                PixelFormat::Rgba8888 => out.extend_from_slice(px),
                PixelFormat::Rgbx8888 => out.extend_from_slice(&[px[0], px[1], px[2], 0xFF]),
                PixelFormat::Bgra8888 => out.extend_from_slice(&[px[2], px[1], px[0], px[3]]),
                PixelFormat::Rgb565 => {
                    let v = u16::from_le_bytes([px[0], px[1]]);
                    let r = ((v >> 11) & 0x1F) as u8;
                    let g = ((v >> 5) & 0x3F) as u8;
                    let b = (v & 0x1F) as u8;
                    out.extend_from_slice(&[
                        (r << 3) | (r >> 2),
                        (g << 2) | (g >> 4),
                        (b << 3) | (b >> 2),
                        0xFF,
                    ]);
                }
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pattern(pitch: usize, height: usize) -> Vec<u8> {
        (0..pitch * height).map(|i| (i * 31 % 251) as u8).collect()
    }

    #[test]
    fn sector_order_matches_libnx() {
        // Primeiros setores do GOB: (0,0), (0,1), (16,0), (16,1), (0,2)...
        assert_eq!(sector_origin(0), (0, 0));
        assert_eq!(sector_origin(1), (0, 1));
        assert_eq!(sector_origin(2), (16, 0));
        assert_eq!(sector_origin(3), (16, 1));
        assert_eq!(sector_origin(4), (0, 2));
        assert_eq!(sector_origin(8), (0, 4));
        assert_eq!(sector_origin(16), (32, 0));
        assert_eq!(sector_origin(31), (48, 7));
    }

    #[test]
    fn roundtrip_various_sizes() {
        for (pitch, height, bh) in [(64, 8, 0), (5120, 720, 4), (128, 100, 2), (192, 37, 1)] {
            let lin = pattern(pitch, height);
            let bl = swizzle(&lin, pitch, height, bh);
            assert_eq!(bl.len(), block_linear_size(pitch, height, bh));
            assert_eq!(
                deswizzle(&bl, pitch, height, bh),
                lin,
                "{pitch}x{height} bh={bh}"
            );
        }
    }

    #[test]
    fn known_gob_layout() {
        // Um GOB: o byte 16 da memória block-linear é o byte (x=0, y=1) da imagem.
        let mut lin = vec![0u8; 64 * 8];
        lin[64] = 0xAB; // x=0, y=1
        lin[16] = 0xCD; // x=16, y=0
        let bl = swizzle(&lin, 64, 8, 0);
        assert_eq!(bl[16], 0xAB);
        assert_eq!(bl[32], 0xCD);
    }

    #[test]
    fn framebuffer_size_like_libnx() {
        // framebufferCreate com 1280x720 RGBA8888 e blocos de 16 GOBs:
        // pitch 5120, altura alinhada a 128 linhas → 768.
        assert_eq!(block_linear_size(5120, 720, 4), 5120 * 768);
    }

    #[test]
    fn pixel_conversion() {
        let src = [1, 2, 3, 4, 5, 6, 7, 8];
        assert_eq!(to_rgba8(&src, 8, 2, 1, PixelFormat::Rgba8888), src);
        assert_eq!(
            to_rgba8(&src, 8, 2, 1, PixelFormat::Bgra8888),
            [3, 2, 1, 4, 7, 6, 5, 8]
        );
        assert_eq!(
            to_rgba8(&src, 8, 1, 1, PixelFormat::Rgbx8888),
            [1, 2, 3, 255]
        );
        // RGB565 branco
        assert_eq!(
            to_rgba8(&[0xFF, 0xFF], 2, 1, 1, PixelFormat::Rgb565),
            [255, 255, 255, 255]
        );
    }
}
