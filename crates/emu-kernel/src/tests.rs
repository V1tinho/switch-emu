use super::*;
use emu_cpu::Bus;

// Codificadores mínimos (conferidos com llvm-mc).
fn movz(rd: u32, imm: u32, shift: u32) -> u32 {
    0xD280_0000 | (shift / 16) << 21 | imm << 5 | rd
}
fn svc(imm: u32) -> u32 {
    0xD400_0001 | imm << 5
}
fn adr(rd: u32, off: i32) -> u32 {
    let o = off as u32;
    0x1000_0000 | (o & 3) << 29 | ((o >> 2) & 0x7FFFF) << 5 | rd
}
const RET: u32 = 0xD65F_03C0;
const MRS_X0_TPIDRRO: u32 = 0xD53B_D060;
const STR_X0_X0: u32 = 0xF900_0000;
const STR_X1_X1: u32 = 0xF900_0021;
const LDR_X3_X1: u32 = 0xF940_0023;

/// NRO de uma página de texto: `b 0x80`, cabeçalho, código em 0x80 e
/// `data` a partir de 0x400.
fn nro(code: &[u32], data: &[u8]) -> Vec<u8> {
    let mut f = vec![0u8; 0x1000];
    f[0..4].copy_from_slice(&0x1400_0020u32.to_le_bytes());
    f[0x10..0x14].copy_from_slice(b"NRO0");
    f[0x18..0x1C].copy_from_slice(&0x1000u32.to_le_bytes());
    f[0x24..0x28].copy_from_slice(&0x1000u32.to_le_bytes()); // text: 0..0x1000
    f[0x28..0x2C].copy_from_slice(&0x1000u32.to_le_bytes()); // ro: vazio em 0x1000
    f[0x30..0x34].copy_from_slice(&0x1000u32.to_le_bytes()); // data: vazio em 0x1000
    for (i, w) in code.iter().enumerate() {
        f[0x80 + i * 4..0x84 + i * 4].copy_from_slice(&w.to_le_bytes());
    }
    f[0x400..0x400 + data.len()].copy_from_slice(data);
    f
}

fn boot(code: &[u32], data: &[u8]) -> Process {
    Process::from_nro(&nro(code, data)).unwrap()
}

#[test]
fn hello_world_exits_with_output() {
    let msg = "Olá do switch-emu!\n";
    // adr x0, msg ; movz x1, #len ; svc 0x27 ; svc 0x7
    let code = [
        adr(0, 0x400 - 0x80),
        movz(1, msg.len() as u32, 0),
        svc(0x27),
        svc(0x7),
    ];
    let mut p = boot(&code, msg.as_bytes());
    assert_eq!(p.run(1000), Stop::Exited);
    assert_eq!(p.output, msg);
    assert_eq!(p.cpu().x(0), result::SUCCESS);
}

#[test]
fn entry_registers_follow_homebrew_abi() {
    // `ret` direto: volta ao loader com x0 = ponteiro do contexto.
    let mut p = boot(&[RET], &[]);
    assert_eq!(p.cpu().x(1), u64::MAX);
    assert_eq!(p.cpu().sp, MAIN_STACK_TOP);
    assert_eq!(p.run(10), Stop::Returned { x0: ENV_ADDR });
    // Primeira ConfigEntry: MainThreadHandle, obrigatória, com um handle de verdade
    // (a libnx o usa como "tag" dos mutexes, então não pode ser pseudo-handle).
    assert_eq!(p.mem.read_uint(ENV_ADDR, 4).unwrap(), 1);
    assert_eq!(p.mem.read_uint(ENV_ADDR + 4, 4).unwrap(), 1);
    let main = p.mem.read_uint(ENV_ADDR + 8, 8).unwrap();
    assert_eq!(main, p.threads[0].handle as u64);
    assert_ne!(main, CUR_THREAD as u64);
    // HosVersion (chave 16).
    assert_eq!(p.mem.read_uint(ENV_ADDR + 3 * 24, 4).unwrap(), 16);
    // A lista termina com EndOfList (chave 0) apontando para o nome do loader.
    let end = ENV_ADDR + 4 * 24;
    assert_eq!(p.mem.read_uint(end, 4).unwrap(), 0);
    let info = p.mem.read_uint(end + 8, 8).unwrap();
    assert_eq!(p.read_c_string(info, 32), "switch-emu");
}

#[test]
fn tls_is_reachable_through_tpidrro() {
    // mrs x0, tpidrro_el0 ; str x0, [x0] ; svc 0x7
    let mut p = boot(&[MRS_X0_TPIDRRO, STR_X0_X0, svc(0x7)], &[]);
    assert_eq!(p.run(100), Stop::Exited);
    assert_eq!(p.mem.read_uint(TLS_ADDR, 8).unwrap(), TLS_ADDR);
}

