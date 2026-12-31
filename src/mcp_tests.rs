use findex_proto::v1::{Attributes, QueryRequest, QueryResponse, Result as QueryResult};
use serde_json::{Value, json};

use super::{Host, StatusCode, dispatch};

const HOST: Host<'static> = Host {
    search: &search,
    sources: &|| Ok(findex_proto::v1::SourcesResponse::default()),
};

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
    let r = dispatch(&h, &req, &HOST);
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
fn a_search_cut_short_says_so() {
    let host = Host {
        search: &|_| {
            Ok(QueryResponse {
                partial: true,
                ..QueryResponse::default()
            })
        },
        ..HOST
    };
    let call = json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": { "name": "search_files", "arguments": { "query": "x" } } });
    let r = dispatch(NONE, &call, &host);
    let result = &body(&r)["result"];
    assert_eq!(result["structuredContent"]["partial"], true);
    assert!(
        result["content"][0]["text"]
            .as_str()
            .is_some_and(|t| t.contains("may be more"))
    );
}

#[test]
fn header_mismatch_and_unsupported_version_are_modern_errors() {
    let req = modern("tools/list", json!({}));
    let wrong = headers(&[
        ("mcp-protocol-version", "2026-07-28"),
        ("mcp-method", "tools/call"),
    ]);
    let r = dispatch(&wrong, &req, &HOST);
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
    let r = dispatch(&h, &future, &HOST);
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
    assert_eq!(dispatch(&h, &req, &HOST).status, StatusCode::OK);
}

#[test]
fn legacy_initialize_then_tools_list() {
    let init = json!({ "jsonrpc": "2.0", "id": 0, "method": "initialize", "params": { "protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": { "name": "old", "version": "1" } } });
    let r = dispatch(NONE, &init, &HOST);
    assert_eq!(body(&r)["result"]["protocolVersion"], "2025-06-18");
    let list = json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" });
    let h = headers(&[("mcp-protocol-version", "2025-06-18")]);
    let r = dispatch(&h, &list, &HOST);
    assert_eq!(body(&r)["result"]["tools"][0]["name"], "search_files");
    assert!(body(&r)["result"].get("resultType").is_none());
    let names: Vec<_> = body(&r)["result"]["tools"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|t| t["name"].clone())
        .collect();
    assert_eq!(
        names,
        ["search_files", "list_sources", "get_source_properties"]
    );
    let call = json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": { "name": "list_sources" } });
    let r = dispatch(&h, &call, &HOST);
    assert_eq!(
        body(&r)["result"]["structuredContent"]["devices"],
        json!([])
    );
}

#[test]
fn discover_notifications_unknown_method_and_bad_args() {
    let r = dispatch(
        &headers(&[
            ("mcp-protocol-version", "2026-07-28"),
            ("mcp-method", "server/discover"),
        ]),
        &modern("server/discover", json!({})),
        &HOST,
    );
    assert!(
        body(&r)["result"]["supportedVersions"]
            .as_array()
            .is_some_and(|v| v.len() == 4)
    );

    let note = json!({ "jsonrpc": "2.0", "method": "notifications/initialized" });
    assert_eq!(dispatch(NONE, &note, &HOST).status, StatusCode::ACCEPTED);

    let unknown = json!({ "jsonrpc": "2.0", "id": 3, "method": "resources/list" });
    let r = dispatch(NONE, &unknown, &HOST);
    assert_eq!(
        (r.status, body(&r)["error"]["code"].clone()),
        (StatusCode::NOT_FOUND, json!(-32601))
    );

    let empty = json!({ "jsonrpc": "2.0", "id": 4, "method": "tools/call", "params": { "name": "search_files", "arguments": { "query": "  " } } });
    assert_eq!(
        body(&dispatch(NONE, &empty, &HOST))["result"]["isError"],
        true
    );
}
