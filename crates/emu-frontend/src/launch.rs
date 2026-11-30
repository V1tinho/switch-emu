//! "Jogar": executa o arquivo no emulador, ou explica por que ainda não dá.
//!
//! - NRO (homebrew): roda sobre o kernel HLE (`emu-kernel`). O que o programa
//!   imprimir com `svcOutputDebugString` aparece no console do launcher.
//!   Homebrews feitos com a libnx param quando pedem serviços IPC (ainda não
//!   implementados), e o motivo é mostrado.
//! - NSP/XCI: exigem descriptografia com o `prod.keys` do usuário, NSO e um
//!   kernel bem mais completo; ainda não suportado.

use std::path::Path;

use emu_kernel::{Process, Stop};

use crate::library::{GameEntry, GameKind};

/// Limite de instruções por execução (o interpretador ainda é simples).
pub const MAX_STEPS: u64 = 2_000_000_000;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunReport {
    /// Texto que o programa imprimiu.
    pub output: String,
    /// Por que parou, em português.
    pub stop: String,
    /// Terminou normalmente (ExitProcess ou retorno ao loader).
    pub success: bool,
    pub instructions: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LaunchOutcome {
    /// Executou (com sucesso ou não); veja o relatório.
    Ran(RunReport),
    /// Ainda não suportado: explicação e a lista do que falta.
    Unsupported {
        reason: String,
        missing: Vec<&'static str>,
    },
}

/// Pasta usada como cartão SD: `SWITCH_EMU_SDMC`, ou `sdmc` nos dados do app.
pub fn default_sdmc() -> Option<std::path::PathBuf> {
    if let Some(p) = std::env::var_os("SWITCH_EMU_SDMC") {
        return Some(p.into());
    }
    directories::ProjectDirs::from("", "", "switch-emu").map(|d| d.data_dir().join("sdmc"))
}

/// Executa um NRO até ele parar.
pub fn run_nro_file(path: &Path, max_steps: u64) -> RunReport {
    let bytes = match std::fs::read(path) {
        Ok(b) => b,
        Err(e) => {
            return RunReport {
                output: String::new(),
                stop: format!("não foi possível ler o arquivo: {e}"),
                success: false,
                instructions: 0,
            };
        }
    };
    let mut p = match Process::from_nro(&bytes) {
        Ok(p) => p,
        Err(e) => {
            return RunReport {
                output: String::new(),
                stop: e.to_string(),
                success: false,
                instructions: 0,
            };
        }
    };
    p.sdmc_root = default_sdmc();
    let stop = p.run(max_steps);
    RunReport {
        success: matches!(stop, Stop::Exited | Stop::Returned { .. }),
        stop: stop.to_string(),
        output: std::mem::take(&mut p.output),
        instructions: p.ticks(),
    }
}

pub fn launch(entry: &GameEntry) -> LaunchOutcome {
    match entry.kind {
        GameKind::Nro => LaunchOutcome::Ran(run_nro_file(&entry.path, MAX_STEPS)),
        GameKind::Nsp | GameKind::Xci => LaunchOutcome::Unsupported {
            reason: format!(
                "{} ainda não é suportado: só homebrew (.nro) executa por enquanto.",
                entry.kind.label()
            ),
            missing: vec![
                "Descriptografar NCA com o seu prod.keys e carregar NSO (LZ4)",
                "Serviços IPC do Horizon (sm:, fsp-srv, hid, vi, nvdrv...)",
                "Várias threads e sincronização",
                "Fase 5: GPU Maxwell e janela de vídeo",
                "Fase 6: áudio",
            ],
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::library::read_entry;
    use std::path::PathBuf;

    fn ola_mundo() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/homebrew/ola-mundo.nro")
    }

    #[test]
    fn nro_runs_and_reports_output() {
        let e = read_entry(&ola_mundo(), GameKind::Nro);
        assert_eq!(e.title, "Olá Mundo (switch-emu)");
        match launch(&e) {
            LaunchOutcome::Ran(r) => {
                assert!(r.success, "{}", r.stop);
                assert!(r.output.contains("Olá do switch-emu!"));
                assert!(r.stop.contains("svcExitProcess"));
                assert!(r.instructions > 1000);
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn broken_or_missing_files_report_errors() {
        let r = run_nro_file(Path::new("/nao/existe.nro"), 10);
        assert!(!r.success);
        assert!(r.stop.contains("não foi possível ler"));
        let dir = std::env::temp_dir().join(format!("switch-emu-launch-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let bad = dir.join("ruim.nro");
        std::fs::write(&bad, b"lixo").unwrap();
        let r = run_nro_file(&bad, 10);
        assert!(!r.success);
        assert!(r.stop.contains("NRO"), "{}", r.stop);
    }

    #[test]
    fn step_limit_is_reported() {
        let r = run_nro_file(&ola_mundo(), 100);
        assert!(!r.success);
        assert!(r.stop.contains("limite"));
    }

    #[test]
    fn packages_are_not_supported_yet() {
        let e = read_entry(Path::new("/x/jogo.nsp"), GameKind::Nsp);
        match launch(&e) {
            LaunchOutcome::Unsupported { missing, .. } => {
                assert!(missing.iter().any(|m| m.contains("prod.keys")));
            }
            other => panic!("{other:?}"),
        }
    }
}
