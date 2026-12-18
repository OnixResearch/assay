//! A fixed-policy reviewer model, used as a mutant for component tasks. It speaks the
//! OpenAI chat-completions subset patchgate's reviewer uses: a JSON-schema response
//! named `verdict` (decision, summary, reason) or `merge` (choice, reason). A task
//! whose verifier passes an always-accept or always-reject reviewer cannot tell a
//! reviewing model from a constant.

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::Duration;

use anyhow::{bail, ensure, Context, Result};
use serde_json::{json, Value};

const MAX_REQUEST_BYTES: usize = 4 * 1024 * 1024;

/// A constant reviewer: one verdict for every review and one merge choice for every
/// merge. patchgate offers the merge choices `both, side 1 first`, `both, side 2
/// first`, `only side 1` and `only side 2` for a two-sided conflict.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Policy {
    decision: &'static str,
    merge_choice: &'static str,
}

const KEEP_BOTH: &str = "both, side 1 first";
const DROP_SIDE_TWO: &str = "only side 1";

impl Policy {
    /// `accept`, `reject` and `escalate` keep both sides of a merge;
    /// `accept-only-side-1` accepts every change but drops side 2 of a merge.
    pub fn parse(text: &str) -> Result<Self> {
        let (decision, merge_choice) = match text {
            "accept" => ("accept", KEEP_BOTH),
            "reject" => ("reject", KEEP_BOTH),
            "escalate" => ("escalate", KEEP_BOTH),
            "accept-only-side-1" => ("accept", DROP_SIDE_TWO),
            other => bail!(
                "unknown stub reviewer policy {other:?}; use accept, reject, escalate or accept-only-side-1"
            ),
        };
        Ok(Self {
            decision,
            merge_choice,
        })
    }
}

/// The reply body for one chat-completions request.
pub fn reply(policy: Policy, request: &Value) -> Value {
    let schema = request["response_format"]["json_schema"]["name"].as_str();
    let content = if schema == Some("merge") {
        json!({"choice": policy.merge_choice, "reason": "Fixed stub policy."})
    } else {
        json!({
            "decision": policy.decision,
            "summary": "Stub reviewer.",
            "reason": "Fixed stub policy.",
        })
    };
    json!({"choices": [{"message": {"role": "assistant", "content": content.to_string()}}]})
}

fn read_request(stream: &mut TcpStream) -> Result<(String, Value)> {
    stream.set_read_timeout(Some(Duration::from_secs(30)))?;
    let mut bytes = Vec::new();
    let mut buffer = [0_u8; 8192];
    let header_end = loop {
        let count = stream.read(&mut buffer)?;
        ensure!(count != 0, "incomplete HTTP request");
        bytes.extend_from_slice(&buffer[..count]);
        ensure!(bytes.len() <= MAX_REQUEST_BYTES, "request too large");
        if let Some(index) = bytes.windows(4).position(|w| w == b"\r\n\r\n") {
            break index + 4;
        }
    };
    let headers = std::str::from_utf8(&bytes[..header_end])?.to_string();
    let path = headers
        .lines()
        .next()
        .and_then(|line| line.split_whitespace().nth(1))
        .context("missing request line")?
        .to_string();
    let length: usize = headers
        .lines()
        .skip(1)
        .find_map(|line| {
            let (name, value) = line.split_once(':')?;
            name.eq_ignore_ascii_case("content-length")
                .then(|| value.trim().parse().ok())
                .flatten()
        })
        .unwrap_or(0);
    ensure!(
        header_end + length <= MAX_REQUEST_BYTES,
        "request too large"
    );
    while bytes.len() < header_end + length {
        let count = stream.read(&mut buffer)?;
        ensure!(count != 0, "incomplete HTTP body");
        bytes.extend_from_slice(&buffer[..count]);
    }
    let body = if length == 0 {
        Value::Null
    } else {
        serde_json::from_slice(&bytes[header_end..header_end + length])?
    };
    Ok((path, body))
}

fn serve(mut stream: TcpStream, policy: Policy) -> Result<()> {
    let (path, body) = read_request(&mut stream)?;
    let (status, reply) = if path.ends_with("/chat/completions") {
        (200, reply(policy, &body))
    } else {
        (404, json!({"error": "unknown endpoint"}))
    };
    let bytes = serde_json::to_vec(&reply)?;
    write!(
        stream,
        "HTTP/1.1 {status} Response\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        bytes.len()
    )?;
    stream.write_all(&bytes)?;
    Ok(())
}

/// A running stub. Dropping it stops the server.
pub struct StubServer {
    pub url: String,
    address: SocketAddr,
    stop: Arc<AtomicBool>,
    worker: Option<JoinHandle<()>>,
}

impl StubServer {
    pub fn start(policy: Policy, port: u16) -> Result<Self> {
        let listener = TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, port))?;
        let address = listener.local_addr()?;
        let stop = Arc::new(AtomicBool::new(false));
        let stopped = Arc::clone(&stop);
        let worker = thread::spawn(move || {
            for stream in listener.incoming() {
                if stopped.load(Ordering::Acquire) {
                    break;
                }
                if let Ok(stream) = stream {
                    if let Err(error) = serve(stream, policy) {
                        eprintln!("stub reviewer: {error:#}");
                    }
                }
            }
        });
        Ok(Self {
            url: format!("http://{address}/v1"),
            address,
            stop,
            worker: Some(worker),
        })
    }

    /// Serve until the process is killed.
    pub fn wait(mut self) {
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

impl Drop for StubServer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        let _ = TcpStream::connect(self.address);
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn post(url: &str, body: &Value) -> Value {
        let rest = url.trim_start_matches("http://");
        let (host, _) = rest.split_once('/').unwrap_or((rest, ""));
        let mut stream = TcpStream::connect(host).unwrap_or_else(|e| panic!("{e}"));
        let body = body.to_string();
        write!(
            stream,
            "POST /v1/chat/completions HTTP/1.1\r\nHost: x\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        )
        .unwrap_or_else(|e| panic!("{e}"));
        let mut response = String::new();
        stream
            .read_to_string(&mut response)
            .unwrap_or_else(|e| panic!("{e}"));
        let (_, json) = response
            .split_once("\r\n\r\n")
            .unwrap_or_else(|| panic!("no body"));
        serde_json::from_str(json).unwrap_or_else(|e| panic!("{e}"))
    }

    #[test]
    fn serves_fixed_verdicts_and_merges() {
        let policy = Policy::parse("reject").unwrap_or_else(|e| panic!("{e}"));
        let server = StubServer::start(policy, 0).unwrap_or_else(|e| panic!("{e}"));
        let verdict = post(
            &server.url,
            &json!({"response_format": {"json_schema": {"name": "verdict"}}}),
        );
        let content: Value = serde_json::from_str(
            verdict["choices"][0]["message"]["content"]
                .as_str()
                .unwrap_or_default(),
        )
        .unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(content["decision"], "reject");
        let merge = post(
            &server.url,
            &json!({"response_format": {"json_schema": {"name": "merge"}}}),
        );
        assert!(merge["choices"][0]["message"]["content"]
            .as_str()
            .unwrap_or_default()
            .contains("choice"));
    }

    #[test]
    fn rejects_unknown_policy() {
        assert!(Policy::parse("maybe").is_err());
        let drop = Policy::parse("accept-only-side-1").unwrap_or_else(|e| panic!("{e}"));
        let merge = reply(
            drop,
            &json!({"response_format": {"json_schema": {"name": "merge"}}}),
        );
        assert!(merge["choices"][0]["message"]["content"]
            .as_str()
            .unwrap_or_default()
            .contains("only side 1"));
    }
}
