use super::*;
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncReadExt, AsyncWriteExt, BufReader};

pub(super) const BODY: usize = 1024 * 1024;
pub(super) const HEAD: usize = 16 * 1024;
pub(super) const RESPONSE: usize = 8192;

// Single request, no keep-alive, forwarding, compression or chunked framing.
fn length(header: &str, port: u16, thread: &str) -> Result<usize> {
    let mut lines = header.split("\r\n");
    if lines.next() != Some("POST /v1/responses HTTP/1.1") {
        return Err("provider-route");
    }
    let mut fields = std::collections::HashMap::new();
    for line in lines {
        let (key, value) = line.split_once(':').ok_or("provider-header")?;
        let key = key.to_ascii_lowercase();
        if !matches!(
            key.as_str(),
            "host"
                | "content-length"
                | "content-type"
                | "accept"
                | "accept-encoding"
                | "user-agent"
                | "originator"
                | "connection"
                | "session-id"
                | "thread-id"
                | "x-client-request-id"
                | "x-codex-beta-features"
                | "x-codex-installation-id"
                | "x-codex-turn-metadata"
                | "x-codex-window-id"
                | "x-responsesapi-include-timing-metrics"
                | "openai-beta"
        ) || !value.bytes().all(|b| matches!(b, 32..=126))
            || fields.insert(key, value.trim()).is_some()
        {
            return Err("provider-header");
        }
    }
    if fields.get("host").copied() != Some(format!("127.0.0.1:{port}").as_str())
        || fields.get("thread-id").copied() != Some(thread)
        || fields.get("content-type") != Some(&"application/json")
    {
        return Err("provider-header");
    }
    fields
        .get("content-length")
        .filter(|v| v.bytes().all(|b| b.is_ascii_digit()))
        .and_then(|v| v.parse().ok())
        .filter(|n| (1..=BODY).contains(n))
        .ok_or("provider-length")
}

pub(super) async fn read_request(
    input: impl AsyncRead + Unpin,
    port: u16,
    thread: &str,
) -> Result<Value> {
    let mut reader = BufReader::new(input);
    let mut header = Vec::new();
    while !header.ends_with(b"\r\n\r\n") {
        let remaining = HEAD - header.len();
        if (&mut reader)
            .take(remaining as u64)
            .read_until(b'\n', &mut header)
            .await
            .map_err(|_| "provider-read")?
            == 0
        {
            return Err("provider-header");
        }
    }
    let count = length(
        std::str::from_utf8(&header[..header.len() - 4]).map_err(|_| "provider-header")?,
        port,
        thread,
    )?;
    let mut data = vec![0; count];
    reader
        .read_exact(&mut data)
        .await
        .map_err(|_| "provider-read")?;
    if !reader.buffer().is_empty() {
        return Err("provider-extra-data");
    }
    parse_strict_json(&data, BODY).map_err(|_| "provider-json")
}

fn require_empty_tools(body: &Value) -> Result<()> {
    let tools = body
        .get("tools")
        .ok_or("provider-tools-missing")?
        .as_array()
        .ok_or("provider-tools-invalid")?;
    if tools.is_empty() {
        return Ok(());
    }

    // Only fixed categories reach the receipt. No tool definition is accepted.
    let goals = tools
        .iter()
        .filter(|tool| {
            tool["type"] == "function"
                && matches!(
                    tool["name"].as_str(),
                    Some("get_goal" | "create_goal" | "update_goal")
                )
        })
        .count();
    Err(match goals {
        0 => "provider-tools-nonempty",
        n if n == tools.len() => "provider-tools-goals",
        _ => "provider-tools-mixed-goals",
    })
}

pub(super) fn validate_body(body: &Value, instructions: &str) -> Result<()> {
    if body["model"] != Scope::Turn.model() {
        return Err("provider-model");
    }
    if body["stream"] != true {
        return Err("provider-stream");
    }
    require_empty_tools(body)?;
    if !body["previous_response_id"].is_null() {
        return Err("provider-previous-response");
    }
    if instructions.is_empty() {
        return Err("provider-instructions-empty");
    }
    let input = body["input"].as_array().ok_or("provider-input-invalid")?;
    if input.len() != 2 {
        return Err("provider-input-count");
    }
    let mut expected = json!([
        {"type":"message","role":"developer","content":[{"type":"input_text","text":instructions}]},
        {"type":"message","role":"user","content":[{"type":"input_text","text":PROMPT}]}
    ]);
    // Codex 0.173 assigns message IDs before serializing Responses input.
    // Copy only validated IDs into the otherwise closed expected messages.
    for index in 0..2 {
        if let Some(id) = input[index].get("id") {
            let text = id.as_str().ok_or("provider-input-id")?;
            if !valid_message_id(text, index == 1) || (index == 1 && id == &expected[0]["id"]) {
                return Err("provider-input-id");
            }
            expected[index]["id"] = id.clone();
        }
    }
    if input[0] != expected[0] {
        return Err("provider-input-developer");
    }
    if input[1] != expected[1] {
        return Err("provider-input-user");
    }
    Ok(())
}

fn valid_message_id(text: &str, user: bool) -> bool {
    let Some(message) = text.strip_prefix("msg_") else {
        return false;
    };
    let admitted = message.strip_prefix("input_");
    if admitted.is_some() && !user {
        return false;
    }
    let suffix = admitted.unwrap_or(message);
    let Ok(uuid) = uuid::Uuid::parse_str(suffix) else {
        return false;
    };
    uuid.get_variant() == uuid::Variant::RFC4122
        && (uuid.get_version_num() == 7 || (admitted.is_some() && uuid.get_version_num() == 4))
        && uuid.hyphenated().to_string() == suffix
}

pub(super) fn response() -> Vec<u8> {
    let events = [
        json!({"type":"response.created","response":{"id":"fixture-response"}}),
        json!({"type":"response.output_item.done","item":{"type":"message","role":"assistant","id":ITEM,"content":[{"type":"output_text","text":ANSWER}]}}),
        json!({"type":"response.completed","response":{"id":"fixture-response","usage":{"input_tokens":0,"input_tokens_details":null,"output_tokens":0,"output_tokens_details":null,"total_tokens":0}}}),
    ];
    let body: String = events
        .iter()
        .map(|event| format!("data: {event}\n\n"))
        .collect();
    format!("HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{body}",body.len()).into_bytes()
}

pub(super) async fn serve(
    mut stream: tokio::net::TcpStream,
    port: u16,
    thread: &str,
    instructions: &str,
    written: &std::cell::Cell<bool>,
) -> Result<()> {
    let body = read_request(&mut stream, port, thread).await?;
    validate_body(&body, instructions)?;
    let bytes = response();
    if bytes.len() > RESPONSE {
        return Err("provider-response-size");
    }
    stream
        .write_all(&bytes)
        .await
        .map_err(|_| "provider-write")?;
    written.set(true);
    stream.shutdown().await.map_err(|_| "provider-close")?;

    let mut byte = [0];
    match stream.read(&mut byte).await {
        Ok(0) => Ok(()),
        _ => Err("provider-extra-data"),
    }
}
