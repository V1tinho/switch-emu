//! Critério de pronto da Fase 1: um programa que calcula Fibonacci e
//! imprime via "syscall" fake.
//!
//! As palavras abaixo são o `tests/asm/fib.s` montado (clang + ld.lld,
//! `llvm-objcopy -O binary`), carregado em 0x400000. Ficam embutidas para o
//! teste rodar só com `cargo test`, sem toolchain AArch64; o
//! `tests/asm/compare_qemu.sh` confere o mesmo programa contra o qemu.

use emu_cpu::{Bus, Cpu, FlatMemory, Step};

const LOAD: u64 = 0x40_0000;
const FIB_BIN: &[u32] = &[
    0xD280_0013,
    0xD280_0034,
    0xD280_0BD5,
    0xAA13_03E0,
    0x9400_0009,
    0x8B14_0276,
    0xAA14_03F3,
    0xAA16_03F4,
    0xF100_06B5,
    0x54FF_FF41,
    0xD280_0000,
    0xD280_0BA8,
    0xD400_0001,
    0xA9BD_7BFD,
    0x9100_03FD,
    0x9100_BFE1,
    0x5280_0142,
    0x3900_0022,
    0xD280_0143,
    0x9AC3_0804,
    0x9B03_8085,
    0x1100_C0A5,
    0x381F_FC25,
    0xAA04_03E0,
    0xB5FF_FF60,
    0x9100_C3E2,
    0xCB01_0042,
    0xD280_0020,
    0xD280_0808,
    0xD400_0001,
    0xA8C3_7BFD,
    0xD65F_03C0,
];

/// Roda até `exit` tratando `write` (64) e `exit` (93) no estilo Linux.
fn run(code: &[u32]) -> (String, u64) {
    let mut mem = FlatMemory::new(LOAD, 0x10_0000);
    let bytes: Vec<u8> = code.iter().flat_map(|w| w.to_le_bytes()).collect();
    mem.load(LOAD, &bytes).unwrap();
    let mut cpu = Cpu::new();
    cpu.pc = LOAD;
    cpu.sp = LOAD + 0x10_0000;
    let mut out = Vec::new();
    for _ in 0..1_000_000 {
        match cpu.step(&mut mem).unwrap() {
            Step::Continue => {}
            Step::Svc(0) => match cpu.x(8) {
                64 => {
                    let mut buf = vec![0; cpu.x(2) as usize];
                    mem.read(cpu.x(1), &mut buf).unwrap();
                    out.extend_from_slice(&buf);
                    cpu.set_x(0, buf.len() as u64);
                }
                93 => return (String::from_utf8(out).unwrap(), cpu.x(0)),
                n => panic!("syscall {n}"),
            },
            other => panic!("{other:?}"),
        }
    }
    panic!("não terminou");
}

#[test]
fn fibonacci_prints_first_94_numbers() {
    let (out, status) = run(FIB_BIN);
    assert_eq!(status, 0);
    let mut expected = String::new();
    let (mut a, mut b) = (0u64, 1u64);
    for _ in 0..94 {
        expected += &format!("{a}\n");
        (a, b) = (b, a.wrapping_add(b));
    }
    assert_eq!(out, expected);
    assert!(out.ends_with("12200160415121876738\n")); // F(93), maior u64
}
