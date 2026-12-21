//! NDJSON control protocol shared with the Go sidecar (`internal/ipc`).

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::fmt;

pub const IPC_VERSION: u32 = 1;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Request {
    pub v: u32,
    pub id: u64,
    pub method: String,
    #[serde(default)]
    pub params: Value,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Response {
    pub v: u32,
    pub id: u64,
    pub ok: bool,
    #[serde(default)]
    pub result: Option<Value>,
    #[serde(default)]
    pub error: Option<IpcError>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct IpcError {
    pub code: String,
    pub message: String,
    #[serde(default)]
    pub field: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Event {
    pub v: u32,
    pub event: String,
    pub seq: u64,
    #[serde(default)]
    pub data: Option<Value>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Incoming {
    Response(Response),
    Event(Event),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ParseError {
    InvalidJson(String),
    InvalidEnvelope(String),
    UnsupportedVersion(u32),
}

impl fmt::Display for ParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ParseError::InvalidJson(msg) => write!(f, "invalid JSON: {msg}"),
            ParseError::InvalidEnvelope(msg) => write!(f, "invalid IPC envelope: {msg}"),
            ParseError::UnsupportedVersion(v) => write!(f, "unsupported IPC version: {v}"),
        }
    }
}

impl std::error::Error for ParseError {}

/// Parse and validate one NDJSON line from the sidecar.
pub fn parse_line(line: &str) -> Result<Incoming, ParseError> {
    let value: Value =
        serde_json::from_str(line.trim()).map_err(|e| ParseError::InvalidJson(e.to_string()))?;
    let object = value
        .as_object()
        .ok_or_else(|| ParseError::InvalidEnvelope("frame is not a JSON object".into()))?;
    let version = object
        .get("v")
        .and_then(Value::as_u64)
        .ok_or_else(|| ParseError::InvalidEnvelope("missing numeric v field".into()))?;
    if version != IPC_VERSION as u64 {
        return Err(ParseError::UnsupportedVersion(version as u32));
    }
    if object.contains_key("event") {
        let event: Event = serde_json::from_value(value)
            .map_err(|e| ParseError::InvalidEnvelope(e.to_string()))?;
        return Ok(Incoming::Event(event));
    }
    if object.contains_key("ok") || object.contains_key("id") {
        let response: Response = serde_json::from_value(value)
            .map_err(|e| ParseError::InvalidEnvelope(e.to_string()))?;
        return Ok(Incoming::Response(response));
    }
    Err(ParseError::InvalidEnvelope(
        "frame has neither response nor event fields".into(),
    ))
}

/// Serialise a request as one compact NDJSON line (including trailing '\n').
pub fn encode_request_line(request: &Request) -> Result<String, serde_json::Error> {
    let mut line = serde_json::to_string(request)?;
    line.push('\n');
    Ok(line)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn parses_ok_response() {
        let line = r#"{"v":1,"id":7,"ok":true,"result":{"version":"0.1.0","pid":42}}"#;
        let parsed = parse_line(line).expect("parse ok response");
        match parsed {
            Incoming::Response(resp) => {
                assert_eq!(resp.v, 1);
                assert_eq!(resp.id, 7);
                assert!(resp.ok);
                assert!(resp.error.is_none());
                assert_eq!(resp.result.unwrap()["version"], "0.1.0");
            }
            other => panic!("expected response, got {other:?}"),
        }
    }

    #[test]
    fn parses_error_response() {
        let line = r#"{"v":1,"id":8,"ok":false,"error":{"code":"boom","message":"failed"}}"#;
        match parse_line(line).expect("parse error response") {
            Incoming::Response(resp) => {
                assert!(!resp.ok);
                let err = resp.error.expect("error object");
                assert_eq!(err.code, "boom");
                assert_eq!(err.message, "failed");
            }
            other => panic!("expected response, got {other:?}"),
        }
    }

    #[test]
    fn parses_event() {
        let line = r#"{"v":1,"event":"service.started","seq":1,"data":{"version":"test"}}"#;
        match parse_line(line).expect("parse event") {
            Incoming::Event(ev) => {
                assert_eq!(ev.event, "service.started");
                assert_eq!(ev.seq, 1);
                assert_eq!(ev.data.unwrap()["version"], "test");
            }
            other => panic!("expected event, got {other:?}"),
        }
    }

    #[test]
    fn rejects_malformed_json() {
        assert!(matches!(parse_line("{not json"), Err(ParseError::InvalidJson(_))));
    }

    #[test]
    fn rejects_unsupported_version() {
        let line = r#"{"v":2,"id":1,"ok":true,"result":{}}"#;
        assert_eq!(parse_line(line), Err(ParseError::UnsupportedVersion(2)));
    }

    #[test]
    fn rejects_frame_without_discriminator() {
        let line = r#"{"v":1,"hello":"world"}"#;
        assert!(matches!(parse_line(line), Err(ParseError::InvalidEnvelope(_))));
    }

    #[test]
    fn encodes_request_line() {
        let req = Request {
            v: IPC_VERSION,
            id: 3,
            method: "system.status".into(),
            params: json!({"verbose": true}),
        };
        let line = encode_request_line(&req).expect("encode");
        assert!(line.ends_with('\n'));
        assert_eq!(line.matches('\n').count(), 1);
        let value: Value = serde_json::from_str(line.trim()).unwrap();
        assert_eq!(value["v"], 1);
        assert_eq!(value["id"], 3);
        assert_eq!(value["method"], "system.status");
        assert_eq!(value["params"]["verbose"], true);
    }
}