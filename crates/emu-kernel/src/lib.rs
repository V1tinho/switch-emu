//! HLE do kernel Horizon (Fase 4): um processo com uma thread, as SVCs mais
//! básicas e o ambiente de entrada que o hbloader monta para um NRO.
//!
//! Referências públicas: `svc.h`/`svc.s` (números e ABI das SVCs), `env.h`
//! (ConfigEntry) e `switch_crt0.s` (entrada do NRO) da libnx.
//!
//! Limites atuais, de propósito explícitos: uma única thread, sem IPC. Quando
//! o programa pede algo que não existe (um serviço via `svcConnectToNamedPort`,
//! criar threads...), a execução para com [`Stop::Unimplemented`] dizendo
//! exatamente o quê.

use emu_cpu::{Access, Cpu, Exception, Step};
use emu_loader::{LoadError, load_nro};
use emu_mem::{AddressSpace, MemState, PAGE_SIZE, Perm};
use thiserror::Error;

// ---------------------------------------------------------------- layout

/// Onde o NRO é carregado.
pub const CODE_BASE: u64 = 0x800_0000;
/// Região "ASLR" (todo o espaço do aplicativo, 39 bits).
pub const ASLR_BASE: u64 = 0x800_0000;
pub const ASLR_SIZE: u64 = (1 << 39) - ASLR_BASE;
pub const HEAP_BASE: u64 = 0x10_0000_0000;
pub const HEAP_REGION_SIZE: u64 = 0x10_0000_0000;
pub const ALIAS_BASE: u64 = 0x20_0000_0000;
pub const ALIAS_SIZE: u64 = 0x10_0000_0000;
pub const STACK_REGION_BASE: u64 = 0x30_0000_0000;
pub const STACK_REGION_SIZE: u64 = 0x1_0000_0000;
pub const MAIN_STACK_SIZE: u64 = 0x10_0000;
pub const MAIN_STACK_TOP: u64 = STACK_REGION_BASE + STACK_REGION_SIZE;
/// Página de TLS da thread principal (TPIDRRO_EL0 aponta para cá).
pub const TLS_ADDR: u64 = STACK_REGION_BASE;
/// Página com a lista de ConfigEntry passada em x0.
pub const ENV_ADDR: u64 = STACK_REGION_BASE + PAGE_SIZE;
/// Endereço de retorno (x30) da entrada do NRO. Não é mapeado: quando o
/// programa retorna para cá, a busca falha e sabemos que ele terminou.
pub const LOADER_RETURN: u64 = 0x1000;
/// Memória total "física" anunciada ao processo.
pub const TOTAL_MEMORY: u64 = 0x1_0000_0000;

pub const CUR_THREAD: u64 = 0xFFFF_8000;
pub const CUR_PROCESS: u64 = 0xFFFF_8001;

// ---------------------------------------------------------------- resultados

/// Códigos de resultado do kernel (módulo 1): `(descrição << 9) | 1`.
pub mod result {
    pub const SUCCESS: u64 = 0;
    pub const INVALID_SIZE: u64 = (101 << 9) | 1;
    pub const INVALID_ADDRESS: u64 = (102 << 9) | 1;
    pub const OUT_OF_MEMORY: u64 = (103 << 9) | 1;
    pub const INVALID_CURRENT_MEMORY: u64 = (106 << 9) | 1;
    pub const INVALID_MEMORY_REGION: u64 = (110 << 9) | 1;
    pub const INVALID_HANDLE: u64 = (114 << 9) | 1;
    pub const TIMED_OUT: u64 = (117 << 9) | 1;
    pub const INVALID_ENUM_VALUE: u64 = (120 << 9) | 1;
}

