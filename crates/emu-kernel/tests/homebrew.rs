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

const IPC_THREADS: &[u8] = include_bytes!("../../../tests/homebrew/ipc-threads.nro");

/// Etapa 1: IPC (sm:, set, domínio), threads, mutex, condvar e eventos, usando
/// o código da libnx (tests/homebrew/libnx-subset).
#[test]
fn ipc_and_threads_with_libnx_code() {
    let mut p = Process::from_nro(IPC_THREADS).expect("NRO válido");
    let stop = p.run(50_000_000);
    assert_eq!(stop, Stop::Exited, "saída até aqui:\n{}", p.output);
    assert!(p.output.ends_with("RESULTADO: OK\n"), "{}", p.output);
    assert!(!p.output.contains("FALHA"), "{}", p.output);
    assert!(p.output.contains("idioma: pt-BR"));
    assert!(p.output.contains("20 idiomas, o último é th"));
    assert!(p.output.contains("contador = 600 (esperado 600)"));
    // Houve disputa de verdade: threads bloquearam no mutex e na condvar.
    assert!(p.stats.mutex_waits > 0, "{:?}", p.stats);
    assert!(p.stats.condvar_waits > 0, "{:?}", p.stats);
    assert!(p.stats.context_switches > 10, "{:?}", p.stats);
}

const SERVICOS: &[u8] = include_bytes!("../../../tests/homebrew/servicos.nro");

/// Etapa 1: time (IPC e memória compartilhada) e fsp-srv (cartão SD = pasta do PC).
#[test]
fn time_and_sd_card_services() {
    let sd = std::env::temp_dir().join(format!("switch-emu-sdmc-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&sd);
    let mut p = Process::from_nro(SERVICOS).expect("NRO válido");
    p.sdmc_root = Some(sd.clone());
    let stop = p.run(50_000_000);
    assert_eq!(stop, Stop::Exited, "saída até aqui:\n{}", p.output);
    assert!(p.output.ends_with("RESULTADO: OK\n"), "{}", p.output);
    assert!(!p.output.contains("FALHA"), "{}", p.output);
    assert!(
        p.output
            .contains("conteúdo lido = conteúdo escrito: Olá, cartão SD!")
    );
    assert!(p.output.contains("1 entrada: nota.txt (18 bytes)"));
    // O homebrew apaga o que criou; nada pode ter escapado da pasta do SD.
    assert!(sd.is_dir());
    assert!(!sd.join("switch-emu-teste").exists());
    assert!(!sd.parent().unwrap().join("fora.txt").exists());
    let _ = std::fs::remove_dir_all(&sd);
}

#[test]
fn sd_card_absent_is_reported_not_crash() {
    let mut p = Process::from_nro(SERVICOS).expect("NRO válido");
    assert_eq!(p.run(50_000_000), Stop::Exited);
    assert!(
        p.output.contains("FALHA OpenSdCardFileSystem"),
        "{}",
        p.output
    );
}

const TELA: &[u8] = include_bytes!("../../../tests/homebrew/tela.nro");

/// Mesma fórmula de `pixel()` em tests/homebrew/tela/main.c (RGBA em memória).
fn expected_pixel(x: u32, y: u32, f: u32) -> [u8; 4] {
    let (w, h) = (320u32, 240u32);
    let (mut r, mut g, mut b) = (x * 255 / (w - 1), y * 255 / (h - 1), 64);
    if (20..80).contains(&y) {
        if (20..80).contains(&x) {
            (r, g, b) = (255, 0, 0);
        } else if (120..180).contains(&x) {
            (r, g, b) = (0, 255, 0);
        } else if (220..280).contains(&x) {
            (r, g, b) = (0, 0, 255);
        }
    }
    let mx = 20 + f * 100;
    if (140..200).contains(&y) && x >= mx && x < mx + 60 {
        (r, g, b) = (255, 255, 255);
    }
    [r as u8, g as u8, b as u8, 255]
}

/// Etapa 2: a pilha de display da libnx (vi, binder, nvdrv/nvmap, framebuffer
/// block-linear) entrega quadros, e o emulador mostra exatamente o que foi desenhado.
#[test]
fn display_stack_presents_exact_frames() {
    let mut p = Process::from_nro(TELA).expect("NRO válido");
    let stop = p.run(100_000_000);
    assert_eq!(stop, Stop::Exited, "saída até aqui:\n{}", p.output);
    assert!(p.output.ends_with("RESULTADO: OK\n"), "{}", p.output);
    assert_eq!(p.display.frames_presented, 3);
    let frame = p.display.last_frame.as_ref().expect("um quadro");
    assert_eq!((frame.width, frame.height), (320, 240));
    let mut wrong = 0;
    for y in 0..240 {
        for x in 0..320 {
            let i = ((y * 320 + x) * 4) as usize;
            if frame.rgba[i..i + 4] != expected_pixel(x, y, 2) {
                wrong += 1;
            }
        }
    }
    assert_eq!(wrong, 0, "pixels diferentes do esperado");
}
