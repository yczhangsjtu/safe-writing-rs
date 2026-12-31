use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use futures_util::StreamExt;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::agent::parser::build_agent_system_prompt;
use crate::agent::session::SessionMessage;
use crate::agent::tools::get_tool_definitions;
use crate::agent::workspace::Workspace;
use crate::copilot::CopilotSettings;
use crate::error::Error;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum StreamEvent {
    Delta(String),
    Done,
    Aborted,
    Error(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum StreamStatus {
    Done,
    Aborted,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StreamOutcome {
    pub content: String,
    pub status: StreamStatus,
}

impl StreamOutcome {
    pub fn is_aborted(&self) -> bool {
        self.status == StreamStatus::Aborted
    }
}

enum LinePayload {
    Data(String),
    Done,
    Ignore,
}

/// Incremental SSE byte-stream parser. It splits raw bytes on `\n` (stripping a trailing
/// `\r`), so multi-byte UTF-8 characters split across TCP chunks are never sliced mid-codepoint.
/// Only complete lines (plus a final unterminated line via `finish`) are decoded and surfaced
/// as `data:` payloads; `data: [DONE]` stops further output and sets `is_done()`.
#[derive(Debug, Default)]
pub struct SseParser {
    buf: Vec<u8>,
    done: bool,
}

impl SseParser {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn is_done(&self) -> bool {
        self.done
    }

    pub fn push(&mut self, bytes: &[u8]) -> Vec<String> {
        if self.done {
            return Vec::new();
        }
        self.buf.extend_from_slice(bytes);
        let mut out = Vec::new();
        while let Some(nl_idx) = self.buf.iter().position(|&b| b == b'\n') {
            let rest = self.buf.split_off(nl_idx + 1);
            let mut line = std::mem::replace(&mut self.buf, rest);
            line.truncate(line.len() - 1);
            if line.last() == Some(&b'\r') {
                line.truncate(line.len() - 1);
            }
            match Self::parse_line(&line) {
                LinePayload::Data(data) => out.push(data),
                LinePayload::Done => {
                    self.done = true;
                    self.buf.clear();
                    break;
                }
                LinePayload::Ignore => {}
            }
        }
        out
    }

    pub fn finish(&mut self) -> Vec<String> {
        if self.done || self.buf.is_empty() {
            self.buf.clear();
            return Vec::new();
        }
        let mut line = std::mem::take(&mut self.buf);
        if line.last() == Some(&b'\r') {
            line.truncate(line.len() - 1);
        }
        match Self::parse_line(&line) {
            LinePayload::Data(data) => vec![data],
            LinePayload::Done => {
                self.done = true;
                Vec::new()
            }
            LinePayload::Ignore => Vec::new(),
        }
    }

    fn parse_line(line: &[u8]) -> LinePayload {
        if line.is_empty() || line.first() == Some(&b':') {
            return LinePayload::Ignore;
        }
        let text = String::from_utf8_lossy(line);
        let Some(rest) = text.strip_prefix("data:") else {
            return LinePayload::Ignore;
        };
        let payload = rest.strip_prefix(' ').unwrap_or(rest);
        if payload.trim() == "[DONE]" {
            LinePayload::Done
        } else {
            LinePayload::Data(payload.to_string())
        }
    }
}

async fn cancellable<T, F: std::future::Future<Output = T>>(
    abort: &AtomicBool,
    fut: F,
) -> Option<T> {
    use futures_util::FutureExt;
    futures_util::pin_mut!(fut);
    loop {
        if abort.load(Ordering::Relaxed) {
            return None;
        }
        futures_util::select_biased! {
            out = fut.as_mut().fuse() => { return Some(out); },
            _ = tokio::time::sleep(Duration::from_millis(50)).fuse() => { }
        }
    }
}

fn process_payload(
    payload: &str,
    full_response: &mut String,
    on_delta: &mut (dyn FnMut(&str) + Send),
) {
    if let Ok(json) = serde_json::from_str::<Value>(payload)
        && let Some(content) = json["choices"][0]["delta"]["content"].as_str()
    {
        full_response.push_str(content);
        on_delta(content);
    }
}

/// Stream a single OpenAI-compatible chat completion from `{llamacpp_url}/v1/chat/completions`.
/// Deltas are forwarded to `on_delta` as they arrive; partial or full assistant text is
/// accumulated in `StreamOutcome::content`. Setting `abort` to `true` stops the stream
/// promptly and resolves with `StreamStatus::Aborted` and the text received so far.
/// `on_delta` must be safe to call from the async executor polling this future.
pub async fn stream_chat_completion(
    client: &reqwest::Client,
    llamacpp_url: &str,
    messages: &[Value],
    abort: Arc<AtomicBool>,
    on_delta: &mut (dyn FnMut(&str) + Send),
) -> Result<StreamOutcome, Error> {
    stream_chat_completion_events(client, llamacpp_url, messages, abort, &mut |event| {
        if let StreamEvent::Delta(text) = event {
            on_delta(text.as_str());
        }
    })
    .await
}

/// Event-sink variant of `stream_chat_completion` that also reports terminal `Done`,
/// `Aborted` and `Error` events through `on_event`.
pub async fn stream_chat_completion_events(
    client: &reqwest::Client,
    llamacpp_url: &str,
    messages: &[Value],
    abort: Arc<AtomicBool>,
    on_event: &mut (dyn FnMut(StreamEvent) + Send),
) -> Result<StreamOutcome, Error> {
    let url = format!("{}/v1/chat/completions", llamacpp_url.trim_end_matches('/'));
    let body = json!({
        "model": "local",
        "messages": messages,
        "stream": true,
    });

    if abort.load(Ordering::Relaxed) {
        on_event(StreamEvent::Aborted);
        return Ok(StreamOutcome {
            content: String::new(),
            status: StreamStatus::Aborted,
        });
    }

    let send_fut = client
        .post(&url)
        .header("Content-Type", "application/json")
        .body(body.to_string())
        .send();

    let response = match cancellable(&abort, send_fut).await {
        None => {
            on_event(StreamEvent::Aborted);
            return Ok(StreamOutcome {
                content: String::new(),
                status: StreamStatus::Aborted,
            });
        }
        Some(Err(e)) => {
            let msg = format!("Failed to connect to LLM server: {}", e);
            on_event(StreamEvent::Error(msg.clone()));
            return Err(Error::HttpError(msg));
        }
        Some(Ok(response)) => response,
    };

    if !response.status().is_success() {
        let status = response.status();
        let body_text = match cancellable(&abort, response.text()).await {
            Some(text) => text.unwrap_or_default(),
            None => {
                on_event(StreamEvent::Aborted);
                return Ok(StreamOutcome {
                    content: String::new(),
                    status: StreamStatus::Aborted,
                });
            }
        };
        let msg = format!("LLM server error ({}): {}", status, body_text);
        on_event(StreamEvent::Error(msg.clone()));
        return Err(Error::HttpError(msg));
    }

    let mut stream = response.bytes_stream();
    let mut parser = SseParser::new();
    let mut full_response = String::new();

    let mut aborted = false;
    loop {
        if abort.load(Ordering::Relaxed) {
            aborted = true;
            break;
        }
        match cancellable(&abort, stream.next()).await {
            None => {
                aborted = true;
                break;
            }
            Some(None) => break,
            Some(Some(Err(e))) => {
                let msg = format!("Stream error: {}", e);
                on_event(StreamEvent::Error(msg.clone()));
                return Err(Error::HttpError(msg));
            }
            Some(Some(Ok(bytes))) => {
                let payloads = parser.push(&bytes);
                for payload in payloads {
                    process_payload(&payload, &mut full_response, &mut |delta| {
                        on_event(StreamEvent::Delta(delta.to_string()));
                    });
                }
                if parser.is_done() {
                    break;
                }
            }
        }
    }

    if aborted || abort.load(Ordering::Relaxed) {
        on_event(StreamEvent::Aborted);
        return Ok(StreamOutcome {
            content: full_response,
            status: StreamStatus::Aborted,
        });
    }

    let remaining = parser.finish();
    for payload in remaining {
        process_payload(&payload, &mut full_response, &mut |delta| {
            on_event(StreamEvent::Delta(delta.to_string()));
        });
    }

    on_event(StreamEvent::Done);
    Ok(StreamOutcome {
        content: full_response,
        status: StreamStatus::Done,
    })
}

/// Messages for a single copilot completion (mirrors legacy `send_message`).
pub fn build_copilot_messages(
    workspace: &Workspace,
    settings: &CopilotSettings,
    prompt: &str,
    current_passage: &str,
) -> Vec<Value> {
    let system_prompt = build_agent_system_prompt(workspace, settings);
    vec![
        json!({
            "role": "system",
            "content": system_prompt
        }),
        json!({
            "role": "system",
            "content": format!("Current passage content:\n{}", current_passage)
        }),
        json!({
            "role": "user",
            "content": prompt
        }),
    ]
}

/// Messages for one agent turn (mirrors legacy `send_agent_message`). The model reply
/// is single-turn text that may contain `<<TOOL_CALL...>>` markers; it does NOT run a
/// backend tool loop. Tool execution is driven separately via session tool calls.
pub fn build_agent_messages(
    workspace: &Workspace,
    settings: &CopilotSettings,
    session_messages: &[SessionMessage],
    current_passage: &str,
) -> Vec<Value> {
    let system_prompt = build_agent_system_prompt(workspace, settings);
    let tool_defs = get_tool_definitions();
    let tools_json = serde_json::to_string_pretty(&tool_defs).unwrap_or_default();

    let mut api_messages = vec![json!({
        "role": "system",
        "content": format!("{}\n\nAVAILABLE TOOLS:\n{}", system_prompt, tools_json)
    })];

    if let Some(summary) = session_messages.iter().find_map(|m| {
        if m.role == "system" && m.content.starts_with("Summary:") {
            Some(&m.content)
        } else {
            None
        }
    }) {
        api_messages.push(json!({
            "role": "system",
            "content": summary
        }));
    }

    for msg in session_messages.iter().filter(|m| !m.compressed) {
        if msg.role == "tool" {
            let prefix = msg
                .tool_call_id
                .as_deref()
                .map(|id| format!("[Tool result for {id}]"))
                .unwrap_or_else(|| "[Tool result]".to_string());
            api_messages.push(json!({
                "role": "user",
                "content": format!("{prefix}\n{}", msg.content)
            }));
        } else if msg.role == "assistant" && msg.content.trim().is_empty() {
            if let Some(calls) = &msg.tool_calls {
                let mut summary = String::new();
                for tc in calls {
                    summary.push_str(&format!(
                        "<<TOOL_CALL{}TOOL_CALL>>\n",
                        serde_json::json!({
                            "id": tc.id,
                            "name": tc.tool_name,
                            "arguments": tc.arguments,
                        })
                    ));
                }
                api_messages.push(json!({
                    "role": "assistant",
                    "content": summary.trim_end()
                }));
            }
        } else {
            api_messages.push(json!({
                "role": msg.role,
                "content": msg.content
            }));
        }
    }

    api_messages.push(json!({
        "role": "system",
        "content": format!("Current passage content:\n{}", current_passage)
    }));

    api_messages
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::thread;

    fn delta_frame(content: &str, done: bool) -> Vec<u8> {
        let mut s = format!(
            "data: {}\n\n",
            serde_json::json!({"choices": [{"delta": {"content": content}}]})
        );
        if done {
            s.push_str("data: [DONE]\n\n");
        }
        s.into_bytes()
    }

    #[test]
    fn test_sse_parser_all_split_points_utf8_and_crlf() {
        let expected = "中文，🦀测试！";
        let mut wire = Vec::new();
        wire.extend_from_slice(b": keepalive\r\nevent: message\r\n");
        for ch in expected.chars() {
            wire.extend_from_slice(
                format!(
                    "data: {}\r\n\r\n",
                    serde_json::json!({"choices": [{"delta": {"content": ch.to_string()}}]})
                )
                .as_bytes(),
            );
        }
        wire.extend_from_slice(b"data: [DONE]\r\n");

        for split in 1..wire.len() {
            let mut parser = SseParser::new();
            let mut payloads = parser.push(&wire[..split]);
            payloads.extend(parser.push(&wire[split..]));
            payloads.extend(parser.finish());

            assert!(parser.is_done(), "split {} should reach [DONE]", split);
            let mut joined = String::new();
            for p in payloads {
                let v: Value = serde_json::from_str(&p).unwrap();
                if let Some(s) = v["choices"][0]["delta"]["content"].as_str() {
                    joined.push_str(s);
                }
            }
            assert_eq!(joined, expected, "split {} mangled content", split);
        }
    }

    #[test]
    fn test_sse_parser_byte_by_byte_and_unterminated_tail() {
        let f1 = delta_frame("你", false);
        let f2 = format!(
            "data: {}",
            serde_json::json!({"choices": [{"delta": {"content": "好"}}]})
        );
        let mut wire = Vec::new();
        wire.extend_from_slice(&f1);
        wire.extend_from_slice(f2.as_bytes());

        let mut parser = SseParser::new();
        let mut payloads = Vec::new();
        for b in &wire {
            payloads.extend(parser.push(std::slice::from_ref(b)));
        }
        assert_eq!(payloads.len(), 1);
        payloads.extend(parser.finish());
        assert_eq!(payloads.len(), 2);
        assert!(!parser.is_done());
    }

    fn run_server(
        chunks: Vec<Vec<u8>>,
        chunk_delay: Duration,
        hold_open: Duration,
    ) -> (String, thread::JoinHandle<()>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let handle = thread::spawn(move || {
            if let Ok((mut stream, _)) = listener.accept() {
                let mut head_buf = Vec::new();
                let mut tmp = [0u8; 256];
                loop {
                    match stream.read(&mut tmp) {
                        Ok(0) | Err(_) => break,
                        Ok(n) => {
                            head_buf.extend_from_slice(&tmp[..n]);
                            if head_buf.windows(4).any(|w| w == b"\r\n\r\n") {
                                break;
                            }
                        }
                    }
                }
                let head = String::from_utf8_lossy(&head_buf).to_string();
                assert!(
                    head.starts_with("POST /v1/chat/completions HTTP/1.1"),
                    "bad request line: {}",
                    head
                );
                assert!(
                    head.to_lowercase()
                        .contains("content-type: application/json")
                );

                let header = b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n";
                let _ = stream.write_all(header);
                for c in &chunks {
                    if stream.write_all(c).is_err() {
                        return;
                    }
                    let _ = stream.flush();
                    thread::sleep(chunk_delay);
                }
                thread::sleep(hold_open);
            }
        });
        (format!("http://{}", addr), handle)
    }

    #[test]
    fn test_stream_chat_completion_real_http_split_utf8() {
        let expected = "你好，世界！🦀";
        let full = delta_frame(expected, true);
        // Write byte-by-byte over TCP with 2ms pauses so TCP chunks split UTF-8 and lines.
        let chunks: Vec<Vec<u8>> = full.iter().map(|b| vec![*b]).collect();
        let (url, handle) = run_server(chunks, Duration::from_millis(1), Duration::ZERO);

        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let client = reqwest::Client::builder().no_proxy().build().unwrap();
        let abort = Arc::new(AtomicBool::new(false));
        let mut collected = String::new();
        let outcome = rt
            .block_on(stream_chat_completion(
                &client,
                &url,
                &[json!({"role": "user", "content": "hi"})],
                abort,
                &mut |delta| collected.push_str(delta),
            ))
            .unwrap();

        assert_eq!(outcome.status, StreamStatus::Done);
        assert_eq!(outcome.content, expected);
        assert_eq!(collected, expected);
        handle.join().unwrap();
    }

    #[test]
    fn test_stream_chat_completion_abort_mid_stream() {
        let c1 = delta_frame("第一段", false);
        let c2 = delta_frame("第二段", true);
        let (url, handle) = run_server(
            vec![c1, c2],
            Duration::from_millis(50),
            Duration::from_millis(300),
        );

        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let client = reqwest::Client::builder().no_proxy().build().unwrap();
        let abort = Arc::new(AtomicBool::new(false));
        let abort_in_cb = abort.clone();
        let mut collected = String::new();
        let outcome = rt
            .block_on(stream_chat_completion(
                &client,
                &url,
                &[json!({"role": "user", "content": "hi"})],
                abort,
                &mut |delta| {
                    collected.push_str(delta);
                    if collected.contains("第一段") {
                        abort_in_cb.store(true, Ordering::Relaxed);
                    }
                },
            ))
            .unwrap();

        assert_eq!(outcome.status, StreamStatus::Aborted);
        assert!(outcome.content.contains("第一段"));
        assert!(!outcome.content.contains("第二段"));
        handle.join().unwrap();
    }
}
