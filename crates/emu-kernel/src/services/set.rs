//! `set` — configurações do sistema (idioma e região).
//!
//! Portado de Eden (fork do yuzu), GPL-3.0-or-later:
//! `src/core/hle/service/set/settings_server.cpp` e `settings_types.h`
//! (lista de idiomas e limites de entradas antes/depois do 4.0.0).

use super::{Call, Outcome, Service};
use crate::Process;

/// `available_language_codes` (settings_types.h): códigos de idioma de 8 bytes.
pub const LANGUAGE_CODES: [&str; 20] = [
    "ja", "en-US", "fr", "de", "it", "es", "zh-CN", "ko", "nl", "pt", "ru", "zh-TW", "en-GB",
    "fr-CA", "es-419", "zh-Hans", "zh-Hant", "pt-BR", "pl", "th",
];
const PRE_4_0_0_MAX_ENTRIES: usize = 0xF;
const POST_4_0_0_MAX_ENTRIES: usize = 0x40;

/// Idioma padrão do emulador: português do Brasil.
pub const DEFAULT_LANGUAGE: usize = 17;
/// SystemRegionCode: 0 Japão, 1 EUA (Américas), 2 Europa, 3 Austrália, 4 China, 5 Coreia, 6 Taiwan.
pub const DEFAULT_REGION: u32 = 1;

pub fn language_code(i: usize) -> u64 {
    let mut b = [0u8; 8];
    let s = LANGUAGE_CODES[i].as_bytes();
    b[..s.len()].copy_from_slice(s);
    u64::from_le_bytes(b)
}

#[derive(Default)]
pub struct Settings;

impl Settings {
    fn write_codes(k: &mut Process, addr: u64, size: u64, max: usize) -> u32 {
        let n = LANGUAGE_CODES.len().min(max).min((size / 8) as usize);
        for i in 0..n {
            let _ = k
                .mem
                .write_privileged(addr + i as u64 * 8, &language_code(i).to_le_bytes());
        }
        n as u32
    }
}

impl Service for Settings {
    fn name(&self) -> &str {
        "set"
    }

    fn call(&mut self, k: &mut Process, c: &mut Call) -> Outcome {
        match c.req.command_id {
            // GetLanguageCode -> LanguageCode
            0 => c.resp.push_u64(language_code(DEFAULT_LANGUAGE)),
            // GetAvailableLanguageCodes -> (s32, buffer tipo C)
            1 => {
                let buf = c.req.recv_list.first().copied().unwrap_or_default();
                let n = Self::write_codes(k, buf.address, buf.size, PRE_4_0_0_MAX_ENTRIES);
                c.resp.push_u32(n);
            }
            // GetAvailableLanguageCodeCount
            3 => c
                .resp
                .push_u32(LANGUAGE_CODES.len().min(PRE_4_0_0_MAX_ENTRIES) as u32),
            // GetRegionCode
            4 => c.resp.push_u32(DEFAULT_REGION),
            // GetAvailableLanguageCodes2 -> (s32, buffer tipo B)
            5 => {
                let buf = c.req.recv_buffers.first().copied().unwrap_or_default();
                let n = Self::write_codes(k, buf.address, buf.size, POST_4_0_0_MAX_ENTRIES);
                c.resp.push_u32(n);
            }
            // GetAvailableLanguageCodeCount2
            6 => c
                .resp
                .push_u32(LANGUAGE_CODES.len().min(POST_4_0_0_MAX_ENTRIES) as u32),
            _ => return c.unimplemented("set"),
        }
        Outcome::Reply
    }
}
