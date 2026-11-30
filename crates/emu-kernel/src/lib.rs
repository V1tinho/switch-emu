//! HLE do kernel Horizon: processo com várias threads, escalonador,
//! sincronização (mutex/condvar/eventos/espera) e IPC com serviços HLE.
//!
//! Referências: libnx (`svc.h`/`svc.s`, `env.h`, `switch_crt0.s`, `sf/*.h`) e
//! o kernel do Eden (fork do yuzu, GPL): a semântica de ArbitrateLock/Unlock e
//! WaitProcessWideKeyAtomic/SignalProcessWideKey segue
//! `src/core/hle/kernel/k_condition_variable.cpp`.
//!
//! Escalonamento: um núcleo emulado. Roda a thread pronta de maior prioridade
//! (menor número); empates em round-robin, com fatia de tempo. O "tempo" é o
//! número de instruções executadas (o mesmo contador de CNTVCT_EL0); quando
//! todas as threads esperam com prazo, o relógio avança até o prazo mais próximo.

pub mod display;
pub mod ipc;
pub mod services;

use std::collections::{BTreeMap, HashMap};

use emu_cpu::{Access, Bus, Cpu, Exception, Step};
use emu_loader::{LoadError, load_nro};
use emu_mem::{AddressSpace, MemState, PAGE_SIZE, Perm};
use thiserror::Error;

use crate::ipc::{CommandType, HANDLE_WAIT_MASK, MESSAGE_SIZE, Request, Response};
use crate::services::{Call, Outcome, Service};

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
/// TLS das outras threads: uma página cada, a partir daqui.
pub const THREAD_TLS_BASE: u64 = STACK_REGION_BASE + 0x10_0000;
/// Endereço de retorno (x30) da entrada do NRO. Não é mapeado: quando o
/// programa retorna para cá, a busca falha e sabemos que ele terminou.
pub const LOADER_RETURN: u64 = 0x1000;
/// Memória total "física" anunciada ao processo.
pub const TOTAL_MEMORY: u64 = 0x1_0000_0000;

pub const CUR_THREAD: u32 = 0xFFFF_8000;
pub const CUR_PROCESS: u32 = 0xFFFF_8001;

/// Instruções por fatia de tempo antes de passar a vez a outra thread de mesma prioridade.
pub const TIME_SLICE: u64 = 20_000;
/// Versão do Horizon anunciada no contexto de entrada (EntryType_HosVersion).
pub const HOS_VERSION: (u32, u32, u32) = (18, 1, 0);

// ---------------------------------------------------------------- resultados

/// Códigos de resultado do kernel (módulo 1): `(descrição << 9) | 1`.
pub mod result {
    pub const SUCCESS: u64 = 0;
    pub const INVALID_SIZE: u64 = (101 << 9) | 1;
    pub const INVALID_ADDRESS: u64 = (102 << 9) | 1;
    pub const OUT_OF_MEMORY: u64 = (103 << 9) | 1;
    pub const INVALID_CURRENT_MEMORY: u64 = (106 << 9) | 1;
    pub const INVALID_PRIORITY: u64 = (112 << 9) | 1;
    pub const INVALID_MEMORY_REGION: u64 = (110 << 9) | 1;
    pub const INVALID_HANDLE: u64 = (114 << 9) | 1;
    pub const TIMED_OUT: u64 = (117 << 9) | 1;
    pub const CANCELLED: u64 = (118 << 9) | 1;
    pub const OUT_OF_RANGE: u64 = (119 << 9) | 1;
    pub const INVALID_ENUM_VALUE: u64 = (120 << 9) | 1;
    pub const NOT_FOUND: u64 = (121 << 9) | 1;
    pub const INVALID_STATE: u64 = (125 << 9) | 1;
    pub const SESSION_CLOSED: u64 = (123 << 9) | 1;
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
    match id {
        0x45 => "CreateEvent",
        _ => NAMES.get(id as usize).copied().unwrap_or("?"),
    }
}

/// Converte nanossegundos para ticks do contador (19,2 MHz), arredondando para cima.
pub fn ns_to_ticks(ns: u64) -> u64 {
    (ns as u128 * 192).div_ceil(10_000) as u64
}

// ---------------------------------------------------------------- objetos

