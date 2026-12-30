//! Chat model client. Knows the wire protocol, nothing about Tauri or the UI,
//! so the whole conversation loop can be tested against a fake model.

use std::sync::LazyLock;
use std::time::Duration;

use anyhow::{bail, Context, Result};
use async_trait::async_trait;
use futures::StreamExt;
use regex::Regex;
use reqwest::Client;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

/// One chat message in OpenAI wire format.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Message {
    pub role: String,
    pub content: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tool_calls: Vec<ToolCall>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_call_id: Option<String>,
}

impl Message {
    pub fn new(role: impl Into<String>, content: impl Into<String>) -> Self {
        Self { role: role.into(), content: content.into(), ..Default::default() }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ToolCall {
    pub id: String,
    #[serde(rename = "type", default = "function_type")]
    pub kind: String,
    pub function: FunctionCall,
}

fn function_type() -> String {
    "function".into()
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct FunctionCall {
    pub name: String,
    /// JSON text exactly as the model produced it. May be invalid: validate before use.
    pub arguments: String,
}

/// A function the model may call. `parameters` is a JSON Schema object.
#[derive(Debug, Clone)]
pub struct ToolSpec {
    pub name: &'static str,
    pub description: String,
    pub parameters: Value,
}

#[derive(Debug, Clone, Copy)]
pub struct GenParams {
    pub temperature: f32,
    pub top_p: f32,
}

impl Default for GenParams {
    fn default() -> Self {
        Self { temperature: 0.7, top_p: 0.95 }
    }
}

#[derive(Debug, Clone, Default)]
pub struct ChatRequest {
    pub messages: Vec<Message>,
    pub tools: Vec<ToolSpec>,
    pub params: GenParams,
    /// Let reasoning models think before answering (slower first word).
    pub thinking: bool,
    pub max_tokens: Option<u32>,
    /// Constrain the reply to this JSON Schema. Tools can then not be called. In patterns,
    /// llama.cpp supports `[0-9]` but silently ignores `\d`.
    pub json_schema: Option<Value>,
}

/// Incremental output while a reply is generated.
#[derive(Debug, Clone, PartialEq)]
pub enum Delta {
    Reasoning(String),
    Content(String),
}

#[derive(Debug, Clone, Default)]
pub struct Completion {
    pub content: String,
    pub reasoning: String,
    pub tool_calls: Vec<ToolCall>,
    pub finish_reason: Option<String>,
    pub prompt_tokens: u32,
    pub completion_tokens: u32,
    pub tokens_per_sec: f64,
}

#[async_trait]
pub trait ModelAdapter: Send + Sync {
    /// Run one model call, reporting output through `on_delta` as it arrives.
    /// Dropping the returned future aborts generation on the server.
    async fn chat(
        &self,
        req: ChatRequest,
        on_delta: &mut (dyn FnMut(Delta) + Send),
    ) -> Result<Completion>;
}

pub struct LlamaCppAdapter {
    client: Client,
    base_url: String,
}

impl LlamaCppAdapter {
    pub fn new(port: u16) -> Self {
        Self::with_base_url(format!("http://{}:{port}", crate::SIDECAR_HOST))
    }

    pub fn with_base_url(base_url: impl Into<String>) -> Self {
        let client = Client::builder()
            .connect_timeout(Duration::from_secs(5))
            // Per-read, not total: long replies are fine, a hung server is not.
            // Generous because a cold prompt on CPU can take minutes.
            .read_timeout(Duration::from_secs(300))
            .build()
            .expect("static HTTP client config is valid");
        Self { client, base_url: base_url.into() }
    }

    fn body(req: &ChatRequest) -> Value {
        let mut body = json!({
            "model": "llama-chat",
            "messages": req.messages,
            "stream": true,
            "stream_options": { "include_usage": true },
            "temperature": req.params.temperature,
            "top_p": req.params.top_p,
            "chat_template_kwargs": { "enable_thinking": req.thinking },
        });
        if !req.tools.is_empty() {
            body["tools"] = req.tools.iter().map(|t| json!({
                "type": "function",
                "function": { "name": t.name, "description": t.description, "parameters": t.parameters },
            })).collect();
        }
        if let Some(n) = req.max_tokens {
            body["max_tokens"] = json!(n);
        }
        if let Some(schema) = &req.json_schema {
            if !req.tools.is_empty() {
                // llama.cpp refuses a schema while tools may be called. They are still sent,
                // because they are part of the prompt and leaving them out would make the
                // server process the whole prompt again.
                body["tool_choice"] = json!("none");
            }
            body["response_format"] =
                json!({ "type": "json_schema", "json_schema": { "name": "reply", "schema": schema } });
        }
        body
    }

    /// The tokens with which this server's model begins to think. Asked each time, because
    /// another model can be behind the same address, and it takes about a millisecond.
    async fn thought_openers(&self) -> Vec<u64> {
        let token = |text: &'static str| async move {
            let ask = self
                .client
                .post(format!("{}/tokenize", self.base_url))
                .timeout(Duration::from_secs(2))
                .json(&json!({ "content": text, "parse_special": true }));
            let answer: Value = ask.send().await.ok()?.json().await.ok()?;
            // Several tokens mean that it is ordinary text to this model.
            match answer["tokens"].as_array()?.as_slice() {
                [only] => only.as_u64(),
                _ => None,
            }
        };
        futures::future::join_all(THOUGHT_OPENERS.map(token)).await.into_iter().flatten().collect()
    }
}

/// What opens a thought in Gemma 4 and in Qwen. With thinking off, the prompt for an answer to the
/// user ends in an empty thought. Gemma then often opens another one, and another, for thousands of tokens that nobody
/// sees. Without these tokens it also calls the tool for a reminder far more often (16 of 16
/// tries instead of 7).
const THOUGHT_OPENERS: [&str; 2] = ["<|channel>", "<think>"];
/// Of 36 tries at requests that had failed, 33 called the right tool with this. Without it 11 did and
/// 13 never ended, and with the token forbidden 20 did and 7 wrote nothing or nonsense.
const AFTER_TOOL_BIAS: f64 = -6.0;

#[async_trait]
impl ModelAdapter for LlamaCppAdapter {
    async fn chat(
        &self,
        req: ChatRequest,
        on_delta: &mut (dyn FnMut(Delta) + Send),
    ) -> Result<Completion> {
        let mut body = Self::body(&req);
        if !req.thinking {
            // After a tool result the prompt ends without a thought, and the model opens the empty
            // one itself. There it must be able to, or it writes nonsense, but not again and again.
            let after_tool = req.messages.last().is_some_and(|m| m.role == "tool");
            let bias = if after_tool { json!(AFTER_TOOL_BIAS) } else { json!(false) };
            let openers = self.thought_openers().await;
            if !openers.is_empty() {
                body["logit_bias"] = openers.into_iter().map(|id| json!([id, bias])).collect();
            }
        }
        let resp = self
            .client
            .post(format!("{}/v1/chat/completions", self.base_url))
            .json(&body)
            .send()
            .await
            .context("chat model is not reachable")?;
        let status = resp.status();
        if !status.is_success() {
            let body = resp.text().await.unwrap_or_default();
            bail!("chat model returned {status}: {}", server_message(&body));
        }

        let mut stream = resp.bytes_stream();
        let mut lines = SseLines::default();
        let mut out = Completion::default();
        while let Some(chunk) = stream.next().await {
            for data in lines.push(&chunk.context("chat stream interrupted")?) {
                if data == "[DONE]" {
                    return Ok(with_written_calls(out, &req.tools));
                }
                apply_event(&data, &mut out, on_delta)?;
            }
        }
        // A server that dies mid-reply closes the socket without a finish reason.
        if out.finish_reason.is_none() {
            bail!("chat model stopped before finishing its reply");
        }
        Ok(with_written_calls(out, &req.tools))
    }
}

/// Gemma sometimes leaves out the token that begins a tool call. The server then takes the rest for
/// text: `call:read_page{about:<|"|>deposit<|"|>,url:<|"|>https://...<|"|>}`. Such calls are taken
/// out of the text and count as calls.
fn with_written_calls(mut out: Completion, tools: &[ToolSpec]) -> Completion {
    static KEY: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"([\{,]\s*)([A-Za-z_]\w*)\s*:").expect("static regex"));
    let starts: Vec<(usize, usize, String)> = WRITTEN_CALL
        .captures_iter(&out.content)
        .map(|c| (c.get(0).expect("the match").start(), c.get(1).expect("the name").end(), c[1].to_string()))
        .collect();
    let Some(&(first, ..)) = starts.first() else { return out };
    if !out.tool_calls.is_empty() {
        out.content.truncate(first);
        return out;
    }
    for (_, end, name) in &starts {
        // Every second piece is a string.
        let args: String = out.content[*end..]
            .split("<|\"|>")
            .enumerate()
            .map(|(i, piece)| if i % 2 == 1 { json!(piece).to_string() } else { KEY.replace_all(piece, "$1\"$2\":").into_owned() })
            .collect();
        let object = serde_json::Deserializer::from_str(&args).into_iter::<Value>().next().and_then(|v| v.ok());
        if let Some(object) = object.filter(|_| tools.iter().any(|t| t.name == name)) {
            let function = FunctionCall { name: name.clone(), arguments: object.to_string() };
            out.tool_calls.push(ToolCall { kind: function_type(), function, ..Default::default() });
        }
    }
    out.content.truncate(first);
    out
}

