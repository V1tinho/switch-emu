//! Loaders de executáveis do Switch (Fase 3).
//!
//! - Metadados de NRO (ícone, NACP), usados pelo launcher.
//! - Carregamento de NRO no espaço de endereçamento ([`load_nro`]).

pub mod load;
pub mod nacp;
pub mod nro;

pub use load::{LoadError, LoadedNro, load_nro};
pub use nacp::Nacp;
pub use nro::{NroAssets, NroError, NroHeader, parse_assets, parse_header};
