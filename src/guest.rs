//! WebAssembly glue: the `findex:module` world exports, backed by [`crate::dispatch`].
//!
//! The only module allowed unsafe code: `wit-bindgen`'s generated ABI glue (`generate!` and
//! `export!`). No hand-written unsafe code lives here.
#![allow(unsafe_code)]

use findex_proto::v1::{QueryRequest, QueryResponse, SourcesResponse};
use prost::Message as _;
use serde_json::{Value, json};

/// Bindings generated from `wit/module.wit`. Generated code doesn't follow our lint set, so lints
/// are relaxed for this module only.
#[allow(clippy::all, clippy::pedantic)]
mod bindings {
    wit_bindgen::generate!({
        world: "module",
        path: "wit",
        pub_export_macro: true,
        default_bindings_module: "crate::guest::bindings",
    });
}

use bindings::Guest;
use bindings::findex::module::host;
use bindings::findex::module::types::{FieldError, HttpRequest, HttpResponse, Info, TcpOutput};

fn response(status: u16, body: Option<&Value>) -> HttpResponse {
    let mut headers = Vec::new();
    if status == 401 {
        headers.push(("www-authenticate".into(), "Bearer".into()));
    }
    if body.is_some() {
        headers.push(("content-type".into(), "application/json".into()));
    }
    HttpResponse {
        status,
        headers,
        body: body.map(|b| b.to_string().into_bytes()).unwrap_or_default(),
    }
}

struct Mcp;

impl Guest for Mcp {
    fn info() -> Info {
        Info {
            name: "compat-mcp".into(),
            version: env!("CARGO_PKG_VERSION").into(),
            description: "Model Context Protocol at /mcp, so AI assistants can search your \
                files and see your devices, volumes and disk health (read-only). Clients authenticate with a findex API token."
                .into(),
            author: "findex".into(),
            link: String::new(), // set once the repository is public
            http_routes: vec!["/mcp".into()],
            folders: None,
            tcp_listeners: Vec::new(),
            settings: Vec::new(),
        }
    }

    fn validate(_: Vec<(String, String)>) -> Vec<FieldError> {
        Vec::new()
    }

    fn handle_http(req: HttpRequest) -> HttpResponse {
        // GET/DELETE: no standalone streams or sessions in revision 2026-07-28.
        if req.method != "POST" {
            return response(405, None);
        }
        let Some(caller) = req.caller else {
            return response(401, None);
        };
        let Ok(body) = serde_json::from_slice::<Value>(&req.body) else {
            let error = json!({ "jsonrpc": "2.0", "id": null,
                "error": { "code": -32700, "message": "Parse error" } });
            return response(400, Some(&error));
        };
        let search = |q: QueryRequest| {
            let reply = host::search(caller, &q.encode_to_vec())?;
            QueryResponse::decode(reply.as_slice()).map_err(|e| e.to_string())
        };
        let sources = || {
            let reply = host::sources(caller)?;
            SourcesResponse::decode(reply.as_slice()).map_err(|e| e.to_string())
        };
        let core = crate::Host {
            search: &search,
            sources: &sources,
        };
        let reply = crate::dispatch(&req.headers, &body, &core);
        response(reply.status, reply.body.as_ref())
    }

    fn tcp_open(_: String) -> TcpOutput {
        TcpOutput {
            data: Vec::new(),
            close: true,
        }
    }

    fn tcp_receive(_: Vec<u8>) -> TcpOutput {
        Self::tcp_open(String::new())
    }
}

bindings::export!(Mcp);