/// Por que a execução parou.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Stop {
    /// `svcExitProcess`, ou a última thread terminou.
    Exited,
    /// O programa retornou da função de entrada (`ret` para o loader); `x0` final.
    Returned { x0: u64 },
    /// `svcBreak` (normalmente um panic/abort do programa).
    Break { reason: u64, info: u64 },
    /// O programa precisou de algo que o emulador ainda não tem.
    Unimplemented { what: String, pc: u64 },
    /// Instrução indefinida ou acesso inválido à memória.
    Crashed(Exception),
    /// Todas as threads estão bloqueadas sem prazo: nada mais pode acontecer.
    Deadlock,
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
            Stop::Deadlock => write!(
                f,
                "todas as threads ficaram bloqueadas para sempre (deadlock)"
            ),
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ThreadState {
    /// Criada por svcCreateThread, ainda não iniciada.
    Created,
    Runnable,
    Waiting,
    Terminated,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Wait {
    None,
    Sleep,
    /// Esperando um mutex (ArbitrateLock), ou readquirindo depois de um sinal.
    Mutex,
    /// Esperando numa variável de condição.
    CondVar,
    /// WaitSynchronization: handles esperados.
    Sync(Vec<u32>),
}

pub struct Thread {
    pub id: u64,
    pub handle: u32,
    pub cpu: Cpu,
    pub state: ThreadState,
    pub priority: i32,
    pub tls: u64,
    wait: Wait,
    deadline: Option<u64>,
    last_run: u64,
    cancel_pending: bool,
    /// Dono do mutex que esta thread espera.
    lock_owner: Option<usize>,
    /// Threads esperando mutexes que esta thread segura.
    mutex_waiters: Vec<usize>,
    /// Endereço do mutex esperado e o valor (tag) a escrever ao recebê-lo.
    address_key: u64,
    address_key_value: u32,
    /// Chave da variável de condição esperada.
    cv_key: Option<u64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum KObject {
    Thread(usize),
    Session(u32),
    SharedMemory(usize),
    /// Memória de transferência (svcCreateTransferMemory): endereço e tamanho.
    TransferMemory(u64, u64),
    ReadableEvent(usize),
    WritableEvent(usize),
}

/// Sessão IPC: aponta para um objeto de serviço, ou para um domínio (vários
/// objetos endereçados por id). Clones de uma sessão em domínio compartilham
/// o mesmo domínio.
#[derive(Clone, Copy)]
enum Session {
    Single(u32),
    Domain(u32),
}

struct Domain {
    objects: BTreeMap<u32, u32>,
    next: u32,
}

/// Memória compartilhada entre um serviço HLE e o processo.
struct SharedMemory {
    data: Vec<u8>,
    /// Endereço onde o processo a mapeou.
    mapped_at: Option<u64>,
}

// ---------------------------------------------------------------- processo

/// Contadores de eventos do kernel (diagnóstico e testes).
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Stats {
    /// Vezes que uma thread bloqueou esperando um mutex (ArbitrateLock).
    pub mutex_waits: u64,
    /// Vezes que uma thread bloqueou numa variável de condição.
    pub condvar_waits: u64,
    pub ipc_requests: u64,
    pub context_switches: u64,
}

pub struct Process {
    pub mem: AddressSpace,
    pub threads: Vec<Thread>,
    current: usize,
    /// Relógio global em ticks (instruções executadas por todas as threads).
    ticks: u64,
    heap_size: u64,
    /// Texto enviado por `svcOutputDebugString`.
    pub output: String,
    /// Eventos do kernel (SVCs notáveis), para depuração.
    pub log: Vec<String>,
    /// Faixas movidas por `svcMapMemory`: (destino, origem, tamanho).
    aliases: Vec<(u64, u64, u64)>,
    rng: u64,
    handles: HashMap<u32, KObject>,
    next_handle: u32,
    events: Vec<bool>,
    sessions: HashMap<u32, Session>,
    next_session: u32,
    domains: HashMap<u32, Domain>,
    next_domain: u32,
    shared_memories: Vec<SharedMemory>,
    service_objects: HashMap<u32, Box<dyn Service>>,
    next_object: u32,
    /// Durante uma chamada de serviço, o objeto sai do mapa; o id fica aqui.
    resched: bool,
    run_seq: u64,
    pub stats: Stats,
    /// Pasta do computador que faz o papel do cartão SD (`None` = sem cartão).
    pub sdmc_root: Option<std::path::PathBuf>,
    /// Estado do driver da GPU (nvmap) e da tela (filas de buffers, último quadro).
    pub gpu: display::Gpu,
    pub display: display::Display,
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
    0x01, 0x02, 0x03, 0x04, 0x05, 0x06, 0x07, 0x08, 0x09, 0x0A, 0x0B, 0x0C, 0x0D, 0x0E, 0x0F, 0x10,
    0x11, 0x12, 0x13, 0x14, 0x15, 0x16, 0x17, 0x18, 0x19, 0x1A, 0x1B, 0x1C, 0x1D, 0x1E, 0x1F, 0x21,
    0x24, 0x25, 0x26, 0x27, 0x29, 0x2A, 0x2B, 0x45,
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

        let mut cpu = Cpu::new();
        cpu.pc = nro.entry;
        cpu.sp = MAIN_STACK_TOP;
        cpu.regs[0] = ENV_ADDR;
        cpu.regs[1] = u64::MAX;
        cpu.regs[30] = LOADER_RETURN;
        cpu.tpidrro_el0 = TLS_ADDR;

        let mut p = Self {
            mem,
            threads: Vec::new(),
            current: 0,
            ticks: 0,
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
            handles: HashMap::new(),
            next_handle: 0x1001,
            events: Vec::new(),
            sessions: HashMap::new(),
            next_session: 1,
            domains: HashMap::new(),
            next_domain: 1,
            shared_memories: Vec::new(),
            service_objects: HashMap::new(),
            next_object: 1,
            resched: false,
            run_seq: 0,
            stats: Stats::default(),
            sdmc_root: None,
            gpu: display::Gpu::default(),
            display: display::Display::default(),
        };
        let main = p.add_thread(cpu, 0x2C, TLS_ADDR);
        p.threads[main].state = ThreadState::Runnable;
        let main_handle = p.threads[main].handle;

        // Contexto de entrada (env.h). Strings ficam no fim da mesma página.
        let loader_info = b"switch-emu\0";
        let info_addr = ENV_ADDR + 0x800;
        p.mem
            .write_privileged(info_addr, loader_info)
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
        let (maj, min, mic) = HOS_VERSION;
        let entries = [
            config_entry(1, 1, main_handle as u64, 0), // MainThreadHandle
            config_entry(7, 0, APPLET_TYPE_NONE as u64, 0), // AppletType
            config_entry(6, 0, hint0, hint1),          // SyscallAvailableHint
            config_entry(16, 0, ((maj << 16) | (min << 8) | mic) as u64, 0), // HosVersion
            config_entry(0, 0, info_addr, loader_info.len() as u64 - 1), // EndOfList
        ];
        for (i, e) in entries.iter().enumerate() {
            p.mem
                .write_privileged(ENV_ADDR + i as u64 * 24, e)
                .expect("mapeado");
        }
        Ok(p)
    }

    fn add_thread(&mut self, cpu: Cpu, priority: i32, tls: u64) -> usize {
        let idx = self.threads.len();
        let handle = self.add_handle(KObject::Thread(idx));
        self.threads.push(Thread {
            id: idx as u64 + 1,
            handle,
            cpu,
            state: ThreadState::Created,
            priority,
            tls,
            wait: Wait::None,
            deadline: None,
            last_run: 0,
            cancel_pending: false,
            lock_owner: None,
            mutex_waiters: Vec::new(),
            address_key: 0,
            address_key_value: 0,
            cv_key: None,
        });
        idx
    }

    fn add_handle(&mut self, obj: KObject) -> u32 {
        let h = self.next_handle;
        self.next_handle += 1;
        self.handles.insert(h, obj);
        h
    }

    fn lookup(&self, handle: u32) -> Option<KObject> {
        match handle {
            CUR_THREAD => Some(KObject::Thread(self.current)),
            _ => self.handles.get(&handle).copied(),
        }
    }

    /// Cria uma sessão IPC para um serviço HLE e devolve o handle do cliente.
    pub fn new_session(&mut self, svc: Box<dyn Service>) -> u32 {
        let obj = self.add_object(svc);
        let sid = self.next_session;
        self.next_session += 1;
        self.sessions.insert(sid, Session::Single(obj));
        self.add_handle(KObject::Session(sid))
    }

    fn add_object(&mut self, svc: Box<dyn Service>) -> u32 {
        let id = self.next_object;
        self.next_object += 1;
        self.service_objects.insert(id, svc);
        id
    }

    /// Cria uma memória compartilhada (para um serviço) e devolve (id, handle).
    pub fn create_shared_memory(&mut self, size: usize) -> (usize, u32) {
        let id = self.shared_memories.len();
        self.shared_memories.push(SharedMemory {
            data: vec![0; size],
            mapped_at: None,
        });
        (id, self.add_handle(KObject::SharedMemory(id)))
    }

    /// Escreve na memória compartilhada (e na cópia mapeada pelo processo, se houver).
    pub fn write_shared_memory(&mut self, id: usize, offset: usize, bytes: &[u8]) {
        let shm = &mut self.shared_memories[id];
        let end = (offset + bytes.len()).min(shm.data.len());
        if offset >= end {
            return;
        }
        shm.data[offset..end].copy_from_slice(&bytes[..end - offset]);
        if let Some(base) = shm.mapped_at {
            let _ = self
                .mem
                .write_privileged(base + offset as u64, &bytes[..end - offset]);
        }
    }

    /// Duplica um handle (para devolver o mesmo objeto como "copy handle").
    pub fn duplicate_handle(&mut self, h: u32) -> Option<u32> {
        let obj = self.handles.get(&h).copied()?;
        Some(self.add_handle(obj))
    }

    /// Cria um evento; devolve (handle gravável, handle legível).
    /// Sinaliza um evento pelo handle gravável (para serviços HLE).
    pub fn signal_writable_event(&mut self, w: u32) {
        if let Some(KObject::WritableEvent(e)) = self.handles.get(&w).copied() {
            self.signal_event(e);
        }
    }

    pub fn create_event(&mut self) -> (u32, u32) {
        let e = self.events.len();
        self.events.push(false);
        let w = self.add_handle(KObject::WritableEvent(e));
        let r = self.add_handle(KObject::ReadableEvent(e));
        (w, r)
    }

    // ------------------------------------------------------------ acesso

    /// CPU da thread em execução.
    pub fn cpu(&self) -> &Cpu {
        &self.threads[self.current].cpu
    }

    pub fn cpu_mut(&mut self) -> &mut Cpu {
        &mut self.threads[self.current].cpu
    }

    /// Instruções executadas por todas as threads.
    pub fn ticks(&self) -> u64 {
        self.ticks
    }

    fn ret(&mut self, code: u64) {
        self.cpu_mut().set_x(0, code);
    }

    fn set_out(&mut self, reg: u8, v: u64) {
        self.cpu_mut().set_x(reg, v);
    }

    // ------------------------------------------------------------ execução

    /// Executa até parar ou até `max_steps` instruções (somando todas as threads).
    /// O limite conta instruções executadas, não o relógio: dormir não gasta o limite.
    pub fn run(&mut self, max_steps: u64) -> Stop {
        let mut executed = 0u64;
        loop {
            self.wake_expired();
            let Some(next) = self.pick_thread() else {
                // Ninguém pronto: avança o relógio até o próximo prazo, se houver.
                match self.threads.iter().filter_map(|t| t.deadline).min() {
                    Some(d) => {
                        self.ticks = self.ticks.max(d);
                        continue;
                    }
                    None => {
                        return if self
                            .threads
                            .iter()
                            .all(|t| t.state == ThreadState::Terminated)
                        {
                            Stop::Exited
                        } else {
                            Stop::Deadlock
                        };
                    }
                }
            };
            if self.current != next {
                self.stats.context_switches += 1;
            }
            self.current = next;
            self.run_seq += 1;
            self.threads[next].last_run = self.run_seq;
            // Troca de contexto: o monitor exclusivo não sobrevive a ela.
            let ticks = self.ticks;
            let t = &mut self.threads[next];
            t.cpu.ticks = ticks;
            t.cpu.exclusive = None;
            self.resched = false;

            let slice_end = (executed + TIME_SLICE).min(max_steps);
            while executed < slice_end && !self.resched {
                let step = self.threads[self.current].cpu.step(&mut self.mem);
                self.ticks = self.threads[self.current].cpu.ticks;
                executed += 1;
                match step {
                    Ok(Step::Continue) => {}
                    Ok(Step::Svc(id)) => {
                        if let Some(stop) = self.svc(id) {
                            return stop;
                        }
                    }
                    Err(Exception::Memory { pc, fault })
                        if pc == LOADER_RETURN
                            && fault.access == Access::Fetch
                            && self.current == 0 =>
                    {
                        return Stop::Returned {
                            x0: self.cpu().x(0),
                        };
                    }
                    Err(e) => return Stop::Crashed(e),
                }
            }
            if executed >= max_steps {
                return Stop::StepLimit;
            }
        }
    }

    /// Thread pronta de maior prioridade; empates: a que rodou há mais tempo.
    fn pick_thread(&self) -> Option<usize> {
        self.threads
            .iter()
            .enumerate()
            .filter(|(_, t)| t.state == ThreadState::Runnable)
            .min_by_key(|(_, t)| (t.priority, t.last_run))
            .map(|(i, _)| i)
    }

    fn wake_expired(&mut self) {
        let now = self.ticks;
        for i in 0..self.threads.len() {
            if self.threads[i].state == ThreadState::Waiting
                && self.threads[i].deadline.is_some_and(|d| d <= now)
            {
                let code = if self.threads[i].wait == Wait::Sleep {
                    result::SUCCESS
                } else {
                    result::TIMED_OUT
                };
                self.cancel_wait(i);
                self.wake(i, code, None);
            }
        }
    }

    /// Bloqueia a thread atual. `timeout_ns` < 0 = sem prazo.
    fn block(&mut self, wait: Wait, timeout_ns: i64) {
        let deadline = (timeout_ns >= 0).then(|| self.ticks + ns_to_ticks(timeout_ns as u64));
        let t = &mut self.threads[self.current];
        t.state = ThreadState::Waiting;
        t.wait = wait;
        t.deadline = deadline;
        self.resched = true;
    }

    /// Acorda uma thread com o resultado em x0 (e opcionalmente x1).
    fn wake(&mut self, i: usize, code: u64, x1: Option<u64>) {
        let t = &mut self.threads[i];
        t.state = ThreadState::Runnable;
        t.wait = Wait::None;
        t.deadline = None;
        t.cpu.set_x(0, code);
        if let Some(v) = x1 {
            t.cpu.set_x(1, v);
        }
        self.resched = true;
    }

    /// Remove a thread das estruturas de espera (prazo vencido ou cancelamento).
    fn cancel_wait(&mut self, i: usize) {
        if let Some(owner) = self.threads[i].lock_owner.take() {
            self.threads[owner].mutex_waiters.retain(|&w| w != i);
        }
        self.threads[i].cv_key = None;
    }

    fn unimplemented(&self, what: String) -> Option<Stop> {
        Some(Stop::Unimplemented {
            what,
            pc: self.cpu().pc.wrapping_sub(4),
        })
    }

    // ------------------------------------------------------------ SVCs

    /// Trata uma SVC da thread atual. `None` = continuar executando.
    fn svc(&mut self, id: u16) -> Option<Stop> {
        let a: [u64; 8] = std::array::from_fn(|i| self.cpu().x(i as u8));
        match id {
            0x01 => self.set_heap_size(a[1]),
            0x02 => {
                // SetMemoryPermission(addr, size, perm): só R, RW ou nenhum.
                let code = match a[2] {
                    0 | 1 | 3 => match self.mem.protect(a[0], a[1], Perm(a[2] as u8)) {
                        Ok(()) => result::SUCCESS,
                        Err(_) => result::INVALID_CURRENT_MEMORY,
                    },
                    _ => result::INVALID_ENUM_VALUE,
                };
                self.ret(code);
            }
            0x03 | 0x0F | 0x2A | 0x2B => {
                // SetMemoryAttribute, SetThreadCoreMask, Flush*Cache: nada a fazer
                // num núcleo emulado sem cache.
                self.ret(result::SUCCESS);
            }
            0x04 => {
                let code = self.map_memory(a[0], a[1], a[2]);
                self.ret(code);
            }
            0x05 => {
                let code = self.unmap_memory(a[0], a[1], a[2]);
                self.ret(code);
            }
            0x06 => {
                let code = self.query_memory(a[0], a[2]);
                self.ret(code);
                self.set_out(1, 0); // PageInfo
            }
            0x07 => {
                self.log.push("svcExitProcess".into());
                return Some(Stop::Exited);
            }
            0x08 => self.create_thread(a[1], a[2], a[3], a[4] as i32),
            0x09 => {
                let code = match self.lookup(a[0] as u32) {
                    Some(KObject::Thread(t)) if self.threads[t].state == ThreadState::Created => {
                        self.threads[t].state = ThreadState::Runnable;
                        self.resched = true;
                        result::SUCCESS
                    }
                    Some(KObject::Thread(_)) => result::INVALID_STATE,
                    _ => result::INVALID_HANDLE,
                };
                self.ret(code);
            }
            0x0A => {
                self.exit_thread(self.current);
                if self
                    .threads
                    .iter()
                    .all(|t| t.state == ThreadState::Terminated)
                {
                    return Some(Stop::Exited);
                }
            }
            0x0B => {
                let ns = a[0] as i64;
                if ns <= 0 {
                    // 0, -1, -2: só cede a vez.
                    self.resched = true;
                } else {
                    self.block(Wait::Sleep, ns);
                }
            }
            0x0C => match self.lookup(a[1] as u32) {
                Some(KObject::Thread(t)) => {
                    let p = self.threads[t].priority as u64;
                    self.ret(result::SUCCESS);
                    self.set_out(1, p);
                }
                _ => self.ret(result::INVALID_HANDLE),
            },
            0x0D => match self.lookup(a[0] as u32) {
                Some(KObject::Thread(t)) if (0..64).contains(&(a[1] as i64)) => {
                    self.threads[t].priority = a[1] as i32;
                    self.resched = true;
                    self.ret(result::SUCCESS);
                }
                Some(KObject::Thread(_)) => self.ret(result::INVALID_PRIORITY),
                _ => self.ret(result::INVALID_HANDLE),
            },
            0x0E => {
                self.ret(result::SUCCESS);
                self.set_out(1, 0); // núcleo preferido
                self.set_out(2, 0xF); // máscara de afinidade
            }
            0x10 => self.ret(0),
            0x11 => {
                let code = match self.lookup(a[0] as u32) {
                    Some(KObject::WritableEvent(e)) => {
                        self.signal_event(e);
                        result::SUCCESS
                    }
                    _ => result::INVALID_HANDLE,
                };
                self.ret(code);
            }
            0x12 | 0x17 => {
                // ClearEvent (qualquer lado) / ResetSignal (legível; erro se não sinalizado).
                let code = match self.lookup(a[0] as u32) {
                    Some(KObject::WritableEvent(e) | KObject::ReadableEvent(e)) => {
                        let was = std::mem::replace(&mut self.events[e], false);
                        if id == 0x17 && !was {
                            result::INVALID_STATE
                        } else {
                            result::SUCCESS
                        }
                    }
                    _ => result::INVALID_HANDLE,
                };
                self.ret(code);
            }
            0x13 => {
                // MapSharedMemory(handle, addr, size, perm)
                let code = match self.lookup(a[0] as u32) {
                    Some(KObject::SharedMemory(id)) => {
                        let len = self.shared_memories[id].data.len() as u64;
                        let size = a[2];
                        if size == 0 || size > len.next_multiple_of(PAGE_SIZE) {
                            result::INVALID_SIZE
                        } else if !matches!(a[3], 1 | 3) {
                            result::INVALID_ENUM_VALUE
                        } else if self
                            .mem
                            .map(a[1], size, Perm(a[3] as u8), MemState::SharedMem)
                            .is_err()
                        {
                            result::INVALID_MEMORY_REGION
                        } else {
                            let data = self.shared_memories[id].data.clone();
                            self.mem
                                .write_privileged(a[1], &data)
                                .expect("acabou de ser mapeado");
                            self.shared_memories[id].mapped_at = Some(a[1]);
                            result::SUCCESS
                        }
                    }
                    _ => result::INVALID_HANDLE,
                };
                self.ret(code);
            }
            0x14 => {
                // UnmapSharedMemory(handle, addr, size)
                let code = match self.lookup(a[0] as u32) {
                    Some(KObject::SharedMemory(id))
                        if self.shared_memories[id].mapped_at == Some(a[1]) =>
                    {
                        let _ = self.mem.unmap(a[1], a[2]);
                        self.shared_memories[id].mapped_at = None;
                        result::SUCCESS
                    }
                    Some(KObject::SharedMemory(_)) => result::INVALID_MEMORY_REGION,
                    _ => result::INVALID_HANDLE,
                };
                self.ret(code);
            }
            0x15 => {
                // CreateTransferMemory(addr, size, perm) -> handle. Limitação: a
                // permissão da memória de origem não muda (no Horizon ela fica com
                // `perm` enquanto o objeto existir).
                let code = if !a[1].is_multiple_of(PAGE_SIZE) {
                    result::INVALID_ADDRESS
                } else if a[2] == 0 || !a[2].is_multiple_of(PAGE_SIZE) {
                    result::INVALID_SIZE
                } else {
                    let h = self.add_handle(KObject::TransferMemory(a[1], a[2]));
                    self.set_out(1, h as u64);
                    result::SUCCESS
                };
                self.ret(code);
            }
            0x16 => {
                let h = a[0] as u32;
                if let Some(KObject::Session(s)) = self.handles.get(&h).copied() {
                    self.sessions.remove(&s);
                }
                let code =
                    if self.handles.remove(&h).is_some() || h == CUR_THREAD || h == CUR_PROCESS {
                        result::SUCCESS
                    } else {
                        result::INVALID_HANDLE
                    };
                self.ret(code);
            }
            0x18 => self.wait_synchronization(a[1], a[2], a[3] as i64),
            0x19 => {
                let code = match self.lookup(a[0] as u32) {
                    Some(KObject::Thread(t)) => {
                        if matches!(self.threads[t].wait, Wait::Sync(_))
                            && self.threads[t].state == ThreadState::Waiting
                        {
                            self.wake(t, result::CANCELLED, None);
                        } else {
                            self.threads[t].cancel_pending = true;
                        }
                        result::SUCCESS
                    }
                    _ => result::INVALID_HANDLE,
                };
                self.ret(code);
            }
            0x1A => self.arbitrate_lock(a[0] as u32, a[1], a[2] as u32),
            0x1B => {
                let code = self.signal_to_address(self.current, a[0], true);
                self.ret(code);
            }
            0x1C => self.wait_process_wide_key(a[0], a[1], a[2] as u32, a[3] as i64),
            0x1D => {
                self.signal_process_wide_key(a[0], a[1] as i32);
                self.ret(result::SUCCESS);
            }
            0x1E => {
                let t = self.ticks;
                self.set_out(0, t);
            }
            0x1F => {
                let name = self.read_c_string(a[1], 12);
                match name.as_str() {
                    "sm:" => {
                        let h = self.new_session(Box::new(services::sm::Sm::default()));
                        self.ret(result::SUCCESS);
                        self.set_out(1, h as u64);
                    }
                    _ => {
                        return self.unimplemented(format!(
                            "porta nomeada \"{name}\" (svcConnectToNamedPort) não existe no emulador"
                        ));
                    }
                }
            }
            0x21 => return self.send_sync_request(a[0] as u32),
            0x24 => {
                self.ret(result::SUCCESS);
                self.set_out(1, 0x51);
            }
            0x25 => match self.lookup(a[1] as u32) {
                Some(KObject::Thread(t)) => {
                    let tid = self.threads[t].id;
                    self.ret(result::SUCCESS);
                    self.set_out(1, tid);
                }
                _ => self.ret(result::INVALID_HANDLE),
            },
            0x26 => {
                let (reason, info) = (a[0], a[1]);
                // Bit 31: só notificação (ex.: carregamento de DLL); o programa continua.
                if reason & 0x8000_0000 != 0 {
                    self.ret(result::SUCCESS);
                } else {
                    self.log
                        .push(format!("svcBreak({reason:#x}, {info:#x}, {:#x})", a[2]));
                    return Some(Stop::Break { reason, info });
                }
            }
            0x27 => {
                let mut buf = vec![0u8; a[1].min(0x10_0000) as usize];
                match self.mem.read_privileged(a[0], &mut buf) {
                    Ok(()) => {
                        self.output.push_str(&String::from_utf8_lossy(&buf));
                        self.ret(result::SUCCESS);
                    }
                    Err(_) => self.ret(result::INVALID_CURRENT_MEMORY),
                }
            }
            0x29 => match self.get_info(a[1], a[2] as u32, a[3]) {
                Ok(v) => {
                    self.ret(result::SUCCESS);
                    self.set_out(1, v);
                }
                Err(code) => self.ret(code),
            },
            0x45 => {
                let (w, r) = self.create_event();
                self.ret(result::SUCCESS);
                self.set_out(1, w as u64);
                self.set_out(2, r as u64);
            }
            _ => {
                return self.unimplemented(format!("svc {:#x} ({})", id, svc_name(id)));
            }
        }
        None
    }

    // ------------------------------------------------------------ threads

    fn create_thread(&mut self, entry: u64, arg: u64, stack_top: u64, priority: i32) {
        if !(0..64).contains(&priority) {
            return self.ret(result::INVALID_PRIORITY);
        }
        let n = self.threads.len() as u64;
        let tls = THREAD_TLS_BASE + n * PAGE_SIZE;
        if self
            .mem
            .map(tls, PAGE_SIZE, Perm::RW, MemState::ThreadLocal)
            .is_err()
        {
            return self.ret(result::OUT_OF_MEMORY);
        }
        let mut cpu = Cpu::new();
        cpu.pc = entry;
        cpu.regs[0] = arg;
        cpu.sp = stack_top;
        cpu.tpidrro_el0 = tls;
        let idx = self.add_thread(cpu, priority, tls);
        let h = self.threads[idx].handle;
        self.log.push(format!(
            "svcCreateThread: thread {} (entrada {entry:#x}, prioridade {priority})",
            idx + 1
        ));
        self.ret(result::SUCCESS);
        self.set_out(1, h as u64);
    }

    fn exit_thread(&mut self, i: usize) {
        self.threads[i].state = ThreadState::Terminated;
        self.resched = true;
        // Quem espera esta thread em WaitSynchronization acorda.
        self.signal_waiters(|obj| obj == KObject::Thread(i));
    }

    // ------------------------------------------------------------ sincronização

    fn is_signaled(&self, obj: KObject) -> bool {
        match obj {
            KObject::Thread(t) => self.threads[t].state == ThreadState::Terminated,
            KObject::ReadableEvent(e) => self.events[e],
            _ => false,
        }
    }

    fn signal_event(&mut self, e: usize) {
        self.events[e] = true;
        self.signal_waiters(|obj| obj == KObject::ReadableEvent(e));
    }

    /// Acorda threads em WaitSynchronization que esperam um objeto que agora está sinalizado.
    fn signal_waiters(&mut self, matches: impl Fn(KObject) -> bool) {
        for i in 0..self.threads.len() {
            let Wait::Sync(handles) = &self.threads[i].wait else {
                continue;
            };
            if self.threads[i].state != ThreadState::Waiting {
                continue;
            }
            let hit = handles
                .iter()
                .position(|&h| self.handles.get(&h).copied().is_some_and(&matches));
            if let Some(idx) = hit {
                self.wake(i, result::SUCCESS, Some(idx as u64));
            }
        }
    }

    fn wait_synchronization(&mut self, ptr: u64, count: u64, timeout: i64) {
        if count > 0x40 {
            return self.ret(result::OUT_OF_RANGE);
        }
        let mut handles = Vec::new();
        for i in 0..count {
            match self.mem.read_uint(ptr + i * 4, 4) {
                Ok(h) => handles.push(h as u32),
                Err(_) => return self.ret(result::INVALID_CURRENT_MEMORY),
            }
        }
        let mut objs = Vec::new();
        for &h in &handles {
            match self.lookup(h) {
                Some(o) => objs.push(o),
                None => return self.ret(result::INVALID_HANDLE),
            }
        }
        if std::mem::take(&mut self.threads[self.current].cancel_pending) {
            return self.ret(result::CANCELLED);
        }
        if let Some(i) = objs.iter().position(|&o| self.is_signaled(o)) {
            self.ret(result::SUCCESS);
            return self.set_out(1, i as u64);
        }
        if timeout == 0 {
            return self.ret(result::TIMED_OUT);
        }
        // Converte pseudo-handles para handles reais, para o casamento no sinal.
        let real: Vec<u32> = handles
            .iter()
            .map(|&h| {
                if h == CUR_THREAD {
                    self.threads[self.current].handle
                } else {
                    h
                }
            })
            .collect();
        self.block(Wait::Sync(real), timeout);
    }

    fn thread_by_handle(&self, h: u32) -> Option<usize> {
        match self.handles.get(&h) {
            Some(KObject::Thread(t)) => Some(*t),
            _ => None,
        }
    }

    /// `svcArbitrateLock` (KConditionVariable::WaitForAddress no Eden).
    fn arbitrate_lock(&mut self, owner_handle: u32, addr: u64, tag: u32) {
        let Ok(value) = self.mem.read_uint(addr, 4) else {
            return self.ret(result::INVALID_CURRENT_MEMORY);
        };
        if value as u32 != (owner_handle | HANDLE_WAIT_MASK) {
            return self.ret(result::SUCCESS);
        }
        let Some(owner) = self.thread_by_handle(owner_handle) else {
            return self.ret(result::INVALID_HANDLE);
        };
        let cur = self.current;
        self.threads[cur].address_key = addr;
        self.threads[cur].address_key_value = tag;
        self.threads[cur].lock_owner = Some(owner);
        self.threads[owner].mutex_waiters.push(cur);
        self.stats.mutex_waits += 1;
        self.block(Wait::Mutex, -1);
    }

    /// Tira da lista de `owner` o melhor candidato a receber o mutex em `addr`;
    /// os demais que esperam o mesmo endereço passam a esperar o novo dono.
    /// Devolve (novo dono, ainda há outros esperando).
    fn remove_waiter_by_key(&mut self, owner: usize, addr: u64) -> (Option<usize>, bool) {
        let waiting: Vec<usize> = self.threads[owner]
            .mutex_waiters
            .iter()
            .copied()
            .filter(|&w| self.threads[w].address_key == addr)
            .collect();
        let Some(&next) = waiting
            .iter()
            .min_by_key(|&&w| (self.threads[w].priority, self.threads[w].last_run))
        else {
            return (None, false);
        };
        self.threads[owner]
            .mutex_waiters
            .retain(|w| !waiting.contains(w));
        let rest: Vec<usize> = waiting.into_iter().filter(|&w| w != next).collect();
        for &w in &rest {
            self.threads[w].lock_owner = Some(next);
            self.threads[next].mutex_waiters.push(w);
        }
        self.threads[next].lock_owner = None;
        (Some(next), !rest.is_empty())
    }

    /// `svcArbitrateUnlock` (KConditionVariable::SignalToAddress no Eden).
    fn signal_to_address(&mut self, owner: usize, addr: u64, wake_next: bool) -> u64 {
        let (next, has_waiters) = self.remove_waiter_by_key(owner, addr);
        let mut value = 0u32;
        if let Some(n) = next {
            value = self.threads[n].address_key_value;
            if has_waiters {
                value |= HANDLE_WAIT_MASK;
            }
        }
        let code = match self.mem.write_uint(addr, 4, value as u64) {
            Ok(()) => result::SUCCESS,
            Err(_) => result::INVALID_CURRENT_MEMORY,
        };
        if let Some(n) = next
            && wake_next
        {
            self.wake(n, code, None);
        }
        code
    }

    /// `svcWaitProcessWideKeyAtomic` (KConditionVariable::Wait no Eden).
    fn wait_process_wide_key(&mut self, addr: u64, key: u64, tag: u32, timeout: i64) {
        let cur = self.current;
        // Solta o mutex (passando-o adiante) e marca que há quem espere na chave.
        let (next, has_waiters) = self.remove_waiter_by_key(cur, addr);
        let mut value = 0u32;
        if let Some(n) = next {
            value = self.threads[n].address_key_value;
            if has_waiters {
                value |= HANDLE_WAIT_MASK;
            }
            self.wake(n, result::SUCCESS, None);
        }
        let _ = self.mem.write_uint(key, 4, 1);
        if self.mem.write_uint(addr, 4, value as u64).is_err() {
            return self.ret(result::INVALID_CURRENT_MEMORY);
        }
        if timeout == 0 {
            return self.ret(result::TIMED_OUT);
        }
        let t = &mut self.threads[cur];
        t.cv_key = Some(key);
        t.address_key = addr;
        t.address_key_value = tag;
        self.stats.condvar_waits += 1;
        self.block(Wait::CondVar, timeout);
    }

    /// `svcSignalProcessWideKey` (KConditionVariable::Signal no Eden).
    fn signal_process_wide_key(&mut self, key: u64, count: i32) {
        let mut waiters: Vec<usize> = (0..self.threads.len())
            .filter(|&i| {
                self.threads[i].cv_key == Some(key) && self.threads[i].state == ThreadState::Waiting
            })
            .collect();
        waiters.sort_by_key(|&i| (self.threads[i].priority, self.threads[i].last_run));
        let n = if count <= 0 {
            waiters.len()
        } else {
            (count as usize).min(waiters.len())
        };
        for &t in &waiters[..n] {
            self.threads[t].cv_key = None;
            self.signal_cv_waiter(t);
        }
        if waiters.len() <= n {
            let _ = self.mem.write_uint(key, 4, 0);
        }
    }

    /// Readquire o mutex para uma thread acordada pela variável de condição.
    fn signal_cv_waiter(&mut self, t: usize) {
        let addr = self.threads[t].address_key;
        let own = self.threads[t].address_key_value;
        let Ok(prev) = self.mem.read_uint(addr, 4) else {
            return self.wake(t, result::INVALID_CURRENT_MEMORY, None);
        };
        let prev = prev as u32;
        if prev == 0 {
            let _ = self.mem.write_uint(addr, 4, own as u64);
            self.wake(t, result::SUCCESS, None);
        } else {
            let _ = self
                .mem
                .write_uint(addr, 4, (prev | HANDLE_WAIT_MASK) as u64);
            match self.thread_by_handle(prev & !HANDLE_WAIT_MASK) {
                Some(owner) => {
                    self.threads[t].wait = Wait::Mutex;
                    self.threads[t].deadline = None;
                    self.threads[t].lock_owner = Some(owner);
                    self.threads[owner].mutex_waiters.push(t);
                }
                None => self.wake(t, result::INVALID_STATE, None),
            }
        }
    }

    // ------------------------------------------------------------ IPC

    fn send_sync_request(&mut self, handle: u32) -> Option<Stop> {
        let Some(KObject::Session(sid)) = self.lookup(handle) else {
            self.ret(result::INVALID_HANDLE);
            return None;
        };
        self.stats.ipc_requests += 1;
        let tls = self.threads[self.current].tls;
        let mut msg = vec![0u8; MESSAGE_SIZE];
        if self.mem.read_privileged(tls, &mut msg).is_err() {
            self.ret(result::INVALID_CURRENT_MEMORY);
            return None;
        }
        let is_domain = matches!(self.sessions.get(&sid), Some(Session::Domain(_)));
        let req = match ipc::parse_request(&msg, is_domain) {
            Ok(r) => r,
            Err(e) => return self.unimplemented(format!("mensagem IPC inválida: {e}")),
        };
        match req.command_type() {
            CommandType::Close => {
                self.sessions.remove(&sid);
                self.ret(result::SUCCESS);
                None
            }
            CommandType::Control => self.control_request(sid, &req),
            CommandType::Request => self.service_request(sid, &req, is_domain),
            CommandType::Other(t) => self.unimplemented(format!("tipo de comando IPC {t}")),
        }
    }

    fn reply(&mut self, resp: &Response, is_domain: bool) {
        let tls = self.threads[self.current].tls;
        let out = ipc::write_response(resp, is_domain);
        self.mem
            .write_privileged(tls, &out[..out.len().min(MESSAGE_SIZE)])
            .expect("TLS mapeado");
        self.ret(result::SUCCESS);
    }

    /// Comandos de controle (cmifConvertCurrentObjectToDomain etc.).
    fn control_request(&mut self, sid: u32, req: &Request) -> Option<Stop> {
        let mut resp = Response::default();
        match req.command_id {
            // ConvertCurrentObjectToDomain -> u32 object id
            0 => {
                let Some(Session::Single(obj)) = self.sessions.get(&sid).copied() else {
                    return self.unimplemented(
                        "ConvertCurrentObjectToDomain numa sessão que já é domínio".into(),
                    );
                };
                let mut objects = BTreeMap::new();
                objects.insert(1, obj);
                let did = self.next_domain;
                self.next_domain += 1;
                self.domains.insert(did, Domain { objects, next: 2 });
                self.sessions.insert(sid, Session::Domain(did));
                resp.push_u32(1);
            }
            // CopyFromCurrentDomain(object id) -> move handle
            1 => {
                let want = req.u32_at(0);
                let Some(Session::Domain(did)) = self.sessions.get(&sid).copied() else {
                    return self.unimplemented("CopyFromCurrentDomain fora de um domínio".into());
                };
                let Some(&obj) = self.domains[&did].objects.get(&want) else {
                    resp.result = result::INVALID_HANDLE as u32;
                    self.reply(&resp, false);
                    return None;
                };
                let h = self.new_session_for_object(obj);
                resp.move_handles.push(h);
            }
            // CloneCurrentObject / CloneCurrentObjectEx -> move handle
            2 | 4 => {
                let Some(target) = self.sessions.get(&sid).copied() else {
                    self.ret(result::SESSION_CLOSED);
                    return None;
                };
                let nsid = self.next_session;
                self.next_session += 1;
                self.sessions.insert(nsid, target);
                let h = self.add_handle(KObject::Session(nsid));
                resp.move_handles.push(h);
            }
            // QueryPointerBufferSize -> u16
            3 => resp.push_u32(0x8000),
            n => return self.unimplemented(format!("comando de controle IPC {n}")),
        }
        self.reply(&resp, false);
        None
    }

    fn new_session_for_object(&mut self, obj: u32) -> u32 {
        let sid = self.next_session;
        self.next_session += 1;
        self.sessions.insert(sid, Session::Single(obj));
        self.add_handle(KObject::Session(sid))
    }

    fn service_request(&mut self, sid: u32, req: &Request, is_domain: bool) -> Option<Stop> {
        // Qual objeto de serviço recebe a mensagem.
        let obj = match self.sessions.get(&sid).copied() {
            Some(Session::Single(o)) => o,
            Some(Session::Domain(did)) => {
                let objects = &mut self.domains.get_mut(&did).expect("domínio existe").objects;
                let d = req.domain.as_ref().expect("parse de domínio");
                if d.kind == 2 {
                    objects.remove(&d.object_id);
                    let resp = Response::default();
                    self.reply(&resp, true);
                    return None;
                }
                match objects.get(&d.object_id) {
                    Some(&o) => o,
                    None => {
                        let resp = Response {
                            result: result::INVALID_HANDLE as u32,
                            ..Default::default()
                        };
                        self.reply(&resp, true);
                        return None;
                    }
                }
            }
            None => {
                self.ret(result::SESSION_CLOSED);
                return None;
            }
        };
        let Some(mut svc) = self.service_objects.remove(&obj) else {
            self.ret(result::SESSION_CLOSED);
            return None;
        };
        let mut call = Call {
            req,
            resp: Response::default(),
            new_objects: Vec::new(),
        };
        let outcome = svc.call(self, &mut call);
        let name = svc.name().to_string();
        self.service_objects.insert(obj, svc);
        if let Outcome::Unimplemented(what) = outcome {
            return self.unimplemented(what);
        }
        let Call {
            mut resp,
            new_objects,
            ..
        } = call;
        for o in new_objects {
            let id = self.add_object(o);
            match self.sessions.get(&sid).copied() {
                Some(Session::Domain(dom)) => {
                    let d = self.domains.get_mut(&dom).expect("domínio existe");
                    let did = d.next;
                    d.next += 1;
                    d.objects.insert(did, id);
                    resp.out_objects.push(did);
                }
                _ => {
                    let h = self.new_session_for_object(id);
                    resp.move_handles.push(h);
                }
            }
        }
        if resp.result != 0 {
            self.log.push(format!(
                "{name}: comando {} → erro {:#x}",
                req.command_id, resp.result
            ));
        }
        self.reply(&resp, is_domain);
        None
    }

    // ------------------------------------------------------------ memória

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
                self.set_out(1, HEAP_BASE);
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

    fn get_info(&mut self, id0: u64, handle: u32, id1: u64) -> Result<u64, u64> {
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
            25 => self.ticks,                       // ThreadTickCount
            28 if process => 0,                     // AliasRegionExtraSize
            _ if !process && (id0 <= 7 || (12..=24).contains(&id0)) => {
                return Err(result::INVALID_HANDLE);
            }
            _ => return Err(result::INVALID_ENUM_VALUE),
        };
        Ok(v)
    }

    pub fn read_c_string(&mut self, addr: u64, max: usize) -> String {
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
