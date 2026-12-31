//! MCP protocol logic, independent of HTTP plumbing and of the WebAssembly glue.

use std::fmt::Write as _;

use base64::Engine as _;
use findex_proto::v1::{EntryKind, QueryRequest, QueryResponse, SortField, SourcesResponse};
use serde_json::{Value, json};

use crate::sources;

/// HTTP status codes this Module answers with.
pub struct StatusCode;

impl StatusCode {
    pub const OK: u16 = 200;
    pub const ACCEPTED: u16 = 202;
    pub const BAD_REQUEST: u16 = 400;
    pub const NOT_FOUND: u16 = 404;
}

/// Request headers with lower-case names, as the core passes them.
pub type HeaderMap = [(String, String)];

/// Runs a Query as the request's User.
type Search<'a> = &'a dyn Fn(QueryRequest) -> Result<QueryResponse, String>;

/// What the tools ask the core for, as the request's User.
pub struct Host<'a> {
    pub search: Search<'a>,
    /// Every Source the User may access.
    pub sources: &'a dyn Fn() -> Result<SourcesResponse, String>,
}

const MODERN: &[&str] = &["2026-07-28"];
const LEGACY: &[&str] = &["2025-11-25", "2025-06-18", "2025-03-26"];
const META_VERSION: &str = "io.modelcontextprotocol/protocolVersion";
const TOOL: &str = "search_files";
const INSTRUCTIONS: &str = "findex searches file and folder names across all of the user's \
    devices. Use search_files with space-separated words (all must appear in the name). \
    list_sources shows the devices, their volumes, space and disk health; \
    get_source_properties has the details, such as SMART attributes.";

/// What the protocol layer decided: HTTP status and an optional JSON body.
#[derive(Debug, PartialEq)]
pub struct Reply {
    pub status: u16,
    pub body: Option<Value>,
}

fn ok(id: &Value, result: Value) -> Reply {
    let mut body = json!({ "jsonrpc": "2.0", "id": id });
    body["result"] = result;
    Reply {
        status: StatusCode::OK,
        body: Some(body),
    }
}

fn err(status: u16, id: &Value, code: i64, message: &str, data: Option<Value>) -> Reply {
    let mut error = json!({ "code": code, "message": message });
    if let Some(d) = data {
        error["data"] = d;
    }
    Reply {
        status,
        body: Some(json!({ "jsonrpc": "2.0", "id": id, "error": error })),
    }
}

fn supported() -> Vec<&'static str> {
    MODERN.iter().chain(LEGACY).copied().collect()
}

fn header_str<'a>(h: &'a HeaderMap, name: &str) -> Option<&'a str> {
    h.iter().find(|(k, _)| k == name).map(|(_, v)| v.as_str())
}

/// Decodes the `=?base64?…?=` sentinel form used for non-ASCII header values.
fn decode_header_value(v: &str) -> Option<String> {
    match v
        .strip_prefix("=?base64?")
        .and_then(|r| r.strip_suffix("?="))
    {
        Some(b64) => base64::engine::general_purpose::STANDARD
            .decode(b64)
            .ok()
            .and_then(|b| String::from_utf8(b).ok()),
        None => Some(v.to_owned()),
    }
}

fn tool_definition() -> Value {
    json!({
        "name": TOOL,
        "title": "Search files",
        "description": "Find files and folders by name across the user's devices. Returns path, device, size and date. With partial true the search was cut short and there may be more matches.",
        "inputSchema": {
            "type": "object",
            "properties": {
                "query": { "type": "string", "description": "Words that must all appear in the name (case-insensitive)" },
                "sort": { "type": "string", "enum": ["name", "size", "date_modified"], "default": "name" },
                "descending": { "type": "boolean", "default": false },
                "count": { "type": "integer", "minimum": 1, "maximum": 200, "default": 50 }
            },
            "required": ["query"],
            "additionalProperties": false
        },
        "annotations": { "readOnlyHint": true, "openWorldHint": false }
    })
}

fn tools() -> Vec<Value> {
    let mut all = vec![tool_definition()];
    all.extend(sources::definitions());
    all
}

/// Modern requests mirror body fields into headers; mismatches must be rejected (-32020).
fn check_modern_headers(h: &HeaderMap, req: &Value, version: &str) -> Result<(), &'static str> {
    if header_str(h, "mcp-protocol-version") != Some(version) {
        return Err("MCP-Protocol-Version header missing or not matching _meta");
    }
    let method = req["method"].as_str().unwrap_or_default();
    if header_str(h, "mcp-method") != Some(method) {
        return Err("Mcp-Method header missing or not matching the method");
    }
    if method == "tools/call" {
        let name = header_str(h, "mcp-name").and_then(decode_header_value);
        if name.as_deref() != req["params"]["name"].as_str() {
            return Err("Mcp-Name header missing or not matching params.name");
        }
    }
    Ok(())
}