/// Nome das SVCs (para mensagens), conforme `svc.s` da libnx.
pub fn svc_name(id: u16) -> &'static str {
    const NAMES: [&str; 0x2E] = [
        "?",
        "SetHeapSize",
        "SetMemoryPermission",
        "SetMemoryAttribute",
        "MapMemory",
        "UnmapMemory",
        "QueryMemory",
        "ExitProcess",
        "CreateThread",
        "StartThread",
        "ExitThread",
        "SleepThread",
        "GetThreadPriority",
        "SetThreadPriority",
        "GetThreadCoreMask",
        "SetThreadCoreMask",
        "GetCurrentProcessorNumber",
        "SignalEvent",
        "ClearEvent",
        "MapSharedMemory",
        "UnmapSharedMemory",
        "CreateTransferMemory",
        "CloseHandle",
        "ResetSignal",
        "WaitSynchronization",
        "CancelSynchronization",
        "ArbitrateLock",
        "ArbitrateUnlock",
        "WaitProcessWideKeyAtomic",
        "SignalProcessWideKey",
        "GetSystemTick",
        "ConnectToNamedPort",
        "SendSyncRequestLight",
        "SendSyncRequest",
        "SendSyncRequestWithUserBuffer",
        "SendAsyncRequestWithUserBuffer",
        "GetProcessId",
        "GetThreadId",
        "Break",
        "OutputDebugString",
        "ReturnFromException",
        "GetInfo",
        "FlushEntireDataCache",
        "FlushDataCache",
        "MapPhysicalMemory",
        "UnmapPhysicalMemory",
    ];
    NAMES.get(id as usize).copied().unwrap_or("?")
}

// ---------------------------------------------------------------- processo

/// Por que a execução parou.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Stop {
    /// `svcExitProcess`.
    Exited,
    /// O programa retornou da função de entrada (`ret` para o loader); `x0` final.
    Returned { x0: u64 },
    /// `svcBreak` (normalmente um panic/abort do programa).
    Break { reason: u64, info: u64 },
    /// O programa precisou de algo que o emulador ainda não tem.
    Unimplemented { what: String, pc: u64 },
    /// Instrução indefinida ou acesso inválido à memória.
    Crashed(Exception),
    /// Limite de instruções atingido (o programa continua executável).
    StepLimit,
}

impl std::fmt::Display for Stop {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Stop::Exited => write!(f, "o programa terminou (svcExitProcess)"),
            Stop::Returned { x0 } => write!(f, "o programa retornou ao loader (x0 = {x0:#x})"),
            Stop::Break { reason, info } => {
                write!(
                    f,
                    "o programa abortou (svcBreak, motivo {reason:#x}, info {info:#x})"
                )
            }
            Stop::Unimplemented { what, pc } => write!(f, "não implementado: {what} (pc={pc:#x})"),
            Stop::Crashed(e) => write!(f, "falha: {e}"),
            Stop::StepLimit => write!(f, "limite de instruções atingido"),
        }
    }
}

