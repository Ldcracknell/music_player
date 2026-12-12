use std::collections::HashMap;
use std::sync::OnceLock;
use std::time::Duration;

use anyhow::{Context, Result, anyhow};
use futures_util::{SinkExt, StreamExt};
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::sync::{mpsc, oneshot};
use tokio::task::JoinHandle;
use tokio_tungstenite::connect_async;
use tokio_tungstenite::tungstenite::Message;
use tracing::{debug, trace, warn};

#[derive(Debug, Deserialize)]
struct TargetInfo {
    #[serde(rename = "type")]
    kind: String,
    #[serde(default)]
    url: String,
    #[serde(rename = "webSocketDebuggerUrl")]
    ws_url: Option<String>,
}

struct PendingRequest {
    method: String,
    params: Value,
    reply: oneshot::Sender<Result<Value>>,
}

pub struct CdpClient {
    tx: mpsc::UnboundedSender<PendingRequest>,
    io_task: JoinHandle<()>,
}

static CDP_HTTP_CLIENT: OnceLock<reqwest::Client> = OnceLock::new();

fn cdp_http_client() -> Result<&'static reqwest::Client> {
    if let Some(c) = CDP_HTTP_CLIENT.get() {
        return Ok(c);
    }
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(2))
        .build()?;
    let _ = CDP_HTTP_CLIENT.set(client);
    Ok(CDP_HTTP_CLIENT.get().expect("initialized CDP HTTP client"))
}

pub fn is_apple_music_app_url(url: &str) -> bool {
    url.starts_with("https://music.apple.com/") || url == "https://music.apple.com"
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
        let client = cdp_http_client()?;
        let endpoint = format!("http://127.0.0.1:{port}/json/list");
        let deadline = tokio::time::Instant::now() + timeout;

        loop {
            if let Ok(resp) = client.get(&endpoint).send().await
                && resp.status().is_success()
                && let Ok(bytes) = resp.bytes().await
                && let Ok(targets) = serde_json::from_slice::<Vec<TargetInfo>>(&bytes)
            {
                let chosen = targets.into_iter().find(|t| {
                    t.kind == "page" && t.ws_url.is_some() && predicate(&t.url)
                });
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
            tokio::time::sleep(Duration::from_millis(150)).await;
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

        let (req_tx, mut req_rx) = mpsc::unbounded_channel::<PendingRequest>();
        let (bridge_tx, bridge_rx) = mpsc::unbounded_channel::<String>();

        let io_task = tokio::spawn(async move {
            let mut next_wire_id: u64 = 1;
            let mut pending: HashMap<u64, oneshot::Sender<Result<Value>>> = HashMap::new();

            loop {
                tokio::select! {
                    maybe_req = req_rx.recv() => {
                        let Some(req) = maybe_req else {
                            break;
                        };
                        let id = next_wire_id;
                        next_wire_id += 1;
                        pending.retain(|_, reply| !reply.is_closed());
                        let payload = json!({
                            "id": id,
                            "method": req.method,
                            "params": req.params,
                        });
                        pending.insert(id, req.reply);
                        if let Err(err) = sink.send(Message::Text(payload.to_string().into())).await {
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
                                handle_incoming_text(&text, &mut pending, &bridge_tx);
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
                io_task,
            },
            bridge_rx,
        ))
    }

    pub async fn call(&self, method: &str, params: Value) -> Result<Value> {
        self.call_with_timeout(method, params, Duration::from_secs(35))
            .await
    }

    pub async fn call_with_timeout(
        &self,
        method: &str,
        params: Value,
        timeout: Duration,
    ) -> Result<Value> {
        let (reply_tx, reply_rx) = oneshot::channel();
        self.tx
            .send(PendingRequest {
                method: method.to_string(),
                params,
                reply: reply_tx,
            })
            .map_err(|_| anyhow!("CDP client is closed"))?;

        let result = tokio::time::timeout(timeout, reply_rx)
            .await
            .with_context(|| format!("CDP call '{method}' timed out"))?
            .map_err(|_| anyhow!("CDP response dropped for '{method}'"))??;
        Ok(result)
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
        let res = self
            .call_with_timeout(
                "Runtime.evaluate",
                json!({
                    "expression": expression,
                    "awaitPromise": true,
                    "returnByValue": true,
                }),
                timeout,
            )
            .await?;

        if let Some(details) = res.get("exceptionDetails") {
            let desc = details
                .get("exception")
                .and_then(|e| e.get("description"))
                .and_then(|v| v.as_str())
                .or_else(|| details.get("text").and_then(|v| v.as_str()))
                .unwrap_or("JavaScript evaluation exception");
            return Err(anyhow!("{desc}"));
        }

        let value = res
            .get("result")
            .and_then(|r| r.get("value"))
            .cloned()
            .unwrap_or(Value::Null);
        Ok(value)
    }

    pub async fn eval_void(&self, expression: &str) -> Result<()> {
        let _ = self.eval_json(expression).await?;
        Ok(())
    }

    pub async fn browser_close(&self) {
        let _ = tokio::time::timeout(Duration::from_secs(2), self.call("Browser.close", json!({})))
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
    pending: &mut HashMap<u64, oneshot::Sender<Result<Value>>>,
    bridge_tx: &mpsc::UnboundedSender<String>,
) {
    if !text.contains("\"id\":") && !text.contains("__gpuiBridge") {
        return;
    }

    let parsed: Value = match serde_json::from_str(text) {
        Ok(v) => v,
        Err(err) => {
            warn!("invalid JSON from CDP: {err}");
            return;
        }
    };

    if let Some(id) = parsed.get("id").and_then(|v| v.as_u64()) {
        if let Some(reply) = pending.remove(&id) {
            if let Some(err) = parsed.get("error") {
                let msg = err
                    .get("message")
                    .and_then(|m| m.as_str())
                    .unwrap_or("unknown CDP error");
                let _ = reply.send(Err(anyhow!("CDP error: {msg}")));
            } else {
                let result = parsed.get("result").cloned().unwrap_or(Value::Null);
                let _ = reply.send(Ok(result));
            }
        }
        return;
    }

    if let Some(method) = parsed.get("method").and_then(|v| v.as_str())
        && method == "Runtime.bindingCalled"
        && let Some(params) = parsed.get("params")
        && params.get("name").and_then(|v| v.as_str()) == Some("__gpuiBridge")
        && let Some(payload) = params.get("payload").and_then(|v| v.as_str())
    {
        trace!("__gpuiBridge payload: {}", payload);
        let _ = bridge_tx.send(payload.to_string());
    }
}

#[cfg(test)]
mod tests {
    use super::is_apple_music_app_url;

    #[test]
    fn test_is_apple_music_app_url() {
        assert!(is_apple_music_app_url("https://music.apple.com"));
        assert!(is_apple_music_app_url("https://music.apple.com/"));
        assert!(is_apple_music_app_url("https://music.apple.com/us/new"));
        assert!(!is_apple_music_app_url("https://authorize.music.apple.com/?a=1"));
        assert!(!is_apple_music_app_url("https://idmsa.apple.com/appleauth/auth"));
        assert!(!is_apple_music_app_url("about:blank"));
    }
}
