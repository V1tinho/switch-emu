//! Loaders de executáveis do Switch (Fase 3).
//!
//! Por enquanto: leitura de metadados de NRO (ícone, NACP), usada pelo launcher.

pub mod nacp;
pub mod nro;

pub use nacp::Nacp;
pub use nro::{NroAssets, NroError, NroHeader, parse_assets, parse_header};
