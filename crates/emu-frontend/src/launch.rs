//! "Jogar": decide se o emulador já consegue abrir um arquivo.
//!
//! Hoje nada abre: a CPU existe (Fase 1), mas faltam memória paginada,
//! loader, kernel e GPU. Em vez de fingir, o launcher explica o que falta.
//! Conforme as fases avançarem, esta função passa a iniciar o emulador.

use crate::library::{GameEntry, GameKind};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LaunchOutcome {
    /// O emulador foi iniciado.
    Started,
    /// Ainda não suportado: explicação e a lista do que falta.
    Unsupported {
        reason: String,
        missing: Vec<&'static str>,
    },
}

pub fn launch(entry: &GameEntry) -> LaunchOutcome {
    let mut missing = vec![
        "Fase 2: memória virtual paginada",
        "Fase 3: carregar segmentos, relocações, pilha e TLS",
        "Fase 4: kernel Horizon (SVCs e serviços IPC)",
        "Fase 5: GPU e janela de vídeo",
    ];
    let reason = match entry.kind {
        GameKind::Nro => "O emulador ainda não executa homebrew: só a CPU está pronta.".to_string(),
        GameKind::Nsp | GameKind::Xci => {
            missing.insert(
                1,
                "Fase 3: descriptografar NCA com o seu prod.keys e carregar NSO (LZ4)",
            );
            format!(
                "{} exige descriptografia e um kernel completo; ainda não suportado.",
                entry.kind.label()
            )
        }
    };
    LaunchOutcome::Unsupported { reason, missing }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::library::read_entry;
    use std::path::Path;

    #[test]
    fn nothing_runs_yet_and_says_why() {
        for kind in [GameKind::Nro, GameKind::Nsp, GameKind::Xci] {
            let e = read_entry(Path::new("/nao/existe.x"), kind);
            match launch(&e) {
                LaunchOutcome::Unsupported { reason, missing } => {
                    assert!(!reason.is_empty());
                    assert!(missing.iter().any(|m| m.contains("Fase 4")));
                    let wants_keys = missing.iter().any(|m| m.contains("prod.keys"));
                    assert_eq!(wants_keys, kind != GameKind::Nro);
                }
                LaunchOutcome::Started => panic!("nada deveria iniciar ainda"),
            }
        }
    }
}
