use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::{Context, Result, anyhow};
use futures_util::{SinkExt, StreamExt};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use serde_json::value::RawValue;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::sync::{mpsc, oneshot};
use tokio::task::JoinHandle;
use tokio_tungstenite::connect_async;
use tokio_tungstenite::tungstenite::Message;
use tracing::{debug, trace, warn};

const CDP_HTTP_TIMEOUT: Duration = Duration::from_millis(1500);
const CDP_HTTP_MAX_BYTES: usize = 256 * 1024;
const CDP_POLL_BACKOFF_MS: [u64; 4] = [25, 50, 100, 150];

#[derive(Debug, Deserialize)]
struct TargetInfo {
    #[serde(rename = "type")]
    kind: String,
    #[serde(default)]
    url: String,
    #[serde(rename = "webSocketDebuggerUrl")]
    ws_url: Option<String>,
}

#[derive(Serialize)]
struct OutgoingRequest<'a, P: Serialize> {
    id: u64,
    method: &'a str,
    params: P,
}

#[derive(Serialize)]
struct EvalParams<'a> {
    expression: &'a str,
    #[serde(rename = "awaitPromise")]
    await_promise: bool,
    #[serde(rename = "returnByValue")]
    return_by_value: bool,
}

#[derive(Serialize)]
struct EmptyParams {}

#[derive(Serialize)]
struct HeaderEntry<'a> {
    name: &'a str,
    value: &'a str,
}

#[derive(Serialize)]
struct FulfillParams<'a> {
    #[serde(rename = "requestId")]
    request_id: &'a str,
    #[serde(rename = "responseCode")]
    response_code: u16,
    #[serde(rename = "responseHeaders")]
    response_headers: [HeaderEntry<'static>; 1],
    body: &'a str,
}

#[derive(Serialize)]
struct ContinueParams<'a> {
    #[serde(rename = "requestId")]
    request_id: &'a str,
}

#[derive(Deserialize)]
struct CdpIncoming<'a> {
    id: Option<u64>,
    method: Option<&'a str>,
    #[serde(borrow)]
    params: Option<&'a RawValue>,
    #[serde(borrow)]
    result: Option<&'a RawValue>,
    error: Option<CdpErrorMsg>,
}

#[derive(Deserialize)]
struct CdpErrorMsg {
    message: Option<String>,
}

#[derive(Deserialize)]
struct BindingCalledParams {
    name: String,
    payload: String,
}

#[derive(Deserialize)]
struct FetchPausedParams {
    #[serde(rename = "requestId")]
    request_id: String,
    #[serde(default)]
    request: Option<FetchRequestUrl>,
}

#[derive(Deserialize)]
struct FetchRequestUrl {
    #[serde(default)]
    url: String,
}

#[derive(Deserialize)]
struct EvalResponse<'a> {
    #[serde(borrow)]
    result: Option<EvalResultValue<'a>>,
    #[serde(rename = "exceptionDetails")]
    exception_details: Option<ExceptionDetails>,
}

#[derive(Deserialize)]
struct EvalResultValue<'a> {
    #[serde(borrow)]
    value: Option<&'a RawValue>,
}

#[derive(Deserialize)]
struct ExceptionDetails {
    text: Option<String>,
    exception: Option<ExceptionObject>,
}

#[derive(Deserialize)]
struct ExceptionObject {
    description: Option<String>,
}

type CdpRequestItem = (u64, String, oneshot::Sender<Result<Box<RawValue>>>);

pub struct CdpClient {
    tx: mpsc::UnboundedSender<CdpRequestItem>,
    next_id: Arc<std::sync::atomic::AtomicU64>,
    shell_html_b64: Arc<Mutex<Option<String>>>,
    io_task: JoinHandle<()>,
}

pub fn is_apple_music_app_url(url: &str) -> bool {
    url.starts_with("https://music.apple.com/") || url == "https://music.apple.com"
}

fn find_header_end(buf: &[u8]) -> Option<usize> {
    buf.windows(4).position(|w| w == b"\r\n\r\n")
}

