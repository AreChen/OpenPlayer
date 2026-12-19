//! MCP over newline-delimited stdin/stdout. No desktop process is launched here.
use openplayer_control::{MAX_REQUEST, Request, exchange, tools_revision};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    env,
    io::{self, BufRead, Read, Write},
    path::{Path, PathBuf},
    time::Duration,
};
use tokio::{sync::mpsc, task::AbortHandle};

const VERSIONS: &[&str] = &["2025-11-25", "2025-06-18", "2025-03-26", "2024-11-05"];
const UNAVAILABLE: &str = "OpenPlayer is closed or AI access is disabled";
fn error(id: &Value, code: i32, message: &str) -> Value {
    json!({"jsonrpc":"2.0","id":id,"error":{"code":code,"message":message}})
}

fn output(value: &Value) -> io::Result<()> {
    let mut out = io::stdout().lock();
    serde_json::to_writer(&mut out, value)?;
    out.write_all(b"\n")?;
    out.flush()
}

fn content(result: Result<Value, String>) -> Value {
    let mut data = match result {
        Ok(value) => value,
        Err(message) => return json!({"isError":true,"content":[{"type":"text","text":message}]}),
    };
    let mut content = vec![];
    if let Some(frames) = data.get_mut("frames").and_then(Value::as_array_mut) {
        for frame in frames {
            if let Some(obj) = frame.as_object_mut()
                && obj.get("mimeType") == Some(&json!("image/jpeg"))
                && let Some(bytes) = obj.remove("data")
            {
                content.push(json!({"type":"image","mimeType":"image/jpeg","data":bytes}));
            }
        }
    }
    content.insert(0, json!({"type":"text","text":data.to_string()}));
    json!({"content":content,"structuredContent":data,"isError":false})
}
async fn respond(profile: &Path, msg: &Value) -> Value {
    let id = &msg["id"];
    let params = &msg["params"];
    let result = match msg["method"].as_str().unwrap_or_default() {
        "initialize" => {
            let version = params["protocolVersion"]
                .as_str()
                .filter(|v| VERSIONS.contains(v))
                .unwrap_or(VERSIONS[0]);
            json!({"protocolVersion":version,"capabilities":{"tools":{"listChanged":true}},
                "serverInfo":{"name":"openplayer","version":env!("CARGO_PKG_VERSION")}})
        }
        "ping" => json!({}),
        "tools/list" => match exchange(profile, Request::List).await {
            Ok(Ok(list)) => json!({"tools":list}),
            _ => json!({"tools":[]}),
        },
        "tools/call" => {
            let Some(name) = params["name"].as_str() else {
                return error(id, -32602, "Missing tool name");
            };
            let arguments = params
                .get("arguments")
                .cloned()
                .unwrap_or_else(|| json!({}));
            if !arguments.is_object() {
                return error(id, -32602, "Expected an object");
            }
            let request = Request::Call {
                name: name.into(),
                arguments,
            };
            content(
                exchange(profile, request)
                    .await
                    .unwrap_or_else(|_| Err(UNAVAILABLE.into())),
            )
        }
        _ => return error(id, -32601, "Unknown method"),
    };
    json!({"jsonrpc":"2.0","id":id,"result":result})
}

fn read(tx: mpsc::Sender<Option<Value>>) {
    let mut input = io::stdin().lock();
    loop {
        let mut buf = Vec::new();
        let Ok(n) = input
            .by_ref()
            .take(MAX_REQUEST as u64 + 1)
            .read_until(b'\n', &mut buf)
        else {
            break;
        };
        if n == 0 || n > MAX_REQUEST {
            break;
        }
        if tx.blocking_send(serde_json::from_slice(&buf).ok()).is_err() {
            break;
        }
    }
}
#[tokio::main(flavor = "current_thread")]
async fn main() -> io::Result<()> {
    let mut args = env::args_os().skip(1);
    let (Some(flag), Some(profile), None) = (args.next(), args.next(), args.next()) else {
        return Err(io::Error::other(
            "Usage: openplayer-mcp --profile <absolute path>",
        ));
    };
    let profile = PathBuf::from(profile);
    if flag != "--profile" || !profile.is_absolute() {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let (tx, mut rx) = mpsc::channel(8);
    std::thread::spawn(move || read(tx));
    let mut jobs = HashMap::<Value, AbortHandle>::new();
    let mut initialized = false;
    let mut ready = false;
    let mut revision = None;
    let mut ticks = tokio::time::interval(Duration::from_secs(1));
    ticks.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    loop {
        // Check only file metadata. Idle harnesses neither occupy an IPC slot nor
        // ask the player to rebuild the tool catalog on each tick.
        let input = tokio::select! {
            input = rx.recv() => match input { Some(input) => input, None => break },
            _ = ticks.tick(), if ready => {
                let current = tools_revision(&profile);
                if revision != current {
                    revision = current;
                    output(&json!({"jsonrpc":"2.0","method":"notifications/tools/list_changed"}))?;
                }
                continue;
            }
        };
        let Some(msg) = input else {
            output(&error(&Value::Null, -32700, "Parse error"))?;
            continue;
        };
        let id = &msg["id"];
        let method = msg["method"].as_str();
        if msg["jsonrpc"] != "2.0" || method.is_none() {
            output(&error(&Value::Null, -32600, "Invalid request"))?;
            continue;
        }
        if msg.get("id").is_none() {
            if method == Some("notifications/initialized") && initialized && !ready {
                revision = tools_revision(&profile);
                ready = true;
            }
            if method == Some("notifications/cancelled")
                && let Some(task) = jobs.remove(&msg["params"]["requestId"])
            {
                task.abort()
            }
            continue;
        }
        if !id.is_string() && !id.is_i64() && !id.is_u64() {
            output(&error(&Value::Null, -32600, "Invalid request id"))?;
            continue;
        }
        if matches!(method, Some("initialize" | "ping")) {
            initialized |= method == Some("initialize");
            output(&respond(&profile, &msg).await)?;
            continue;
        }
        if !initialized {
            output(&error(id, -32002, "Initialize first"))?;
            continue;
        }
        jobs.retain(|_, h| !h.is_finished());
        if jobs.len() >= 8 || jobs.contains_key(id) {
            output(&error(id, -32600, "Too many requests or duplicate id"))?;
            continue;
        }
        let path = profile.clone();
        jobs.insert(
            id.clone(),
            tokio::spawn(async move {
                let _ = output(&respond(&path, &msg).await);
            })
            .abort_handle(),
        );
        tokio::task::yield_now().await;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn image_payload_not_duplicated() {
        let out = content(Ok(
            json!({"frames":[{"data":"encodedJPEG","mimeType":"image/jpeg","actualMs":3}]}),
        ));
        assert_eq!(out.to_string().matches("encodedJPEG").count(), 1);
        assert_eq!(out["structuredContent"]["frames"][0]["actualMs"], 3);
    }
    #[tokio::test(flavor = "current_thread")]
    async fn offline_no_tools() {
        let tmp = tempfile::tempdir().unwrap();
        let r = respond(tmp.path(), &json!({"id":7,"method":"tools/list"})).await;
        assert_eq!(r["result"]["tools"], json!([]));
    }
}
