//! `time:u` / `time:a` / `time:s` — relógios e fuso horário.
//!
//! Interfaces e números de comando conforme o cliente da libnx
//! (`services/time.c`, `services/time.h`). A partir do 6.0.0 a libnx lê os
//! relógios de uma memória compartilhada (comando 20) com este layout, cada
//! objeto protegido por um contador e guardado em duas cópias:
//!
//! ```text
//! 0x00  steady clock: u32 contador, pad, 2 x { s64 base_time(ns); Uuid source_id }
//! 0x38  relógio local/usuário: contador, 2 x SystemClockContext
//! 0x80  relógio de rede:       contador, 2 x SystemClockContext
//! SystemClockContext = { s64 offset(s); s64 time_point(s); Uuid source_id }
//! ```
//!
//! Hora atual = offset + (base_time + ticks_em_ns) / 1e9, com o contador do
//! sistema a 19,2 MHz. Limitação: o fuso é fixo (America/Sao_Paulo, UTC-3);
//! a base de fusos do sistema (LoadTimeZoneRule etc.) ainda não existe.

use super::{Call, Outcome, Service};
use crate::Process;

pub const SHARED_MEMORY_SIZE: usize = 0x1000;
/// Uuid do relógio "steady" (qualquer valor fixo serve, desde que todos os
/// contextos usem o mesmo).
pub const STEADY_SOURCE_ID: [u8; 16] = *b"switch-emu-clock";
pub const LOCATION_NAME: &str = "America/Sao_Paulo";
pub const UTC_OFFSET_SECONDS: i64 = -3 * 3600;
pub const ZONE_ABBREVIATION: &str = "-03";

/// Segundos do relógio "steady" (desde o boot) a partir do contador.
pub fn steady_seconds(ticks: u64) -> i64 {
    ((ticks as u128 * 625 / 12) / 1_000_000_000) as i64
}

fn host_posix_now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// Converte segundos POSIX (já no fuso local) em data civil.
/// Algoritmo "days from civil" de Howard Hinnant (domínio público).
pub fn civil_from_posix(t: i64) -> (i64, u32, u32, u32, u32, u32, u32, u32) {
    let days = t.div_euclid(86_400);
    let secs = t.rem_euclid(86_400) as u32;
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    let year = if m <= 2 { y + 1 } else { y };
    // dia da semana: 1970-01-01 foi quinta (4)
    let wday = (days + 4).rem_euclid(7) as u32;
    let leap = (year % 4 == 0 && year % 100 != 0) || year % 400 == 0;
    const CUM: [u32; 12] = [0, 31, 59, 90, 120, 151, 181, 212, 243, 273, 304, 334];
    let yday = CUM[(m - 1) as usize] + d - 1 + u32::from(leap && m > 2);
    (
        year,
        m,
        d,
        secs / 3600,
        secs / 60 % 60,
        secs % 60,
        wday,
        yday,
    )
}

/// TimeCalendarTime (8 bytes) + TimeCalendarAdditionalInfo (0x18 bytes).
pub fn calendar_time_with_my_rule(posix: i64) -> Vec<u8> {
    let (y, mo, d, h, mi, s, wday, yday) = civil_from_posix(posix + UTC_OFFSET_SECONDS);
    let mut out = Vec::with_capacity(0x20);
    out.extend_from_slice(&(y as u16).to_le_bytes());
    out.extend_from_slice(&[mo as u8, d as u8, h as u8, mi as u8, s as u8, 0]);
    out.extend_from_slice(&wday.to_le_bytes());
    out.extend_from_slice(&yday.to_le_bytes());
    let mut name = [0u8; 8];
    name[..ZONE_ABBREVIATION.len()].copy_from_slice(ZONE_ABBREVIATION.as_bytes());
    out.extend_from_slice(&name);
    out.extend_from_slice(&0u32.to_le_bytes()); // sem horário de verão
    out.extend_from_slice(&(UTC_OFFSET_SECONDS as i32).to_le_bytes());
    out
}

fn system_clock_context(offset: i64) -> [u8; 0x20] {
    let mut c = [0u8; 0x20];
    c[0..8].copy_from_slice(&offset.to_le_bytes());
    // time_point = 0: o contexto foi criado no boot.
    c[16..32].copy_from_slice(&STEADY_SOURCE_ID);
    c
}

/// Conteúdo inicial da memória compartilhada de tempo.
pub fn shared_memory_image(boot_posix: i64) -> Vec<u8> {
    let mut m = vec![0u8; SHARED_MEMORY_SIZE];
    let mut steady = [0u8; 0x18];
    steady[8..24].copy_from_slice(&STEADY_SOURCE_ID);
    for i in 0..2 {
        m[0x08 + i * 0x18..0x20 + i * 0x18].copy_from_slice(&steady);
    }
    let ctx = system_clock_context(boot_posix);
    for base in [0x38usize, 0x80] {
        for i in 0..2 {
            let at = base + 8 + i * 0x20;
            m[at..at + 0x20].copy_from_slice(&ctx);
        }
    }
    m
}

/// IStaticService.
pub struct StaticService {
    name: &'static str,
    boot_posix: i64,
    shared_memory: Option<u32>,
}

impl StaticService {
    pub fn new(name: &'static str) -> Self {
        Self {
            name,
            boot_posix: host_posix_now(),
            shared_memory: None,
        }
    }
}

impl Service for StaticService {
    fn name(&self) -> &str {
        self.name
    }