/// The text of a tool call that the server did not recognise.
pub static WRITTEN_CALL: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\bcall:([a-z_]+)\{").expect("static regex"));

/// Splits an SSE byte stream into `data:` payloads. Buffers bytes, not text, so a
/// multi-byte character split across network chunks survives.
#[derive(Default)]
struct SseLines {
    buf: Vec<u8>,
}

impl SseLines {
    fn push(&mut self, chunk: &[u8]) -> Vec<String> {
        self.buf.extend_from_slice(chunk);
        let mut out = Vec::new();
        while let Some(nl) = self.buf.iter().position(|b| *b == b'\n') {
            let line: Vec<u8> = self.buf.drain(..=nl).collect();
            if let Some(data) = String::from_utf8_lossy(&line).trim().strip_prefix("data:") {
                out.push(data.trim().to_string());
            }
        }
        out
    }
}

fn apply_event(
    data: &str,
    out: &mut Completion,
    on_delta: &mut (dyn FnMut(Delta) + Send),
) -> Result<()> {
    let ev: Value = serde_json::from_str(data).context("malformed event from chat model")?;
    if let Some(err) = ev.get("error") {
        bail!("chat model error: {}", err["message"].as_str().unwrap_or("unknown"));
    }
    if let Some(n) = ev["usage"]["prompt_tokens"].as_u64() {
        out.prompt_tokens = n as u32;
    }
    if let Some(n) = ev["usage"]["completion_tokens"].as_u64() {
        out.completion_tokens = n as u32;
    }
    if let Some(tps) = ev["timings"]["predicted_per_second"].as_f64() {
        out.tokens_per_sec = tps;
    }
    let choice = &ev["choices"][0];
    if let Some(reason) = choice["finish_reason"].as_str() {
        out.finish_reason = Some(reason.to_string());
    }
    let delta = &choice["delta"];
    if let Some(text) = delta["reasoning_content"].as_str().filter(|t| !t.is_empty()) {
        out.reasoning.push_str(text);
        on_delta(Delta::Reasoning(text.to_string()));
    }
    if let Some(text) = delta["content"].as_str().filter(|t| !t.is_empty()) {
        out.content.push_str(text);
        on_delta(Delta::Content(text.to_string()));
    }
    for part in delta["tool_calls"].as_array().into_iter().flatten() {
        // Fragments of one call share an index; a bogus index must not allocate wildly.
        let idx = part["index"].as_u64().unwrap_or(0) as usize;
        if idx >= 32 {
            bail!("chat model requested too many tool calls");
        }
        while out.tool_calls.len() <= idx {
            out.tool_calls.push(ToolCall { kind: function_type(), ..Default::default() });
        }
        let call = &mut out.tool_calls[idx];
        if let Some(id) = part["id"].as_str() {
            call.id = id.to_string();
        }
        if let Some(name) = part["function"]["name"].as_str() {
            call.function.name.push_str(name);
        }
        if let Some(args) = part["function"]["arguments"].as_str() {
            call.function.arguments.push_str(args);
        }
    }
    Ok(())
}

fn server_message(body: &str) -> String {
    serde_json::from_str::<Value>(body)
        .ok()
        .and_then(|v| v["error"]["message"].as_str().map(str::to_string))
        .unwrap_or_else(|| body.chars().take(200).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tool_call_written_as_text_is_understood() {
        let tools = [ToolSpec { name: "read_page", description: String::new(), parameters: json!({}) }];
        let read = |content: &str| with_written_calls(Completion { content: content.into(), ..Default::default() }, &tools);
        let out = read("Let me look. call:read_page{about:<|\"|>deposit: a \"sum\", in {crowns}<|\"|>,part:2,url:<|\"|>https://a.example/x?b=c<|\"|>}<tool_call|>");
        assert_eq!(out.content, "Let me look. ");
        let args: Value = serde_json::from_str(&out.tool_calls[0].function.arguments).unwrap();
        assert_eq!(args, json!({"about": "deposit: a \"sum\", in {crowns}", "part": 2, "url": "https://a.example/x?b=c"}));
        // Not one that does not exist, and nothing that is cut off.
        for (text, shown) in [("call:format_disk{now:true}", ""), ("call:read_page{url:<|\"|>htt", ""), ("I will call: you", "I will call: you")] {
            let out = read(text);
            assert!(out.tool_calls.is_empty() && out.content == shown, "{text}: {out:?}");
        }
    }

    fn run(events: &[&str]) -> (Completion, Vec<Delta>) {
        let mut out = Completion::default();
        let mut seen = Vec::new();
        for e in events {
            apply_event(e, &mut out, &mut |d| seen.push(d)).unwrap();
        }
        (out, seen)
    }

    #[tokio::test]
    async fn a_second_thought_is_forbidden_when_thinking_is_off_and_made_unlikely_after_a_tool() {
        use crate::orchestrator::testing::{serve, Response};
        let bodies = std::sync::Arc::new(std::sync::Mutex::new(Vec::<Value>::new()));
        let seen = bodies.clone();
        let server = serve(move |path, body| {
            let body: Value = serde_json::from_str(&body).unwrap();
            let response = if path == "/tokenize" {
                Response::json(200, json!({ "tokens": if body["content"] == "<|channel>" { vec![100] } else { vec![5, 6, 7] } }))
            } else {
                seen.lock().unwrap().push(body);
                let text = "data: {\"choices\":[{\"delta\":{\"content\":\"Hi\"},\"finish_reason\":\"stop\"}]}\n\ndata: [DONE]\n\n";
                Response { status: 200, content_type: "text/event-stream", chunks: vec![(Duration::ZERO, text.into())] }
            };
            std::future::ready(response)
        });
        let model = LlamaCppAdapter::new(server.await.unwrap().port);
        for (thinking, last) in [(false, "user"), (true, "user"), (false, "tool")] {
            let request = ChatRequest { thinking, messages: vec![Message::new(last, "x")], ..Default::default() };
            assert_eq!(model.chat(request, &mut |_| {}).await.unwrap().content, "Hi");
        }
        let bodies = bodies.lock().unwrap();
        assert_eq!(bodies[0]["logit_bias"], json!([[100, false]]));
        assert!(bodies[1].get("logit_bias").is_none());
        assert_eq!(bodies[2]["logit_bias"], json!([[100, AFTER_TOOL_BIAS]]));
    }

    #[test]
    fn multibyte_text_split_across_chunks_is_not_corrupted() {
        let line = "data: {\"x\":\"mâine 🍕\"}\n".as_bytes();
        for cut in 0..line.len() {
            let mut s = SseLines::default();
            let mut got = s.push(&line[..cut]);
            got.extend(s.push(&line[cut..]));
            assert_eq!(got, ["{\"x\":\"mâine 🍕\"}"], "cut at {cut}");
        }
    }

    #[test]
    fn reasoning_is_kept_apart_from_the_reply() {
        let (out, seen) = run(&[
            r#"{"choices":[{"delta":{"reasoning_content":"hmm"}}]}"#,
            r#"{"choices":[{"delta":{"content":"Hi"},"finish_reason":"stop"}]}"#,
        ]);
        assert_eq!((out.reasoning.as_str(), out.content.as_str()), ("hmm", "Hi"));
        assert_eq!(seen, [Delta::Reasoning("hmm".into()), Delta::Content("Hi".into())]);
    }

    #[test]
    fn tool_call_fragments_are_joined() {
        let (out, _) = run(&[
            r#"{"choices":[{"delta":{"tool_calls":[{"index":0,"id":"a","function":{"name":"f","arguments":"{\"x\""}}]}}]}"#,
            r#"{"choices":[{"delta":{"tool_calls":[{"index":0,"function":{"arguments":":1}"}}]}}]}"#,
        ]);
        assert_eq!(out.tool_calls.len(), 1);
        assert_eq!(out.tool_calls[0].function.arguments, r#"{"x":1}"#);
    }

    #[test]
    fn server_errors_in_the_stream_are_reported() {
        let mut out = Completion::default();
        let err = apply_event(r#"{"error":{"message":"context full"}}"#, &mut out, &mut |_| {}).unwrap_err();
        assert!(err.to_string().contains("context full"));
    }
}