fn parse_http_headers(raw: &[u8]) -> Result<Option<(usize, Option<usize>)>> {
    let Some(header_end) = find_header_end(raw) else {
        return Ok(None);
    };
    let head = std::str::from_utf8(&raw[..header_end]).context("invalid UTF-8 HTTP headers")?;
    let mut lines = head.split("\r\n");
    let status_line = lines.next().unwrap_or("");
    let ok = status_line.starts_with("HTTP/1.1 200") || status_line.starts_with("HTTP/1.0 200");
    if !ok {
        return Err(anyhow!("unexpected CDP HTTP status: {status_line}"));
    }

    let mut content_len: Option<usize> = None;
    for line in lines {
        if let Some((k, v)) = line.split_once(':')
            && k.trim().eq_ignore_ascii_case("content-length")
        {
            content_len = v.trim().parse::<usize>().ok();
        }
    }

    Ok(Some((header_end + 4, content_len)))
}

#[cfg(test)]
fn extract_http_body(raw: &[u8]) -> Result<&[u8]> {
    let (body_start, content_len) =
        parse_http_headers(raw)?.ok_or_else(|| anyhow!("incomplete HTTP response"))?;
    let body = &raw[body_start..];
    if let Some(len) = content_len {
        Ok(&body[..body.len().min(len)])
    } else {
        Ok(body)
    }
}

async fn fetch_json_list_raw(port: u16) -> Result<Vec<u8>> {
    let req = format!(
        "GET /json/list HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\r\n"
    );
    tokio::time::timeout(CDP_HTTP_TIMEOUT, async {
        let mut stream = TcpStream::connect(("127.0.0.1", port)).await?;
        stream.write_all(req.as_bytes()).await?;
        stream.flush().await?;

        let mut raw = Vec::with_capacity(2048);
        let mut chunk = [0u8; 4096];
        let mut parsed_headers: Option<(usize, Option<usize>)> = None;

        loop {
            let max_read = CDP_HTTP_MAX_BYTES.saturating_sub(raw.len()).min(chunk.len());
            if max_read == 0 {
                return Err(anyhow!("CDP /json/list response exceeded max bytes"));
            }
            let n = stream.read(&mut chunk[..max_read]).await?;
            if n > 0 {
                raw.extend_from_slice(&chunk[..n]);
                if parsed_headers.is_none() {
                    parsed_headers = parse_http_headers(&raw)?;
                }
                if let Some((body_start, Some(cl))) = parsed_headers
                    && raw.len() >= body_start + cl
                {
                    return Ok(raw[body_start..body_start + cl].to_vec());
                }
            } else {
                if let Some((body_start, content_len)) = parsed_headers {
                    let body = &raw[body_start..];
                    return Ok(match content_len {
                        Some(cl) => body[..body.len().min(cl)].to_vec(),
                        None => body.to_vec(),
                    });
                }
                return Err(anyhow!("incomplete HTTP response from CDP"));
            }
        }
    })
    .await
    .map_err(|_| anyhow!("timed out fetching /json/list"))?
}

impl CdpClient {
    pub async fn wait_for_matching_page_ws_url<F>(
        port: u16,
        predicate: F,
        timeout: Duration,
    ) -> Result<String>
    where
        F: Fn(&str) -> bool,
    {
        let deadline = tokio::time::Instant::now() + timeout;
        let mut attempt = 0usize;

        loop {
            if let Ok(bytes) = fetch_json_list_raw(port).await
                && let Ok(targets) = serde_json::from_slice::<Vec<TargetInfo>>(&bytes)
            {
                let chosen = targets
                    .into_iter()
                    .find(|t| t.kind == "page" && t.ws_url.is_some() && predicate(&t.url));
                if let Some(target) = chosen
                    && let Some(ws_url) = target.ws_url
                {
                    return Ok(ws_url);
                }
            }

            if tokio::time::Instant::now() >= deadline {
                return Err(anyhow!(
                    "timed out waiting for Chromium CDP target on port {port}"
                ));
            }
            let delay_ms = CDP_POLL_BACKOFF_MS[attempt.min(CDP_POLL_BACKOFF_MS.len() - 1)];
            attempt += 1;
            tokio::time::sleep(Duration::from_millis(delay_ms)).await;
        }
    }

    pub async fn wait_for_page_ws_url(
        port: u16,
        url_contains: Option<&str>,
        timeout: Duration,
    ) -> Result<String> {
        Self::wait_for_matching_page_ws_url(
            port,
            |url| match url_contains {
                Some(sub) => url.contains(sub),
                None => true,
            },
            timeout,
        )
        .await
    }