#[derive(Debug, Error)]
pub enum BootError {
    #[error("não foi possível carregar o NRO: {0}")]
    Load(#[from] LoadError),
    #[error("erro ao preparar a memória: {0}")]
    Map(#[from] emu_mem::MemError),
}

pub struct Process {
    pub cpu: Cpu,
    pub mem: AddressSpace,
    heap_size: u64,
    /// Texto enviado por `svcOutputDebugString`.
    pub output: String,
    /// Eventos do kernel (SVCs notáveis), para depuração.
    pub log: Vec<String>,
    /// Faixas movidas por `svcMapMemory`: (destino, origem, tamanho).
    aliases: Vec<(u64, u64, u64)>,
    rng: u64,
}

/// Uma entrada `ConfigEntry` da libnx: `u32 Key; u32 Flags; u64 Value[2]`.
fn config_entry(key: u32, flags: u32, v0: u64, v1: u64) -> [u8; 24] {
    let mut e = [0u8; 24];
    e[0..4].copy_from_slice(&key.to_le_bytes());
    e[4..8].copy_from_slice(&flags.to_le_bytes());
    e[8..16].copy_from_slice(&v0.to_le_bytes());
    e[16..24].copy_from_slice(&v1.to_le_bytes());
    e
}

/// SVCs que o processo pode usar; vai na dica `SyscallAvailableHint`.
const IMPLEMENTED_SVCS: &[u16] = &[
    0x01, 0x02, 0x03, 0x04, 0x05, 0x06, 0x07, 0x0B, 0x0C, 0x0D, 0x0E, 0x0F, 0x10, 0x16, 0x1A, 0x1B,
    0x1C, 0x1D, 0x1E, 0x24, 0x25, 0x26, 0x27, 0x29, 0x2A, 0x2B,
];

impl Process {
    /// Carrega um NRO e prepara a thread principal como o hbloader faria.
    pub fn from_nro(file: &[u8]) -> Result<Self, BootError> {
        let mut mem = AddressSpace::new();
        let nro = load_nro(file, &mut mem, CODE_BASE)?;
        mem.map(
            MAIN_STACK_TOP - MAIN_STACK_SIZE,
            MAIN_STACK_SIZE,
            Perm::RW,
            MemState::Normal,
        )?;
        mem.map(TLS_ADDR, PAGE_SIZE, Perm::RW, MemState::ThreadLocal)?;
        mem.map(ENV_ADDR, PAGE_SIZE, Perm::RW, MemState::Normal)?;

        // Contexto de entrada (env.h). Strings ficam no fim da mesma página.
        let loader_info = b"switch-emu\0";
        let info_addr = ENV_ADDR + 0x800;
        mem.write_privileged(info_addr, loader_info)
            .expect("mapeado");
        let (mut hint0, mut hint1) = (0u64, 0u64);
        for &s in IMPLEMENTED_SVCS {
            if s < 64 {
                hint0 |= 1 << s;
            } else {
                hint1 |= 1 << (s - 64);
            }
        }
        const APPLET_TYPE_NONE: i64 = -2;
        let entries = [
            config_entry(1, 1, CUR_THREAD, 0),              // MainThreadHandle
            config_entry(7, 0, APPLET_TYPE_NONE as u64, 0), // AppletType
            config_entry(6, 0, hint0, hint1),               // SyscallAvailableHint
            config_entry(0, 0, info_addr, loader_info.len() as u64 - 1), // EndOfList (+ info do loader)
        ];
        for (i, e) in entries.iter().enumerate() {
            mem.write_privileged(ENV_ADDR + i as u64 * 24, e)
                .expect("mapeado");
        }

        let mut cpu = Cpu::new();
        cpu.pc = nro.entry;
        cpu.sp = MAIN_STACK_TOP;
        cpu.regs[0] = ENV_ADDR;
        cpu.regs[1] = u64::MAX;
        cpu.regs[30] = LOADER_RETURN;
        cpu.tpidrro_el0 = TLS_ADDR;

        Ok(Self {
            cpu,
            mem,
            heap_size: 0,
            output: String::new(),
            log: vec![format!(
                "NRO carregado em {:#x} ({} KiB); pilha em {:#x}",
                nro.base,
                nro.size / 1024,
                MAIN_STACK_TOP - MAIN_STACK_SIZE
            )],
            aliases: Vec::new(),
            rng: 0x2545_F491_4F6C_DD1D,
        })
    }

    /// Executa até parar ou até `max_steps` instruções.
    pub fn run(&mut self, max_steps: u64) -> Stop {
        for _ in 0..max_steps {
            match self.cpu.step(&mut self.mem) {
                Ok(Step::Continue) => {}
                Ok(Step::Svc(id)) => {
                    if let Some(stop) = self.svc(id) {
                        return stop;
                    }
                }
                Err(Exception::Memory { pc, fault })
                    if pc == LOADER_RETURN && fault.access == Access::Fetch =>
                {
                    return Stop::Returned { x0: self.cpu.x(0) };
                }
                Err(e) => return Stop::Crashed(e),
            }
        }
        Stop::StepLimit
    }

    fn ret(&mut self, code: u64) {
        self.cpu.set_x(0, code);
    }

    fn unimplemented(&self, what: String) -> Option<Stop> {
        Some(Stop::Unimplemented {
            what,
            pc: self.cpu.pc.wrapping_sub(4),
        })
    }

    /// Trata uma SVC. `None` = continuar executando.
    fn svc(&mut self, id: u16) -> Option<Stop> {
        let x = |n: u8| self.cpu.x(n);
        match id {
            0x01 => self.set_heap_size(x(1)),
            0x02 => {
                // SetMemoryPermission(addr, size, perm): só R, RW ou nenhum.
                let (addr, size, perm) = (x(0), x(1), x(2));
                let code = match perm {
                    0 | 1 | 3 => match self.mem.protect(addr, size, Perm(perm as u8)) {
                        Ok(()) => result::SUCCESS,
                        Err(_) => result::INVALID_CURRENT_MEMORY,
                    },
                    _ => result::INVALID_ENUM_VALUE,
                };
                self.ret(code);
            }
            0x03 | 0x0B | 0x0D | 0x0F | 0x16 | 0x1A | 0x1B | 0x1D | 0x2A | 0x2B => {
                // SetMemoryAttribute, SleepThread, SetThreadPriority, SetThreadCoreMask,
                // CloseHandle, ArbitrateLock/Unlock, SignalProcessWideKey, Flush*Cache:
                // com uma única thread e sem cache emulado, não há nada a fazer.
                self.ret(result::SUCCESS);
            }
            0x04 => {
                let code = self.map_memory(x(0), x(1), x(2));
                self.ret(code);
            }
            0x05 => {
                let code = self.unmap_memory(x(0), x(1), x(2));
                self.ret(code);
            }
            0x06 => {
                let code = self.query_memory(x(0), x(2));
                self.ret(code);
                self.cpu.set_x(1, 0); // PageInfo
            }
            0x07 => {
                self.log.push("svcExitProcess".into());
                return Some(Stop::Exited);
            }
            0x0C => {
                self.ret(result::SUCCESS);
                self.cpu.set_x(1, 0x2C);
            }
            0x0E => {
                self.ret(result::SUCCESS);
                self.cpu.set_x(1, 0); // núcleo preferido
                self.cpu.set_x(2, 1); // máscara de afinidade
            }
            0x10 => self.ret(0),
            0x1C => {
                // WaitProcessWideKeyAtomic: ninguém vai sinalizar (uma thread só).
                self.ret(result::TIMED_OUT);
            }
            0x1E => {
                let t = self.cpu.ticks;
                self.cpu.set_x(0, t);
            }
            0x1F => {
                let name = self.read_c_string(x(1), 12);
                return self.unimplemented(format!(
                    "o programa pediu o serviço \"{name}\" (svcConnectToNamedPort); serviços IPC ainda não existem"
                ));
            }
            0x24 => {
                self.ret(result::SUCCESS);
                self.cpu.set_x(1, 0x51);
            }
            0x25 => {
                self.ret(result::SUCCESS);
                self.cpu.set_x(1, 1);
            }
            0x26 => {
                let (reason, info) = (x(0), x(1));
                // Bit 31: só notificação (ex.: carregamento de DLL); o programa continua.
                if reason & 0x8000_0000 != 0 {
                    self.ret(result::SUCCESS);
                } else {
                    self.log
                        .push(format!("svcBreak({reason:#x}, {info:#x}, {:#x})", x(2)));
                    return Some(Stop::Break { reason, info });
                }
            }
            0x27 => {
                let (ptr, len) = (x(0), x(1));
                let mut buf = vec![0u8; len.min(0x10_0000) as usize];
                match self.mem.read_privileged(ptr, &mut buf) {
                    Ok(()) => {
                        self.output.push_str(&String::from_utf8_lossy(&buf));
                        self.ret(result::SUCCESS);
                    }
                    Err(_) => self.ret(result::INVALID_CURRENT_MEMORY),
                }
            }
            0x29 => match self.get_info(x(1), x(2), x(3)) {
                Ok(v) => {
                    self.ret(result::SUCCESS);
                    self.cpu.set_x(1, v);
                }
                Err(code) => self.ret(code),
            },
            _ => {
                return self.unimplemented(format!("svc {:#x} ({})", id, svc_name(id)));
            }
        }
        None
    }

    fn set_heap_size(&mut self, size: u64) {
        if !size.is_multiple_of(0x20_0000) {
            return self.ret(result::INVALID_SIZE);
        }
        if size > HEAP_REGION_SIZE || size > TOTAL_MEMORY {
            return self.ret(result::OUT_OF_MEMORY);
        }
        let cur = self.heap_size;
        let r = if size > cur {
            self.mem
                .map(HEAP_BASE + cur, size - cur, Perm::RW, MemState::Heap)
        } else if size < cur {
            self.mem.unmap(HEAP_BASE + size, cur - size)
        } else {
            Ok(())
        };
        match r {
            Ok(()) => {
                self.heap_size = size;
                self.log.push(format!("svcSetHeapSize({:#x})", size));
                self.ret(result::SUCCESS);
                self.cpu.set_x(1, HEAP_BASE);
            }
            Err(_) => self.ret(result::INVALID_CURRENT_MEMORY),
        }
    }

    /// `svcMapMemory`: no Horizon, destino e origem passam a apontar para a
    /// mesma memória física e a origem fica inacessível. Como a origem fica
    /// inacessível, mover os bytes é equivalente.
    fn map_memory(&mut self, dst: u64, src: u64, size: u64) -> u64 {
        if !dst.is_multiple_of(PAGE_SIZE) || !src.is_multiple_of(PAGE_SIZE) {
            return result::INVALID_ADDRESS;
        }
        if size == 0 || !size.is_multiple_of(PAGE_SIZE) {
            return result::INVALID_SIZE;
        }
        let in_stack =
            dst >= STACK_REGION_BASE && dst + size <= STACK_REGION_BASE + STACK_REGION_SIZE;
        let in_alias = dst >= ALIAS_BASE && dst + size <= ALIAS_BASE + ALIAS_SIZE;
        if !in_stack && !in_alias {
            return result::INVALID_MEMORY_REGION;
        }
        let mut data = vec![0u8; size as usize];
        if self.mem.query(src).state != MemState::Heap
            || self.mem.read_privileged(src, &mut data).is_err()
        {
            return result::INVALID_CURRENT_MEMORY;
        }
        if self.mem.map(dst, size, Perm::RW, MemState::Normal).is_err() {
            return result::INVALID_CURRENT_MEMORY;
        }
        self.mem
            .write_privileged(dst, &data)
            .expect("acabou de ser mapeado");
        self.mem.protect(src, size, Perm::NONE).expect("lido acima");
        self.aliases.push((dst, src, size));
        result::SUCCESS
    }

    fn unmap_memory(&mut self, dst: u64, src: u64, size: u64) -> u64 {
        let Some(i) = self.aliases.iter().position(|&a| a == (dst, src, size)) else {
            return result::INVALID_MEMORY_REGION;
        };
        let mut data = vec![0u8; size as usize];
        self.mem
            .read_privileged(dst, &mut data)
            .expect("mapeado por map_memory");
        self.mem.unmap(dst, size).expect("mapeado por map_memory");
        self.mem
            .protect(src, size, Perm::RW)
            .expect("protegido por map_memory");
        self.mem.write_privileged(src, &data).expect("mapeado");
        self.aliases.remove(i);
        result::SUCCESS
    }

    /// Escreve um `MemoryInfo` (0x28 bytes) em `out`.
    fn query_memory(&mut self, out: u64, addr: u64) -> u64 {
        let r = self.mem.query(addr);
        let mut info = [0u8; 0x28];
        info[0..8].copy_from_slice(&r.addr.to_le_bytes());
        info[8..16].copy_from_slice(&r.size.to_le_bytes());
        info[16..20].copy_from_slice(&(r.state as u32).to_le_bytes());
        info[24..28].copy_from_slice(&(r.perm.0 as u32).to_le_bytes());
        match self.mem.write_privileged(out, &info) {
            Ok(()) => result::SUCCESS,
            Err(_) => result::INVALID_CURRENT_MEMORY,
        }
    }

    fn get_info(&mut self, id0: u64, handle: u64, id1: u64) -> Result<u64, u64> {
        let process = handle == CUR_PROCESS;
        let used = self.mem.mapped_bytes();
        let v = match id0 {
            0 if process => 0xF,                   // CoreMask
            1 if process => 0xFFFF_FFFF_FFFF_FFFF, // PriorityMask
            2 if process => ALIAS_BASE,
            3 if process => ALIAS_SIZE,
            4 if process => HEAP_BASE,
            5 if process => HEAP_REGION_SIZE,
            6 | 21 if process => TOTAL_MEMORY,
            7 | 22 if process => used,
            8 => 0, // DebuggerAttached
            9 => 0, // ResourceLimit: sem handle
            11 if id1 < 4 => {
                // RandomEntropy: xorshift determinístico (reprodutível nos testes).
                self.rng ^= self.rng << 13;
                self.rng ^= self.rng >> 7;
                self.rng ^= self.rng << 17;
                self.rng
            }
            12 if process => ASLR_BASE,
            13 if process => ASLR_SIZE,
            14 if process => STACK_REGION_BASE,
            15 if process => STACK_REGION_SIZE,
            16 | 17 if process => 0,                // SystemResourceSize*
            18 if process => 0x0100_0000_0000_1000, // ProgramId fictício de homebrew
            20 if process => 0,                     // UserExceptionContextAddress
            23 if process => 1,                     // IsApplication
            24 if process => 32,                    // FreeThreadCount
            28 if process => 0,                     // AliasRegionExtraSize
            _ if !process && (id0 <= 7 || (12..=24).contains(&id0)) => {
                return Err(result::INVALID_HANDLE);
            }
            _ => return Err(result::INVALID_ENUM_VALUE),
        };
        Ok(v)
    }

    fn read_c_string(&mut self, addr: u64, max: usize) -> String {
        let mut out = Vec::new();
        for i in 0..max as u64 {
            let mut b = [0u8];
            if self.mem.read_privileged(addr + i, &mut b).is_err() || b[0] == 0 {
                break;
            }
            out.push(b[0]);
        }
        String::from_utf8_lossy(&out).into_owned()
    }
}

#[cfg(test)]
mod tests;