#[test]
fn heap_grows_and_is_usable() {
    // movz x1, #0x20, lsl #16 (2 MiB) ; svc 0x1 ; str x1, [x1] ; ldr x3, [x1] ; svc 0x7
    let code = [movz(1, 0x20, 16), svc(0x1), STR_X1_X1, LDR_X3_X1, svc(0x7)];
    let mut p = boot(&code, &[]);
    assert_eq!(p.run(100), Stop::Exited);
    assert_eq!(p.cpu().x(1), HEAP_BASE);
    assert_eq!(p.cpu().x(3), HEAP_BASE);
    assert_eq!(p.mem.query(HEAP_BASE).size, 0x20_0000);
    assert_eq!(p.mem.query(HEAP_BASE).state, MemState::Heap);
}

#[test]
fn heap_shrink_and_bad_sizes() {
    let mut p = boot(&[], &[]);
    p.set_heap_size(0x40_0000);
    assert_eq!(p.cpu().x(0), result::SUCCESS);
    p.set_heap_size(0x20_0000);
    assert!(p.mem.is_mapped(HEAP_BASE + 0x1F_F000));
    assert!(!p.mem.is_mapped(HEAP_BASE + 0x20_0000));
    p.set_heap_size(0x1000);
    assert_eq!(p.cpu().x(0), result::INVALID_SIZE);
    p.set_heap_size(TOTAL_MEMORY + 0x20_0000);
    assert_eq!(p.cpu().x(0), result::OUT_OF_MEMORY);
}

#[test]
fn query_memory_reports_code_segment() {
    let mut p = boot(&[], &[]);
    let out = MAIN_STACK_TOP - 0x100;
    p.cpu_mut().regs[0] = out;
    p.cpu_mut().regs[2] = CODE_BASE + 0x123;
    assert_eq!(p.svc(0x06), None);
    assert_eq!(p.cpu().x(0), result::SUCCESS);
    assert_eq!(p.mem.read_uint(out, 8).unwrap(), CODE_BASE);
    assert_eq!(p.mem.read_uint(out + 8, 8).unwrap(), 0x1000);
    assert_eq!(
        p.mem.read_uint(out + 16, 4).unwrap(),
        MemState::CodeStatic as u64
    );
    assert_eq!(p.mem.read_uint(out + 24, 4).unwrap(), 5); // R-X
    // Um endereço livre aparece como não mapeado.
    p.cpu_mut().regs[0] = out;
    p.cpu_mut().regs[2] = 0x4000_0000;
    p.svc(0x06);
    assert_eq!(p.mem.read_uint(out + 16, 4).unwrap(), 0);
}

#[test]
fn get_info_values_and_errors() {
    let mut p = boot(&[], &[]);
    let info = |p: &mut Process, id0: u64, handle: u32, id1: u64| {
        p.cpu_mut().regs[1] = id0;
        p.cpu_mut().regs[2] = handle as u64;
        p.cpu_mut().regs[3] = id1;
        p.svc(0x29);
        (p.cpu().x(0), p.cpu().x(1))
    };
    assert_eq!(info(&mut p, 4, CUR_PROCESS, 0), (0, HEAP_BASE));
    assert_eq!(info(&mut p, 14, CUR_PROCESS, 0), (0, STACK_REGION_BASE));
    assert_eq!(info(&mut p, 6, CUR_PROCESS, 0), (0, TOTAL_MEMORY));
    let (code, used) = info(&mut p, 7, CUR_PROCESS, 0);
    assert_eq!(code, 0);
    assert_eq!(used, p.mem.mapped_bytes());
    assert_eq!(info(&mut p, 4, 0x1234, 0).0, result::INVALID_HANDLE);
    assert_eq!(
        info(&mut p, 999, CUR_PROCESS, 0).0,
        result::INVALID_ENUM_VALUE
    );
    let (_, a) = info(&mut p, 11, 0, 0);
    let (_, b) = info(&mut p, 11, 0, 1);
    assert_ne!(a, b, "entropia muda a cada chamada");
}

#[test]
fn map_memory_moves_heap_into_stack_region() {
    let mut p = boot(&[], &[]);
    p.set_heap_size(0x20_0000);
    p.mem.write_privileged(HEAP_BASE, &[7, 7, 7, 7]).unwrap();
    let dst = STACK_REGION_BASE + 0x10_0000;
    assert_eq!(p.map_memory(dst, HEAP_BASE, 0x2000), result::SUCCESS);
    assert_eq!(p.mem.read_uint(dst, 4).unwrap(), 0x0707_0707);
    assert!(
        p.mem.read_uint(HEAP_BASE, 1).is_err(),
        "origem fica inacessível"
    );
    p.mem.write_uint(dst + 4, 4, 0x0909_0909).unwrap();
    assert_eq!(p.unmap_memory(dst, HEAP_BASE, 0x2000), result::SUCCESS);
    assert!(!p.mem.is_mapped(dst));
    assert_eq!(
        p.mem.read_uint(HEAP_BASE, 8).unwrap(),
        0x0909_0909_0707_0707
    );
    // Erros: fora das regiões permitidas, origem que não é heap, par desconhecido.
    assert_eq!(
        p.map_memory(0x4000_0000, HEAP_BASE, 0x1000),
        result::INVALID_MEMORY_REGION
    );
    assert_eq!(
        p.map_memory(dst, CODE_BASE, 0x1000),
        result::INVALID_CURRENT_MEMORY
    );
    assert_eq!(
        p.unmap_memory(dst, HEAP_BASE, 0x1000),
        result::INVALID_MEMORY_REGION
    );
}

