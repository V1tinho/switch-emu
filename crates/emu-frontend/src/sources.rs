//! Fontes de homebrew: projetos open source no GitHub.
//!
//! Uma fonte é um repositório (`dono/repo`). O launcher consulta a release
//! mais recente pela API pública do GitHub e oferece para baixar os arquivos
//! `.nro` anexados a ela. Só arquivos `.nro` (homebrew) são aceitos.

use std::io::Write;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use serde::Deserialize;

/// Extrai `dono/repo` de `dono/repo`, `github.com/dono/repo` ou uma URL completa.
pub fn parse_repo(input: &str) -> Option<String> {
    let s = input.trim().trim_end_matches('/').trim_end_matches(".git");
    let s = s
        .strip_prefix("https://")
        .or_else(|| s.strip_prefix("http://"))
        .unwrap_or(s);
    let s = s.strip_prefix("www.").unwrap_or(s);
    let s = s.strip_prefix("github.com/").unwrap_or(s);
    let mut parts = s.split('/');
    let (owner, repo) = (parts.next()?, parts.next()?);
    let valid = |p: &str| {
        !p.is_empty()
            && p.chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
    };
    // Donos no GitHub começam com letra ou número; "." e ".." nunca são nomes.
    let owner_ok = valid(owner) && owner.starts_with(|c: char| c.is_ascii_alphanumeric());
    let repo_ok = valid(repo) && repo != "." && repo != "..";
    (owner_ok && repo_ok).then(|| format!("{owner}/{repo}"))
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Asset {
    pub name: String,
    pub size: u64,
    pub browser_download_url: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Release {
    pub tag_name: String,
    #[serde(default)]
    pub name: Option<String>,
    pub assets: Vec<Asset>,
}

impl Release {
    /// Só os anexos `.nro`.
    pub fn nro_assets(&self) -> impl Iterator<Item = &Asset> {
        self.assets
            .iter()
            .filter(|a| a.name.to_ascii_lowercase().ends_with(".nro"))
    }
}

fn agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .timeout_global(Some(std::time::Duration::from_secs(60)))
        .build()
        .into()
}

/// Consulta a release mais recente de `dono/repo`.
pub fn latest_release(repo: &str) -> Result<Release> {
    let url = format!("https://api.github.com/repos/{repo}/releases/latest");
    let mut resp = agent()
        .get(&url)
        .header("User-Agent", "switch-emu-launcher")
        .header("Accept", "application/vnd.github+json")
        .call()
        .with_context(|| format!("consultando {repo}"))?;
    resp.body_mut()
        .read_json::<Release>()
        .context("resposta inesperada do GitHub")
}

/// Nome de arquivo seguro para gravar no disco (sem separadores de caminho).
pub fn safe_file_name(name: &str) -> Option<String> {
    let n = Path::new(name).file_name()?.to_str()?;
    (!n.starts_with('.') && n.to_ascii_lowercase().ends_with(".nro")).then(|| n.to_string())
}

/// Baixa um anexo `.nro` para `dir` e devolve o caminho gravado.
pub fn download(asset: &Asset, dir: &Path) -> Result<PathBuf> {
    let Some(name) = safe_file_name(&asset.name) else {
        bail!("só arquivos .nro podem ser baixados: {}", asset.name);
    };
    if !asset
        .browser_download_url
        .starts_with("https://github.com/")
    {
        bail!(
            "URL de download fora do GitHub: {}",
            asset.browser_download_url
        );
    }
    std::fs::create_dir_all(dir)?;
    let dest = dir.join(&name);
    let tmp = dir.join(format!(".{name}.part"));
    let mut resp = agent()
        .get(&asset.browser_download_url)
        .header("User-Agent", "switch-emu-launcher")
        .call()
        .with_context(|| format!("baixando {name}"))?;
    let mut reader = resp.body_mut().as_reader();
    let mut file = std::fs::File::create(&tmp)?;
    std::io::copy(&mut reader, &mut file)?;
    file.flush()?;
    drop(file);
    std::fs::rename(&tmp, &dest)?;
    Ok(dest)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repo_parsing() {
        let ok = Some("dono/repo".to_string());
        assert_eq!(parse_repo("dono/repo"), ok);
        assert_eq!(parse_repo(" https://github.com/dono/repo/ "), ok);
        assert_eq!(parse_repo("github.com/dono/repo.git"), ok);
        assert_eq!(parse_repo("https://www.github.com/dono/repo/releases"), ok);
        assert_eq!(parse_repo("dono"), None);
        assert_eq!(parse_repo("dono/"), None);
        assert_eq!(parse_repo("dono/re po"), None);
        assert_eq!(parse_repo("../../etc"), None);
        assert_eq!(parse_repo("dono/.."), None);
        assert_eq!(parse_repo("dono/.github").as_deref(), Some("dono/.github"));
    }

    #[test]
    fn release_json_and_nro_filter() {
        // Formato da API "Get the latest release" do GitHub (campos usados).
        let json = r#"{
            "tag_name": "v1.0", "name": "Versão 1",
            "assets": [
                {"name": "app.nro", "size": 10, "browser_download_url": "https://github.com/d/r/releases/download/v1.0/app.nro"},
                {"name": "fonte.zip", "size": 20, "browser_download_url": "https://github.com/d/r/releases/download/v1.0/fonte.zip"},
                {"name": "Outro.NRO", "size": 30, "browser_download_url": "https://github.com/d/r/releases/download/v1.0/Outro.NRO"}
            ],
            "body": "ignorado"
        }"#;
        let r: Release = serde_json::from_str(json).unwrap();
        assert_eq!(r.tag_name, "v1.0");
        let names: Vec<_> = r.nro_assets().map(|a| a.name.as_str()).collect();
        assert_eq!(names, ["app.nro", "Outro.NRO"]);
    }

    #[test]
    fn file_names_are_sanitized() {
        assert_eq!(safe_file_name("app.nro").as_deref(), Some("app.nro"));
        assert_eq!(safe_file_name("../../x.nro").as_deref(), Some("x.nro"));
        assert_eq!(safe_file_name("jogo.nsp"), None);
        assert_eq!(safe_file_name(".oculto.nro"), None);
    }

    #[test]
    fn download_rejects_non_nro_and_foreign_hosts() {
        let dir = std::env::temp_dir();
        let a = |name: &str, url: &str| Asset {
            name: name.into(),
            size: 0,
            browser_download_url: url.into(),
        };
        assert!(download(&a("jogo.xci", "https://github.com/a/b/x.xci"), &dir).is_err());
        assert!(download(&a("app.nro", "https://exemplo.com/app.nro"), &dir).is_err());
    }
}
