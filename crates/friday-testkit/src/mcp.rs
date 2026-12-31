//! What Google's servers for AI agents have in common.

use serde_json::{Value, json};

use crate::Headers;

/// The refusal of a request whose headers don't say what its body says. As the real ones do, before
/// they look at the sign-in.
pub fn mismatch(headers: &Headers, request: &Value) -> Option<(String, String)> {
    let params = &request["params"];
    let said = [
        (
            "mcp-protocol-version",
            &params["_meta"]["io.modelcontextprotocol/protocolVersion"],
        ),
        ("mcp-method", &request["method"]),
        ("mcp-name", &params["name"]),
    ];
    let differs = said
        .iter()
        .any(|(name, value)| headers.get(*name).map(String::as_str) != value.as_str());
    let error = json!({ "error": { "code": -32020, "message": "Header mismatch" } });
    differs.then(|| ("400 Bad Request".into(), with_id(request, error).to_string()))
}

pub fn with_id(request: &Value, mut answer: Value) -> Value {
    answer["jsonrpc"] = json!("2.0");
    answer["id"] = request["id"].clone();
    answer
}
