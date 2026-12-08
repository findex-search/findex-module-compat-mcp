use findex_proto::v1::{Attributes, QueryRequest, QueryResponse, Result as QueryResult};
use serde_json::{Value, json};

use super::{StatusCode, dispatch};

// Takes the request by value because `dispatch` expects `Fn(QueryRequest)`.
#[allow(clippy::needless_pass_by_value, clippy::unnecessary_wraps)]
fn search(q: QueryRequest) -> Result<QueryResponse, String> {
    Ok(QueryResponse {
        total_results: 1,
        results: vec![QueryResult {
            device_name: "pc".into(),
            display_parent_path: r"C:\Users\alex".into(),
            display_name: format!("{}.txt", q.query),
            attributes: Some(Attributes {
                size: Some(5),
                ..Attributes::default()
            }),
            ..QueryResult::default()
        }],
        ..QueryResponse::default()
    })
}

fn headers(pairs: &[(&'static str, &str)]) -> Vec<(String, String)> {
    pairs
        .iter()
        .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
        .collect()
}

const NONE: &[(String, String)] = &[];

fn modern(method: &str, params: Value) -> Value {
    let mut params = params;
    params["_meta"] = json!({ "io.modelcontextprotocol/protocolVersion": "2026-07-28", "io.modelcontextprotocol/clientInfo": { "name": "t", "version": "1" }, "io.modelcontextprotocol/clientCapabilities": {} });
    json!({ "jsonrpc": "2.0", "id": 1, "method": method, "params": params })
}

fn body(r: &super::Reply) -> &Value {
    r.body.as_ref().unwrap_or(&Value::Null)
}

#[test]
fn modern_tools_call_with_matching_headers() {
    let req = modern(
        "tools/call",
        json!({ "name": "search_files", "arguments": { "query": "notes" } }),
    );
    let h = headers(&[
        ("mcp-protocol-version", "2026-07-28"),
        ("mcp-method", "tools/call"),
        ("mcp-name", "search_files"),
    ]);
    let r = dispatch(&h, &req, &search);
    assert_eq!(r.status, StatusCode::OK);
    assert_eq!(body(&r)["result"]["resultType"], "complete");
    assert_eq!(
        body(&r)["result"]["structuredContent"]["results"][0]["path"],
        r"C:\Users\alex\notes.txt"
    );
    assert!(
        body(&r)["result"]["content"][0]["text"]
            .as_str()
            .is_some_and(|t| t.starts_with("1 matches"))
    );
}

#[test]
fn header_mismatch_and_unsupported_version_are_modern_errors() {
    let req = modern("tools/list", json!({}));
    let wrong = headers(&[
        ("mcp-protocol-version", "2026-07-28"),
        ("mcp-method", "tools/call"),
    ]);
    let r = dispatch(&wrong, &req, &search);
    assert_eq!(
        (r.status, body(&r)["error"]["code"].clone()),
        (StatusCode::BAD_REQUEST, json!(-32020))
    );

    let mut future = modern("tools/list", json!({}));
    future["params"]["_meta"]["io.modelcontextprotocol/protocolVersion"] = json!("2099-01-01");
    let h = headers(&[
        ("mcp-protocol-version", "2099-01-01"),
        ("mcp-method", "tools/list"),
    ]);
    let r = dispatch(&h, &future, &search);
    assert_eq!(body(&r)["error"]["code"], -32022);
    assert!(
        body(&r)["error"]["data"]["supported"]
            .as_array()
            .is_some_and(|v| v.contains(&json!("2026-07-28")))
    );
}

#[test]
fn base64_encoded_tool_name_header_is_decoded() {
    let req = modern(
        "tools/call",
        json!({ "name": "search_files", "arguments": { "query": "x" } }),
    );
    let h = headers(&[
        ("mcp-protocol-version", "2026-07-28"),
        ("mcp-method", "tools/call"),
        ("mcp-name", "=?base64?c2VhcmNoX2ZpbGVz?="),
    ]);
    assert_eq!(dispatch(&h, &req, &search).status, StatusCode::OK);
}

#[test]
fn legacy_initialize_then_tools_list() {
    let init = json!({ "jsonrpc": "2.0", "id": 0, "method": "initialize", "params": { "protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": { "name": "old", "version": "1" } } });
    let r = dispatch(NONE, &init, &search);
    assert_eq!(body(&r)["result"]["protocolVersion"], "2025-06-18");
    let list = json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" });
    let h = headers(&[("mcp-protocol-version", "2025-06-18")]);
    let r = dispatch(&h, &list, &search);
    assert_eq!(body(&r)["result"]["tools"][0]["name"], "search_files");
    assert!(body(&r)["result"].get("resultType").is_none());
}

#[test]
fn discover_notifications_unknown_method_and_bad_args() {
    let r = dispatch(
        &headers(&[
            ("mcp-protocol-version", "2026-07-28"),
            ("mcp-method", "server/discover"),
        ]),
        &modern("server/discover", json!({})),
        &search,
    );
    assert!(
        body(&r)["result"]["supportedVersions"]
            .as_array()
            .is_some_and(|v| v.len() == 4)
    );

    let note = json!({ "jsonrpc": "2.0", "method": "notifications/initialized" });
    assert_eq!(dispatch(NONE, &note, &search).status, StatusCode::ACCEPTED);

    let unknown = json!({ "jsonrpc": "2.0", "id": 3, "method": "resources/list" });
    let r = dispatch(NONE, &unknown, &search);
    assert_eq!(
        (r.status, body(&r)["error"]["code"].clone()),
        (StatusCode::NOT_FOUND, json!(-32601))
    );

    let empty = json!({ "jsonrpc": "2.0", "id": 4, "method": "tools/call", "params": { "name": "search_files", "arguments": { "query": "  " } } });
    assert_eq!(
        body(&dispatch(NONE, &empty, &search))["result"]["isError"],
        true
    );
}
