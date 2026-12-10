//! Send high-level requests to the trusted desktop UI that owns the task definitions.
//! Results and readiness are IPC-only; replies cannot be supplied through HTTP.
use axum::{http::StatusCode, Json};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    collections::HashMap,
    sync::{Mutex, OnceLock},
    time::Duration,
};
use tauri::Emitter;
use tokio::sync::oneshot;

#[derive(Deserialize, Serialize, Clone)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TaskChoice {
    id: String,
    task_name: String,
    options: HashMap<String, Value>,
}

#[derive(Deserialize, Serialize, Clone)]
#[serde(tag = "action", rename_all = "camelCase", deny_unknown_fields)]
pub enum PanelRequest {
    Start {
        instance: String,
        tasks: Vec<TaskChoice>,
    },
    Append {
        instance: String,
        task: TaskChoice,
    },
    Update {
        instance: String,
        task: TaskChoice,
        job: i64,
    },
    Stop {
        instance: String,
    },
    Save {
        changes: Vec<Value>,
    },
}

type Reply = Result<Value, String>;
struct Pending {
    accepted: Option<oneshot::Sender<()>>,
    done: oneshot::Sender<Reply>,
}

static PENDING: OnceLock<Mutex<HashMap<String, Pending>>> = OnceLock::new();
fn pending() -> &'static Mutex<HashMap<String, Pending>> {
    PENDING.get_or_init(Default::default)
}

struct Ticket(String);
impl Drop for Ticket {
    fn drop(&mut self) {
        if let Ok(mut p) = pending().lock() {
            p.remove(&self.0);
        }
    }
}

#[tauri::command]
pub fn web_task_accept(webview: tauri::Webview, id: String) -> bool {
    if webview.label() != "main" {
        return false;
    }
    pending()
        .lock()
        .ok()
        .and_then(|mut p| p.get_mut(&id)?.accepted.take())
        .is_some_and(|tx| tx.send(()).is_ok())
}

#[tauri::command]
pub fn web_task_result(
    webview: tauri::Webview,
    id: String,
    value: Option<Value>,
    error: Option<String>,
) {
    if webview.label() != "main" {
        return;
    }
    if let Some(tx) = pending().lock().ok().and_then(|mut p| p.remove(&id)) {
        let _ = tx.done.send(match error {
            Some(e) => Err(e),
            None => Ok(value.unwrap_or(Value::Null)),
        });
    }
}

pub async fn submit(
    app: &tauri::AppHandle,
    request: PanelRequest,
) -> Result<Json<Value>, (StatusCode, String)> {
    let unavailable = || {
        (
            StatusCode::SERVICE_UNAVAILABLE,
            "Desktop panel unavailable".to_owned(),
        )
    };
    let mut bytes = [0; 16];
    getrandom::getrandom(&mut bytes).map_err(|_| unavailable())?;
    let ticket = Ticket(bytes.iter().map(|b| format!("{b:02x}")).collect());
    let (accept, ack) = oneshot::channel();
    let (tx, rx) = oneshot::channel();
    {
        let mut p = pending().lock().map_err(|_| unavailable())?;
        if p.len() >= 32 {
            return Err((StatusCode::TOO_MANY_REQUESTS, "Panel is busy".into()));
        }
        p.insert(
            ticket.0.clone(),
            Pending {
                accepted: Some(accept),
                done: tx,
            },
        );
    }
    app.emit_to(
        "main",
        "web-panel-request",
        serde_json::json!({"id":ticket.0,"request":request}),
    )
    .map_err(|_| unavailable())?;
    tokio::time::timeout(Duration::from_secs(5), ack)
        .await
        .map_err(|_| unavailable())?
        .map_err(|_| unavailable())?;
    let result = tokio::time::timeout(Duration::from_secs(1200), rx)
        .await
        .map_err(|_| {
            (
                StatusCode::GATEWAY_TIMEOUT,
                "Check desktop task status before retrying".into(),
            )
        })?
        .map_err(|_| unavailable())?;
    result.map(Json).map_err(|e| (StatusCode::CONFLICT, e))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn protocol_accepts_task_choices_and_rejects_executor_fields() {
        let mut msg = serde_json::json!({"action":"start","instance":"default","tasks":[{"id":"a","taskName":"daily","options":{}}]});
        assert!(serde_json::from_value::<PanelRequest>(msg.clone()).is_ok());
        msg["tasks"][0]["pipeline_override"] = Value::Null;
        assert!(serde_json::from_value::<PanelRequest>(msg).is_err());
    }
}
