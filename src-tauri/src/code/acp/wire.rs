//! JSON-RPC 2.0 over stdio, one message per line, as ACP frames it.
//!
//! Pure: what a line says, and the bytes of what the client writes. A line
//! longer than [`MAX_LINE`] is refused before it is parsed, and so is
//! anything that is not one of the three shapes below: the engine's output
//! is read, never trusted to be well formed.

use serde_json::{json, Value};

/// The longest line the client reads (a tool's whole output fits; a
/// flood does not).
pub const MAX_LINE: usize = 8 * 1024 * 1024;

/// One message from the engine.
#[derive(Clone, Debug, PartialEq)]
pub enum Incoming {
    /// The answer to one of the client's requests.
    Response {
        id: u64,
        outcome: Result<Value, RpcError>,
    },
    /// The engine asks the client something (`session/request_permission`).
    Request {
        id: Value,
        method: String,
        params: Value,
    },
    /// The engine tells the client something (`session/update`).
    Notification { method: String, params: Value },
}

/// A JSON-RPC error.
#[derive(Clone, Debug, PartialEq)]
pub struct RpcError {
    pub code: i64,
    pub message: String,
}

/// Why a line was not read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WireError {
    TooLong,
    NotJson,
    NotRpc,
}

/// Reads one line (without its newline).
pub fn parse_line(line: &[u8]) -> Result<Incoming, WireError> {
    if line.len() > MAX_LINE {
        return Err(WireError::TooLong);
    }
    let value: Value = serde_json::from_slice(line).map_err(|_| WireError::NotJson)?;
    let Value::Object(map) = value else {
        return Err(WireError::NotRpc);
    };
    if map.get("jsonrpc").and_then(Value::as_str) != Some("2.0") {
        return Err(WireError::NotRpc);
    }
    let method = map
        .get("method")
        .and_then(Value::as_str)
        .map(str::to_string);
    let params = map.get("params").cloned().unwrap_or(Value::Null);
    match (map.get("id"), method) {
        (Some(id), Some(method)) if !id.is_null() => Ok(Incoming::Request {
            id: id.clone(),
            method,
            params,
        }),
        (None, Some(method)) => Ok(Incoming::Notification { method, params }),
        (Some(id), None) => {
            // The client numbers its requests: any other id answers nothing.
            let id = id.as_u64().ok_or(WireError::NotRpc)?;
            let outcome = match (map.get("result"), map.get("error")) {
                (Some(result), None) => Ok(result.clone()),
                (None, Some(error)) => Err(RpcError {
                    code: error.get("code").and_then(Value::as_i64).unwrap_or(0),
                    message: error
                        .get("message")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .chars()
                        .take(2000)
                        .collect(),
                }),
                _ => return Err(WireError::NotRpc),
            };
            Ok(Incoming::Response { id, outcome })
        }
        _ => Err(WireError::NotRpc),
    }
}

/// A request of the client, newline included.
#[must_use]
pub fn request(id: u64, method: &str, params: &Value) -> Vec<u8> {
    line(&json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}))
}

/// A request under an id the caller keeps (the ACP engine relays the
/// facade's own ids to a session's runtime, lot C8.7), newline included.
#[must_use]
pub fn request_with_id(id: &Value, method: &str, params: &Value) -> Vec<u8> {
    line(&json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}))
}

/// A notification of the client (`session/cancel`), newline included.
#[must_use]
pub fn notification(method: &str, params: &Value) -> Vec<u8> {
    line(&json!({"jsonrpc": "2.0", "method": method, "params": params}))
}

/// The client's answer to one of the engine's requests.
#[must_use]
pub fn respond(id: &Value, result: &Value) -> Vec<u8> {
    line(&json!({"jsonrpc": "2.0", "id": id, "result": result}))
}

/// The client's refusal of one of the engine's requests (a method it does
/// not serve: `fs/*`, `terminal/*`, anything new).
#[must_use]
pub fn respond_error(id: &Value, code: i64, message: &str) -> Vec<u8> {
    line(&json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": message}}))
}

/// JSON-RPC's "method not found".
pub const METHOD_NOT_FOUND: i64 = -32601;

fn line(value: &Value) -> Vec<u8> {
    let mut bytes = serde_json::to_vec(value).unwrap_or_default();
    bytes.push(b'\n');
    bytes
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

    #[test]
    fn the_three_shapes_are_told_apart() {
        assert_eq!(
            parse_line(br#"{"jsonrpc":"2.0","id":3,"result":{"ok":true}}"#).unwrap(),
            Incoming::Response {
                id: 3,
                outcome: Ok(json!({"ok": true}))
            }
        );
        assert_eq!(
            parse_line(br#"{"jsonrpc":"2.0","id":4,"error":{"code":-32603,"message":"no"}}"#)
                .unwrap(),
            Incoming::Response {
                id: 4,
                outcome: Err(RpcError {
                    code: -32603,
                    message: "no".into()
                })
            }
        );
        assert!(matches!(
            parse_line(br#"{"jsonrpc":"2.0","id":"p1","method":"session/request_permission","params":{}}"#).unwrap(),
            Incoming::Request { method, .. } if method == "session/request_permission"
        ));
        assert!(matches!(
            parse_line(br#"{"jsonrpc":"2.0","method":"session/update","params":{"a":1}}"#).unwrap(),
            Incoming::Notification { method, .. } if method == "session/update"
        ));
    }

    #[test]
    fn what_is_not_json_rpc_is_refused() {
        assert_eq!(parse_line(b"hello"), Err(WireError::NotJson));
        assert_eq!(parse_line(b"[1]"), Err(WireError::NotRpc));
        assert_eq!(
            parse_line(br#"{"id":1,"result":{}}"#),
            Err(WireError::NotRpc)
        );
        assert_eq!(
            parse_line(br#"{"jsonrpc":"2.0","id":"x","result":{}}"#),
            Err(WireError::NotRpc)
        );
        assert_eq!(
            parse_line(br#"{"jsonrpc":"2.0","id":1,"result":{},"error":{}}"#),
            Err(WireError::NotRpc)
        );
        let long = vec![b' '; MAX_LINE + 1];
        assert_eq!(parse_line(&long), Err(WireError::TooLong));
    }

    #[test]
    fn what_the_client_writes_is_one_line() {
        let bytes = request(1, "initialize", &json!({"protocolVersion": 1}));
        assert_eq!(bytes.last(), Some(&b'\n'));
        assert_eq!(bytes.iter().filter(|b| **b == b'\n').count(), 1);
        let back: Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(back["method"], "initialize");
        let refused = respond_error(&json!("r"), METHOD_NOT_FOUND, "no");
        let back: Value = serde_json::from_slice(&refused).unwrap();
        assert_eq!(back["error"]["code"], METHOD_NOT_FOUND);
    }
}