    fn call(&mut self, k: &mut Process, c: &mut Call) -> Outcome {
        let boot = self.boot_posix;
        match c.req.command_id {
            // GetStandardUserSystemClock / NetworkSystemClock / LocalSystemClock
            0 | 1 | 4 => c
                .new_objects
                .push(Box::new(SystemClock { boot_posix: boot })),
            // GetStandardSteadyClock
            2 => c.new_objects.push(Box::new(SteadyClock)),
            // GetTimeZoneService
            3 => c.new_objects.push(Box::new(TimeZoneService)),
            // IsStandardUserSystemClockAutomaticCorrectionEnabled -> bool
            100 => c.resp.push_u32(0),
            // GetSharedMemoryNativeHandle -> copy handle
            20 => {
                let h = match self.shared_memory {
                    Some(h) => h,
                    None => {
                        let (id, h) = k.create_shared_memory(SHARED_MEMORY_SIZE);
                        k.write_shared_memory(id, 0, &shared_memory_image(boot));
                        self.shared_memory = Some(h);
                        h
                    }
                };
                let copy = k.duplicate_handle(h).expect("handle válido");
                c.resp.copy_handles.push(copy);
            }
            _ => return c.unimplemented(self.name),
        }
        Outcome::Reply
    }
}

/// ISystemClock.
struct SystemClock {
    boot_posix: i64,
}

impl Service for SystemClock {
    fn name(&self) -> &str {
        "ISystemClock"
    }

    fn call(&mut self, k: &mut Process, c: &mut Call) -> Outcome {
        match c.req.command_id {
            // GetCurrentTime -> u64
            0 => c
                .resp
                .push_u64((self.boot_posix + steady_seconds(k.ticks())) as u64),
            // GetSystemClockContext -> SystemClockContext
            2 => c.resp.push_bytes(&system_clock_context(self.boot_posix)),
            _ => return c.unimplemented("ISystemClock"),
        }
        Outcome::Reply
    }
}

/// ISteadyClock.
struct SteadyClock;

impl Service for SteadyClock {
    fn name(&self) -> &str {
        "ISteadyClock"
    }

    fn call(&mut self, k: &mut Process, c: &mut Call) -> Outcome {
        match c.req.command_id {
            // GetCurrentTimePoint -> { s64 time_point; Uuid source_id }
            0 => {
                c.resp.push_u64(steady_seconds(k.ticks()) as u64);
                c.resp.push_bytes(&STEADY_SOURCE_ID);
            }
            _ => return c.unimplemented("ISteadyClock"),
        }
        Outcome::Reply
    }
}

/// ITimeZoneService.
struct TimeZoneService;

impl Service for TimeZoneService {
    fn name(&self) -> &str {
        "ITimeZoneService"
    }

    fn call(&mut self, _k: &mut Process, c: &mut Call) -> Outcome {
        match c.req.command_id {
            // GetDeviceLocationName -> LocationName (0x24)
            0 => {
                let mut name = [0u8; 0x24];
                name[..LOCATION_NAME.len()].copy_from_slice(LOCATION_NAME.as_bytes());
                c.resp.push_bytes(&name);
            }
            // ToCalendarTimeWithMyRule(u64 posix) -> CalendarTime + AdditionalInfo
            101 => {
                let posix = c.req.u64_at(0) as i64;
                c.resp.push_bytes(&calendar_time_with_my_rule(posix));
            }
            _ => return c.unimplemented("ITimeZoneService"),
        }
        Outcome::Reply
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn civil_dates() {
        assert_eq!(civil_from_posix(0), (1970, 1, 1, 0, 0, 0, 4, 0));
        // 2000-02-29 12:34:56 UTC (ano bissexto, terça)
        assert_eq!(
            civil_from_posix(951_827_696),
            (2000, 2, 29, 12, 34, 56, 2, 59)
        );
        // 2026-11-30 03:00:00 UTC (segunda)
        assert_eq!(
            civil_from_posix(1_796_007_600),
            (2026, 11, 30, 3, 0, 0, 1, 333)
        );
        // antes de 1970
        assert_eq!(civil_from_posix(-1), (1969, 12, 31, 23, 59, 59, 3, 364));
    }

    #[test]
    fn calendar_layout_and_offset() {
        // 2026-11-30 03:00 UTC = 00:00 em São Paulo
        let b = calendar_time_with_my_rule(1_796_007_600);
        assert_eq!(b.len(), 0x20);
        assert_eq!(u16::from_le_bytes([b[0], b[1]]), 2026);
        assert_eq!(&b[2..7], &[11, 30, 0, 0, 0]);
        assert_eq!(&b[16..19], b"-03");
        assert_eq!(i32::from_le_bytes(b[28..32].try_into().unwrap()), -10_800);
    }

    #[test]
    fn shared_memory_layout_matches_libnx_reader() {
        let m = shared_memory_image(1_000);
        // contador 0 → libnx lê a primeira cópia
        assert_eq!(&m[0x10..0x20], &STEADY_SOURCE_ID);
        assert_eq!(i64::from_le_bytes(m[0x40..0x48].try_into().unwrap()), 1_000);
        assert_eq!(&m[0x50..0x60], &STEADY_SOURCE_ID);
        assert_eq!(i64::from_le_bytes(m[0x88..0x90].try_into().unwrap()), 1_000);
    }

    #[test]
    fn steady_seconds_at_19_2_mhz() {
        assert_eq!(steady_seconds(19_200_000), 1);
        assert_eq!(steady_seconds(19_199_999), 0);
    }
}