    pub async fn connect(ws_url: &str) -> Result<(Self, mpsc::UnboundedReceiver<String>)> {
        let (ws_stream, _) = connect_async(ws_url)
            .await
            .with_context(|| format!("connect CDP websocket {ws_url}"))?;
        let (mut sink, mut stream) = ws_stream.split();

        let (req_tx, mut req_rx) =
            mpsc::unbounded_channel::<(u64, String, oneshot::Sender<Result<Box<RawValue>>>)>();
        let (bridge_tx, bridge_rx) = mpsc::unbounded_channel::<String>();
        let next_id = Arc::new(std::sync::atomic::AtomicU64::new(1));
        let shell_html_b64 = Arc::new(Mutex::new(None));
        let io_next_id = Arc::clone(&next_id);
        let io_shell_html = Arc::clone(&shell_html_b64);

        let io_task = tokio::spawn(async move {
            let mut pending: HashMap<u64, oneshot::Sender<Result<Box<RawValue>>>> = HashMap::new();

            loop {
                tokio::select! {
                    maybe_req = req_rx.recv() => {
                        let Some((id, payload, reply)) = maybe_req else {
                            break;
                        };
                        if pending.len() > 32 {
                            pending.retain(|_, r| !r.is_closed());
                        }
                        pending.insert(id, reply);
                        if let Err(err) = sink.send(Message::Text(payload.into())).await {
                            if let Some(reply) = pending.remove(&id) {
                                let _ = reply.send(Err(anyhow!("CDP send failed: {err}")));
                            }
                            break;
                        }
                    }
                    maybe_msg = stream.next() => {
                        let Some(msg_res) = maybe_msg else {
                            break;
                        };
                        let msg = match msg_res {
                            Ok(m) => m,
                            Err(err) => {
                                debug!("CDP websocket read error: {err}");
                                break;
                            }
                        };
                        match msg {
                            Message::Text(text) => {
                                if let Some(reply_payload) = handle_incoming_text(
                                    &text,
                                    &mut pending,
                                    &bridge_tx,
                                    &io_shell_html,
                                    &io_next_id,
                                )
                                    && let Err(err) = sink.send(Message::Text(reply_payload.into())).await
                                {
                                    debug!("CDP fetch fulfillment send error: {err}");
                                    break;
                                }
                            }
                            Message::Close(_) => {
                                break;
                            }
                            Message::Ping(data) => {
                                let _ = sink.send(Message::Pong(data)).await;
                            }
                            _ => {}
                        }
                    }
                }
            }

            for (_, reply) in pending.drain() {
                let _ = reply.send(Err(anyhow!("CDP connection closed")));
            }
        });

        Ok((
            Self {
                tx: req_tx,
                next_id,
                shell_html_b64,
                io_task,
            },
            bridge_rx,
        ))
    }

    pub fn set_shell_fulfill_html(&self, body_b64: Option<String>) {
        if let Ok(mut guard) = self.shell_html_b64.lock() {
            *guard = body_b64;
        }
    }

    pub async fn call(&self, method: &'static str, params: impl Serialize) -> Result<Box<RawValue>> {
        self.call_with_timeout(method, params, Duration::from_secs(35))
            .await
    }

    pub async fn call_with_timeout(
        &self,
        method: &'static str,
        params: impl Serialize,
        timeout: Duration,
    ) -> Result<Box<RawValue>> {
        let id = self
            .next_id
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let payload = serde_json::to_string(&OutgoingRequest { id, method, params })
            .context("serialize CDP request")?;

        let (reply_tx, reply_rx) = oneshot::channel();
        self.tx
            .send((id, payload, reply_tx))
            .map_err(|_| anyhow!("CDP client is closed"))?;

        let result = tokio::time::timeout(timeout, reply_rx)
            .await
            .with_context(|| format!("CDP call '{method}' timed out"))?
            .map_err(|_| anyhow!("CDP response dropped for '{method}'"))??;
        Ok(result)
    }

    pub async fn eval_raw_with_timeout(
        &self,
        expression: &str,
        timeout: Duration,
    ) -> Result<Option<Box<RawValue>>> {
        let res = self
            .call_with_timeout(
                "Runtime.evaluate",
                EvalParams {
                    expression,
                    await_promise: true,
                    return_by_value: true,
                },
                timeout,
            )
            .await?;

        let parsed: EvalResponse<'_> =
            serde_json::from_str(res.get()).context("decode Runtime.evaluate wrapper")?;

        if let Some(details) = parsed.exception_details {
            let desc = details
                .exception
                .and_then(|e| e.description)
                .or(details.text)
                .unwrap_or_else(|| "JavaScript evaluation exception".to_string());
            return Err(anyhow!("{desc}"));
        }

        Ok(parsed.result.and_then(|r| r.value).map(ToOwned::to_owned))
    }

