//! `compat-mcp`: a Module answering the Model Context Protocol at `/mcp` (Streamable HTTP), so AI
//! assistants can search the Catalog. Dual-era: modern clients (revision 2026-07-28, per-request
//! `_meta`) and legacy clients (`initialize` handshake, 2025-03-26 … 2025-11-25). Read-only
//! tools: `search_files`, `list_sources` and `get_source_properties`. The core authenticates the Bearer API Token and checks `Host`/`Origin`;
//! results are limited to the token's User.

mod mcp;
mod sources;

pub use mcp::{HeaderMap, Host, Reply, StatusCode, dispatch};

#[cfg(target_arch = "wasm32")]
mod guest;
