//! Biblioteca: pastas configuradas pelo usuário e os jogos/homebrews encontrados nelas.

use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// Configuração persistida em JSON.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    /// Pastas onde procurar `.nro`, `.nsp` e `.xci`.
    pub folders: Vec<PathBuf>,
    /// Projetos de homebrew no GitHub, no formato `dono/repositorio`.
    pub sources: Vec<String>,
}

impl Config {
    /// Caminho padrão: `SWITCH_EMU_CONFIG`, ou a pasta de configuração do sistema.
    pub fn default_path() -> Option<PathBuf> {
        if let Some(p) = std::env::var_os("SWITCH_EMU_CONFIG") {
            return Some(PathBuf::from(p));
        }
        directories::ProjectDirs::from("", "", "switch-emu")
            .map(|d| d.config_dir().join("config.json"))
    }

    /// Carrega o arquivo; se não existir ou estiver inválido, devolve o padrão.
    pub fn load(path: &Path) -> Self {
        fs::read(path)
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default()
    }

    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        if let Some(dir) = path.parent() {
            fs::create_dir_all(dir)?;
        }
        fs::write(path, serde_json::to_vec_pretty(self)?)
    }

    pub fn add_folder(&mut self, folder: PathBuf) -> bool {
        if self.folders.contains(&folder) {
            return false;
        }
        self.folders.push(folder);
        true
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GameKind {
    /// Homebrew (executável + assets opcionais).
    Nro,
    /// Pacote de instalação (NCA criptografadas; metadados exigem `prod.keys`).
    Nsp,
    /// Imagem de cartucho (idem).
    Xci,
}

impl GameKind {
    pub fn from_path(p: &Path) -> Option<Self> {
        match p.extension()?.to_str()?.to_ascii_lowercase().as_str() {
            "nro" => Some(Self::Nro),
            "nsp" => Some(Self::Nsp),
            "xci" => Some(Self::Xci),
            _ => None,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Nro => "Homebrew (NRO)",
            Self::Nsp => "NSP",
            Self::Xci => "XCI",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GameEntry {
    pub path: PathBuf,
    pub kind: GameKind,
    pub title: String,
    pub author: Option<String>,
    pub version: Option<String>,
    /// JPEG do ícone, quando o arquivo traz um.
    pub icon_jpeg: Option<Vec<u8>>,
    /// Observação para o usuário (ex.: por que faltam metadados).
    pub note: Option<String>,
}

fn file_stem(p: &Path) -> String {
    p.file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "(sem nome)".into())
}

/// Lê os metadados de um arquivo. Nunca falha: problemas viram uma `note`.
pub fn read_entry(path: &Path, kind: GameKind) -> GameEntry {
    let mut e = GameEntry {
        path: path.to_path_buf(),
        kind,
        title: file_stem(path),
        author: None,
        version: None,
        icon_jpeg: None,
        note: None,
    };
    match kind {
        GameKind::Nro => match fs::read(path)
            .map_err(|e| e.to_string())
            .and_then(|b| emu_loader::parse_assets(&b).map_err(|e| e.to_string()))
        {
            Ok(a) => {
                if let Some(n) = &a.nacp {
                    if let Some(t) = n.title() {
                        e.title = t.to_string();
                    }
                    e.author = n.author().map(str::to_string);
                    e.version = Some(n.display_version.clone()).filter(|v| !v.is_empty());
                }
                e.icon_jpeg = a.icon;
            }
            Err(err) => e.note = Some(format!("NRO inválido: {err}")),
        },
        GameKind::Nsp | GameKind::Xci => {
            e.note =
                Some("Nome e capa exigem descriptografar com o seu prod.keys (Fase 3).".into());
        }
    }
    e
}

/// Procura jogos nas pastas (até 3 níveis de subpasta), ordenados por título.
pub fn scan(folders: &[PathBuf]) -> Vec<GameEntry> {
    fn walk(dir: &Path, depth: u32, out: &mut Vec<GameEntry>) {
        let Ok(rd) = fs::read_dir(dir) else { return };
        let mut paths: Vec<PathBuf> = rd.filter_map(|d| d.ok().map(|d| d.path())).collect();
        paths.sort();
        for p in paths {
            if p.is_dir() {
                if depth < 3 {
                    walk(&p, depth + 1, out);
                }
            } else if let Some(kind) = GameKind::from_path(&p) {
                out.push(read_entry(&p, kind));
            }
        }
    }
    let mut out = Vec::new();
    for f in folders {
        walk(f, 0, &mut out);
    }
    out.sort_by_key(|e| e.title.to_lowercase());
    out.dedup_by(|a, b| a.path == b.path);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("switch-emu-test-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn config_roundtrip_and_defaults() {
        let d = tmp("cfg");
        let p = d.join("sub/config.json");
        assert_eq!(Config::load(&p), Config::default());
        let mut c = Config::default();
        assert!(c.add_folder("/jogos".into()));
        assert!(!c.add_folder("/jogos".into()));
        c.sources.push("dono/repo".into());
        c.save(&p).unwrap();
        assert_eq!(Config::load(&p), c);
        // Campos ausentes no JSON usam o padrão.
        fs::write(&p, br#"{"folders":["/x"]}"#).unwrap();
        assert_eq!(Config::load(&p).sources, Vec::<String>::new());
        // JSON inválido não derruba o launcher.
        fs::write(&p, b"{").unwrap();
        assert_eq!(Config::load(&p), Config::default());
    }

    #[test]
    fn kind_from_extension() {
        assert_eq!(
            GameKind::from_path(Path::new("a/b.NRO")),
            Some(GameKind::Nro)
        );
        assert_eq!(GameKind::from_path(Path::new("x.nsp")), Some(GameKind::Nsp));
        assert_eq!(GameKind::from_path(Path::new("x.xci")), Some(GameKind::Xci));
        assert_eq!(GameKind::from_path(Path::new("x.txt")), None);
        assert_eq!(GameKind::from_path(Path::new("semext")), None);
    }

    #[test]
    fn scan_finds_and_sorts() {
        let d = tmp("scan");
        fs::create_dir_all(d.join("sub/deep")).unwrap();
        fs::write(d.join("zeta.nsp"), b"").unwrap();
        fs::write(d.join("sub/Alpha.xci"), b"").unwrap();
        fs::write(d.join("sub/deep/quebrado.nro"), b"lixo").unwrap();
        fs::write(d.join("leia-me.txt"), b"").unwrap();
        let games = scan(std::slice::from_ref(&d));
        let titles: Vec<_> = games.iter().map(|g| g.title.as_str()).collect();
        assert_eq!(titles, ["Alpha", "quebrado", "zeta"]);
        assert!(
            games[1]
                .note
                .as_deref()
                .unwrap()
                .starts_with("NRO inválido")
        );
        assert!(games[2].note.as_deref().unwrap().contains("prod.keys"));
        // Pasta inexistente é ignorada; pasta repetida não duplica.
        assert_eq!(scan(&[d.clone(), d.join("nao-existe"), d]).len(), 3);
    }
}