    pub async fn eval_as<T: DeserializeOwned>(&self, expression: &str) -> Result<T> {
        self.eval_as_with_timeout(expression, Duration::from_secs(35))
            .await
    }

    pub async fn eval_as_with_timeout<T: DeserializeOwned>(
        &self,
        expression: &str,
        timeout: Duration,
    ) -> Result<T> {
        match self.eval_raw_with_timeout(expression, timeout).await? {
            Some(raw) => serde_json::from_str::<T>(raw.get()).context("decode CDP eval result"),
            None => serde_json::from_str::<T>("null").context("decode null CDP eval result"),
        }
    }

    pub async fn eval_json(&self, expression: &str) -> Result<Value> {
        self.eval_json_with_timeout(expression, Duration::from_secs(35))
            .await
    }

    pub async fn eval_json_with_timeout(
        &self,
        expression: &str,
        timeout: Duration,
    ) -> Result<Value> {
        match self.eval_raw_with_timeout(expression, timeout).await? {
            Some(raw) => serde_json::from_str::<Value>(raw.get()).context("decode CDP JSON value"),
            None => Ok(Value::Null),
        }
    }

    pub async fn eval_void(&self, expression: &str) -> Result<()> {
        let trimmed = expression.trim().trim_end_matches(';');
        let wrapped = format!("Promise.resolve({trimmed}).then(() => null)");
        let _ = self
            .eval_raw_with_timeout(&wrapped, Duration::from_secs(35))
            .await?;
        Ok(())
    }

    pub async fn browser_close(&self) {
        let _ = tokio::time::timeout(
            Duration::from_secs(2),
            self.call("Browser.close", EmptyParams {}),
        )
        .await;
    }

    pub async fn close(self) {
        self.io_task.abort();
    }
}

impl Drop for CdpClient {
    fn drop(&mut self) {
        self.io_task.abort();
    }
}

