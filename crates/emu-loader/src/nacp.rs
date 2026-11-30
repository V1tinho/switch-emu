//! NACP (ApplicationControlProperty): nome, autor e versão de um título.
//!
//! Fonte pública: `nacp.h` da libnx. Campos usados:
//!
//! ```text
//! 0x0000  NacpLanguageEntry lang[16]   { char name[0x200]; char author[0x100]; }
//! 0x3060  char display_version[0x10]
//! total   0x4000 bytes
//! ```
//!
//! As strings são UTF-8 terminadas em zero. Os títulos podem vir comprimidos
//! (TitlesDataFormat == 1, DEFLATE); homebrew não usa isso e ainda não
//! tratamos. Não dependemos da ordem dos idiomas: usamos a primeira entrada
//! preenchida.

pub const NACP_SIZE: usize = 0x4000;
const ENTRY_SIZE: usize = 0x300;
const NAME_SIZE: usize = 0x200;
const AUTHOR_SIZE: usize = 0x100;
const DISPLAY_VERSION: usize = 0x3060;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LanguageEntry {
    pub name: String,
    pub author: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Nacp {
    /// As 16 entradas de idioma, na ordem do arquivo.
    pub entries: Vec<LanguageEntry>,
    pub display_version: String,
}

fn c_string(b: &[u8]) -> String {
    let end = b.iter().position(|&c| c == 0).unwrap_or(b.len());
    String::from_utf8_lossy(&b[..end]).trim().to_string()
}

impl Nacp {
    /// `None` se o buffer for menor que um NACP.
    pub fn parse(b: &[u8]) -> Option<Self> {
        if b.len() < NACP_SIZE {
            return None;
        }
        let entries = (0..16)
            .map(|i| {
                let e = &b[i * ENTRY_SIZE..(i + 1) * ENTRY_SIZE];
                LanguageEntry {
                    name: c_string(&e[..NAME_SIZE]),
                    author: c_string(&e[NAME_SIZE..NAME_SIZE + AUTHOR_SIZE]),
                }
            })
            .collect();
        Some(Self {
            entries,
            display_version: c_string(&b[DISPLAY_VERSION..DISPLAY_VERSION + 0x10]),
        })
    }

    fn first_filled(&self) -> Option<&LanguageEntry> {
        self.entries.iter().find(|e| !e.name.is_empty())
    }

    pub fn title(&self) -> Option<&str> {
        self.first_filled().map(|e| e.name.as_str())
    }

    pub fn author(&self) -> Option<&str> {
        self.first_filled()
            .map(|e| e.author.as_str())
            .filter(|a| !a.is_empty())
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub fn build_nacp(name: &str, author: &str, version: &str) -> Vec<u8> {
        let mut b = vec![0u8; NACP_SIZE];
        // Como o nacptool do devkitPro: o mesmo texto em todos os idiomas.
        for i in 0..16 {
            let e = i * ENTRY_SIZE;
            b[e..e + name.len()].copy_from_slice(name.as_bytes());
            b[e + NAME_SIZE..e + NAME_SIZE + author.len()].copy_from_slice(author.as_bytes());
        }
        b[DISPLAY_VERSION..DISPLAY_VERSION + version.len()].copy_from_slice(version.as_bytes());
        b
    }

    #[test]
    fn parses_fields() {
        let n = Nacp::parse(&build_nacp("Olá Mundo", "Fulano", "0.1")).unwrap();
        assert_eq!(n.title(), Some("Olá Mundo"));
        assert_eq!(n.author(), Some("Fulano"));
        assert_eq!(n.display_version, "0.1");
        assert_eq!(n.entries.len(), 16);
    }

    #[test]
    fn uses_first_filled_language() {
        let mut b = vec![0u8; NACP_SIZE];
        let e = 3 * ENTRY_SIZE;
        b[e..e + 4].copy_from_slice(b"Jogo");
        let n = Nacp::parse(&b).unwrap();
        assert_eq!(n.title(), Some("Jogo"));
        assert_eq!(n.author(), None);
    }

    #[test]
    fn too_small_is_none() {
        assert_eq!(Nacp::parse(&[0; 100]), None);
    }
}