/// Answers one JSON-RPC request with what `host` returns for the token's User.
#[must_use]
pub fn dispatch(h: &HeaderMap, req: &Value, host: &Host<'_>) -> Reply {
    let null = Value::Null;
    let Some(method) = req["method"].as_str() else {
        return err(
            StatusCode::BAD_REQUEST,
            &null,
            -32600,
            "Invalid Request",
            None,
        );
    };
    let Some(id) = req.get("id") else {
        // A notification: nothing to do, but it's accepted.
        return Reply {
            status: StatusCode::ACCEPTED,
            body: None,
        };
    };
    let server_info = json!({ "name": "findex", "version": env!("CARGO_PKG_VERSION") });

    if method == "initialize" {
        let requested = req["params"]["protocolVersion"]
            .as_str()
            .unwrap_or_default();
        let version = if LEGACY.contains(&requested) {
            requested
        } else {
            LEGACY[0]
        };
        return ok(
            id,
            json!({
                "protocolVersion": version,
                "capabilities": { "tools": {} },
                "serverInfo": server_info,
                "instructions": INSTRUCTIONS,
            }),
        );
    }
    let modern = req["params"]["_meta"][META_VERSION].as_str();
    if let Some(version) = modern {
        if let Err(why) = check_modern_headers(h, req, version) {
            return err(
                StatusCode::BAD_REQUEST,
                id,
                -32020,
                &format!("Header mismatch: {why}"),
                None,
            );
        }
        if !MODERN.contains(&version) {
            let data = json!({ "supported": supported(), "requested": version });
            return err(
                StatusCode::BAD_REQUEST,
                id,
                -32022,
                "Unsupported protocol version",
                Some(data),
            );
        }
    } else if let Some(v) = header_str(h, "mcp-protocol-version")
        && !LEGACY.contains(&v)
    {
        let data = json!({ "supported": supported(), "requested": v });
        return err(
            StatusCode::BAD_REQUEST,
            id,
            -32022,
            "Unsupported protocol version",
            Some(data),
        );
    }
    let complete = |mut result: Value| {
        if modern.is_some() {
            result["resultType"] = json!("complete");
        }
        ok(id, result)
    };
    match method {
        "server/discover" => complete(json!({
            "supportedVersions": supported(),
            "capabilities": { "tools": {} },
            "_meta": { "io.modelcontextprotocol/serverInfo": server_info },
            "instructions": INSTRUCTIONS,
        })),
        "ping" => complete(json!({})),
        "tools/list" => complete(json!({ "tools": tools() })),
        "tools/call" if req["params"]["name"].as_str() == Some(TOOL) => {
            complete(call_search(&req["params"]["arguments"], host.search))
        }
        "tools/call"
            if let Some(tool @ (sources::LIST | sources::PROPERTIES)) =
                req["params"]["name"].as_str() =>
        {
            let args = &req["params"]["arguments"];
            complete(sources::call(tool, args, (host.sources)()))
        }
        "tools/call" => err(StatusCode::OK, id, -32602, "Unknown tool", None),
        _ => err(StatusCode::NOT_FOUND, id, -32601, "Method not found", None),
    }
}

fn call_search(args: &Value, search: Search<'_>) -> Value {
    let Some(text) = args["query"].as_str().filter(|q| !q.trim().is_empty()) else {
        return json!({ "content": [{ "type": "text", "text": "query must be a non-empty string" }], "isError": true });
    };
    let count = args["count"].as_u64().unwrap_or(50).clamp(1, 200);
    let request = QueryRequest {
        query: text.to_owned(),
        sort: match args["sort"].as_str() {
            Some("size") => SortField::Size,
            Some("date_modified") => SortField::DateModified,
            _ => SortField::Name,
        }
        .into(),
        descending: args["descending"].as_bool().unwrap_or(false),
        count: u32::try_from(count).unwrap_or(50),
        ..QueryRequest::default()
    };
    let r = match search(request) {
        Ok(r) => r,
        Err(e) => {
            return json!({ "content": [{ "type": "text", "text": format!("search failed: {e}") }], "isError": true });
        }
    };
    let mut lines = format!("{} matches (showing {})", r.total_results, r.results.len());
    if r.partial {
        lines.push_str(
            "\nThe search took too long and stopped early: there may be more matches. Narrow it down.",
        );
    }
    let results: Vec<Value> = r
        .results
        .iter()
        .map(|hit| {
            let parent = &hit.display_parent_path;
            let sep = if parent.contains('\\') { '\\' } else { '/' };
            let path = format!("{parent}{sep}{}", hit.display_name);
            let _ = write!(lines, "\n{path}  [{}]", hit.device_name);
            let attrs = hit.attributes.clone().unwrap_or_default();
            json!({
                "path": path, "device": hit.device_name,
                "folder": hit.kind() == EntryKind::Folder,
                "size": attrs.size, "date_modified_ns": attrs.date_modified_ns,
            })
        })
        .collect();
    json!({
        "content": [{ "type": "text", "text": lines }],
        "structuredContent": { "total": r.total_results, "partial": r.partial, "results": results },
        "isError": false,
    })
}

#[cfg(test)]
#[path = "mcp_tests.rs"]
mod tests;
