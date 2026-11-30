//! Critério de pronto da Fase 4: um homebrew "olá mundo" (tests/homebrew/ola-mundo,
//! compilado com clang e empacotado pelo mknro.py) imprime no log do emulador.

use emu_kernel::{HEAP_BASE, Process, Stop, TLS_ADDR};

const OLA_MUNDO: &[u8] = include_bytes!("../../../tests/homebrew/ola-mundo.nro");

#[test]
fn ola_mundo_runs_to_completion() {
    let mut p = Process::from_nro(OLA_MUNDO).expect("NRO válido");
    let stop = p.run(10_000_000);
    assert_eq!(stop, Stop::Exited, "saída até aqui:\n{}", p.output);
    let out = &p.output;
    assert!(out.starts_with("Olá do switch-emu!\n"), "{out}");
    assert!(out.contains("Fibonacci: 0 1 1 2 3 5 8 13 21 34 55 89 144 233 377\n"));
    assert!(out.contains("fib(20) recursivo = 6765 (21891 chamadas)"));
    assert!(out.contains(&format!("Heap de 2 MiB em {HEAP_BASE:#018x}")));
    assert!(out.contains("soma dos quadrados 0..999 = 332833500"));
    assert!(out.contains(&format!("TLS da thread em {TLS_ADDR:#018x}")));
    assert!(out.contains("Memória total anunciada: 4096 MiB"));
    assert!(out.ends_with("Tchau!\n"));
}

#[test]
fn ola_mundo_metadata_is_readable() {
    let a = emu_loader::parse_assets(OLA_MUNDO).unwrap();
    let nacp = a.nacp.unwrap();
    assert_eq!(nacp.title(), Some("Olá Mundo (switch-emu)"));
    assert_eq!(nacp.display_version, "1.0");
    assert!(a.icon.unwrap().starts_with(&[0xFF, 0xD8]), "ícone JPEG");
}
