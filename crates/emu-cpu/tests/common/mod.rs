#![allow(dead_code)]

use emu_cpu::{Cpu, Exception, FlatMemory, Step};

pub const BASE: u64 = 0x1_0000;
pub const SIZE: usize = 0x1_0000;

/// Carrega `code` em `BASE`, com SP no fim da memória.
pub fn setup(code: &[u32]) -> (Cpu, FlatMemory) {
    let mut mem = FlatMemory::new(BASE, SIZE);
    let bytes: Vec<u8> = code.iter().flat_map(|w| w.to_le_bytes()).collect();
    mem.load(BASE, &bytes).unwrap();
    let mut cpu = Cpu::new();
    cpu.pc = BASE;
    cpu.sp = BASE + SIZE as u64;
    (cpu, mem)
}

/// Executa `n` passos, exigindo que todos continuem normalmente.
pub fn steps(cpu: &mut Cpu, mem: &mut FlatMemory, n: usize) {
    for _ in 0..n {
        let pc = cpu.pc;
        match cpu.step(mem) {
            Ok(Step::Continue) => {}
            other => panic!("passo em {pc:#x} retornou {other:?}"),
        }
    }
}

/// Executa uma instrução isolada com o estado preparado por `prep`.
pub fn run1(insn: u32, prep: impl FnOnce(&mut Cpu, &mut FlatMemory)) -> (Cpu, FlatMemory) {
    let (mut cpu, mut mem) = setup(&[insn]);
    prep(&mut cpu, &mut mem);
    steps(&mut cpu, &mut mem, 1);
    (cpu, mem)
}

pub fn step_err(insn: u32, prep: impl FnOnce(&mut Cpu, &mut FlatMemory)) -> Exception {
    let (mut cpu, mut mem) = setup(&[insn]);
    prep(&mut cpu, &mut mem);
    let e = cpu.step(&mut mem).unwrap_err();
    assert_eq!(cpu.pc, BASE, "PC não deve avançar numa exceção");
    e
}