fn handle_incoming_text(
    text: &str,
    pending: &mut HashMap<u64, oneshot::Sender<Result<Box<RawValue>>>>,
    bridge_tx: &mpsc::UnboundedSender<String>,
    shell_html_b64: &Mutex<Option<String>>,
    next_id: &std::sync::atomic::AtomicU64,
) -> Option<String> {
    let maybe_resp =
        text.starts_with("{\"id\":") || (!pending.is_empty() && text.contains("\"id\":"));
    let maybe_bridge = text.contains("\"__gpuiBridge\"");
    let maybe_fetch = text.contains("\"Fetch.requestPaused\"")
        && shell_html_b64.lock().ok().is_some_and(|g| g.is_some());
    if !maybe_resp && !maybe_bridge && !maybe_fetch {
        return None;
    }

    let parsed: CdpIncoming<'_> = match serde_json::from_str(text) {
        Ok(v) => v,
        Err(err) => {
            warn!("invalid JSON from CDP: {err}");
            return None;
        }
    };

    if let Some(id) = parsed.id {
        if let Some(reply) = pending.remove(&id) {
            if let Some(err) = parsed.error {
                let msg = err.message.as_deref().unwrap_or("unknown CDP error");
                let _ = reply.send(Err(anyhow!("CDP error: {msg}")));
            } else {
                let result = parsed
                    .result
                    .map(ToOwned::to_owned)
                    .unwrap_or_else(|| RawValue::from_string("{}".to_string()).unwrap());
                let _ = reply.send(Ok(result));
            }
        }
        return None;
    }

    if parsed.method == Some("Runtime.bindingCalled")
        && let Some(params_raw) = parsed.params
        && let Ok(params) = serde_json::from_str::<BindingCalledParams>(params_raw.get())
        && params.name == "__gpuiBridge"
    {
        trace!("__gpuiBridge payload: {}", params.payload);
        let _ = bridge_tx.send(params.payload);
        return None;
    }

    if maybe_fetch
        && parsed.method == Some("Fetch.requestPaused")
        && let Some(params_raw) = parsed.params
        && let Ok(params) = serde_json::from_str::<FetchPausedParams>(params_raw.get())
    {
        let wire_id = next_id.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let url = params.request.map(|r| r.url).unwrap_or_default();
        let shell_b64_guard = shell_html_b64.lock().ok()?;
        if url.starts_with("https://music.apple.com/__gpui_shell")
            && let Some(b64) = shell_b64_guard.as_deref()
        {
            return serde_json::to_string(&OutgoingRequest {
                id: wire_id,
                method: "Fetch.fulfillRequest",
                params: FulfillParams {
                    request_id: &params.request_id,
                    response_code: 200,
                    response_headers: [HeaderEntry {
                        name: "Content-Type",
                        value: "text/html; charset=utf-8",
                    }],
                    body: b64,
                },
            })
            .ok();
        }
        return serde_json::to_string(&OutgoingRequest {
            id: wire_id,
            method: "Fetch.continueRequest",
            params: ContinueParams {
                request_id: &params.request_id,
            },
        })
        .ok();
    }

    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_is_apple_music_app_url() {
        assert!(is_apple_music_app_url("https://music.apple.com"));
        assert!(is_apple_music_app_url("https://music.apple.com/"));
        assert!(is_apple_music_app_url("https://music.apple.com/us/new"));
        assert!(!is_apple_music_app_url("https://authorize.music.apple.com/?a=1"));
        assert!(!is_apple_music_app_url("https://idmsa.apple.com/appleauth/auth"));
        assert!(!is_apple_music_app_url("about:blank"));
    }

    #[test]
    fn test_extract_http_body() {
        let resp = b"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 14\r\n\r\n[{\"id\":\"abc\"}]extra";
        let body = extract_http_body(resp).unwrap();
        assert_eq!(body, br#"[{"id":"abc"}]"#);

        let bad = b"HTTP/1.1 500 Internal Server Error\r\n\r\nerr";
        assert!(extract_http_body(bad).is_err());
    }

    #[test]
    fn test_fetch_json_list_raw_without_eof() {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        rt.block_on(async {
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let port = listener.local_addr().unwrap().port();
            let (hold_tx, hold_rx) = oneshot::channel::<()>();

            let server = tokio::spawn(async move {
                let (mut sock, _) = listener.accept().await.unwrap();
                let mut req_buf = [0u8; 512];
                let _ = sock.read(&mut req_buf).await;
                let payload = br#"[{"type":"page","url":"data:text/html,","webSocketDebuggerUrl":"ws://127.0.0.1/p"}]"#;
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n",
                    payload.len()
                );
                sock.write_all(resp.as_bytes()).await.unwrap();
                sock.write_all(payload).await.unwrap();
                sock.flush().await.unwrap();
                // Keep socket open without EOF until client finishes reading.
                let _ = hold_rx.await;
            });

            let body = fetch_json_list_raw(port).await.unwrap();
            let parsed: Vec<TargetInfo> = serde_json::from_slice(&body).unwrap();
            assert_eq!(parsed.len(), 1);
            assert_eq!(parsed[0].kind, "page");
            let _ = hold_tx.send(());
            let _ = server.await;
        });
    }

    #[test]
    fn test_handle_incoming_text_routes_response_bridge_and_fetch() {
        let mut pending = HashMap::new();
        let (rep_tx, mut rep_rx) = oneshot::channel();
        pending.insert(7, rep_tx);
        let (bridge_tx, mut bridge_rx) = mpsc::unbounded_channel();
        let shell = Mutex::new(Some("PGh0bWw+".to_string()));
        let next_id = std::sync::atomic::AtomicU64::new(100);

        // Response
        let reply = handle_incoming_text(
            r#"{"id":7,"result":{"result":{"value":42}}}"#,
            &mut pending,
            &bridge_tx,
            &shell,
            &next_id,
        );
        assert!(reply.is_none());
        let raw = rep_rx.try_recv().unwrap().unwrap();
        assert!(raw.get().contains("42"));

        // Bridge event
        let reply2 = handle_incoming_text(
            r#"{"method":"Runtime.bindingCalled","params":{"name":"__gpuiBridge","payload":"{\"type\":\"auth\"}"}}"#,
            &mut pending,
            &bridge_tx,
            &shell,
            &next_id,
        );
        assert!(reply2.is_none());
        assert_eq!(bridge_rx.try_recv().unwrap(), r#"{"type":"auth"}"#);

        // Shell interception
        let reply3 = handle_incoming_text(
            r#"{"method":"Fetch.requestPaused","params":{"requestId":"req-1","request":{"url":"https://music.apple.com/__gpui_shell/us"}}}"#,
            &mut pending,
            &bridge_tx,
            &shell,
            &next_id,
        )
        .expect("should produce Fetch.fulfillRequest");
        assert!(reply3.contains("Fetch.fulfillRequest"));
        assert!(reply3.contains("PGh0bWw+"));
    }
}