#[test]
fn unknown_named_port_stops_with_clear_message() {
    // adr x1, "xyz:" ; svc 0x1F
    let mut p = boot(&[adr(1, 0x400 - 0x80), svc(0x1F)], b"xyz:\0");
    match p.run(100) {
        Stop::Unimplemented { what, pc } => {
            assert!(what.contains("\"xyz:\""), "{what}");
            assert_eq!(pc, CODE_BASE + 0x84);
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn unknown_svc_and_break() {
    let mut p = boot(&[svc(0x15)], &[]);
    assert!(
        matches!(p.run(10), Stop::Unimplemented { what, .. } if what.contains("CreateTransferMemory"))
    );
    // svcBreak(0, 0x1234, 0)
    let mut p = boot(&[movz(1, 0x1234, 0), movz(0, 0, 0), svc(0x26)], &[]);
    assert_eq!(
        p.run(10),
        Stop::Break {
            reason: 0,
            info: 0x1234
        }
    );
    // Com o bit de notificação o programa continua.
    let mut p = boot(&[movz(0, 0x8000, 16), svc(0x26), svc(0x7)], &[]);
    assert_eq!(p.run(10), Stop::Exited);
}

#[test]
fn crash_and_step_limit() {
    // Instrução indefinida.
    let mut p = boot(&[0], &[]);
    assert!(matches!(
        p.run(10),
        Stop::Crashed(Exception::Undefined { .. })
    ));
    // Laço infinito: b .
    let mut p = boot(&[0x1400_0000], &[]);
    assert_eq!(p.run(1000), Stop::StepLimit);
}

#[test]
fn output_string_from_bad_pointer_is_an_error_not_a_crash() {
    let mut p = boot(&[], &[]);
    p.cpu_mut().regs[0] = 0x4000_0000;
    p.cpu_mut().regs[1] = 16;
    assert_eq!(p.svc(0x27), None);
    assert_eq!(p.cpu().x(0), result::INVALID_CURRENT_MEMORY);
}

#[test]
fn ns_to_ticks_uses_19_2_mhz() {
    assert_eq!(ns_to_ticks(1_000_000_000), 19_200_000);
    assert_eq!(ns_to_ticks(1), 1, "arredonda para cima");
    assert_eq!(ns_to_ticks(0), 0);
}

#[test]
fn sleeping_advances_clock_without_executing() {
    // movz x0, #0xF, lsl #16 (983040 ns) ; svc 0xB ; svc 0x7
    let mut p = boot(&[movz(0, 0xF, 16), svc(0x0B), svc(0x7)], &[]);
    assert_eq!(p.run(1000), Stop::Exited);
    assert!(p.ticks() >= ns_to_ticks(983_040), "{}", p.ticks());
}

#[test]
fn waiting_forever_on_unsignaled_event_is_deadlock() {
    let mut p = boot(&[0x1400_0000], &[]);
    let (_, r) = p.create_event();
    // Lista de handles na pilha.
    let list = MAIN_STACK_TOP - 0x10;
    p.mem.write_uint(list, 4, r as u64).unwrap();
    p.cpu_mut().regs[1] = list;
    p.cpu_mut().regs[2] = 1;
    p.cpu_mut().regs[3] = u64::MAX;
    assert_eq!(p.svc(0x18), None);
    assert_eq!(p.threads[0].state, ThreadState::Waiting);
    assert_eq!(p.run(1000), Stop::Deadlock);
}

#[test]
fn wait_synchronization_bad_handle_and_too_many() {
    let mut p = boot(&[], &[]);
    let list = MAIN_STACK_TOP - 0x10;
    p.mem.write_uint(list, 4, 0xDEAD).unwrap();
    p.cpu_mut().regs[1] = list;
    p.cpu_mut().regs[2] = 1;
    p.cpu_mut().regs[3] = 0;
    p.svc(0x18);
    assert_eq!(p.cpu().x(0), result::INVALID_HANDLE);
    p.cpu_mut().regs[2] = 0x41;
    p.svc(0x18);
    assert_eq!(p.cpu().x(0), result::OUT_OF_RANGE);
}
