//! Tasks HTTP endpoints.
use super::*;

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Append {
    run_id: String,
    saved_revision: u64,
    selected_task_id: String,
}

pub(super) async fn run_task(
    State(state): State<WebState>,
    axum::extract::Path(instance_id): axum::extract::Path<String>,
    Json(body): Json<Append>,
) -> impl IntoResponse {
    let task = match maapetit_app::prepare::live_task(
        &state.app_config,
        &instance_id,
        body.saved_revision,
        body.selected_task_id,
    ) {
        Ok(task) => task,
        Err(e) => return (StatusCode::CONFLICT, e).into_response(),
    };
    match maapetit_maa::run_task(
        &state.maa_state,
        &instance_id,
        &body.run_id,
        &task.entry,
        &task.pipeline_override,
        task.selected_task_id.as_deref(),
    ) {
        Ok(id) => {
            emit_state_changed(&state.events, &instance_id, "task-started");
            Json(serde_json::json!({ "taskIds": [id] })).into_response()
        }
        Err(e) => (StatusCode::CONFLICT, e).into_response(),
    }
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
#[serde(untagged)]
pub(super) enum StartTasksRequest {
    Saved {
        saved_revision: u64,
        run_id: Option<String>,
        selected: Vec<String>,
    },
    Album {
        run_id: String,
        source_id: String,
        album: AlbumSelection,
    },
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct AlbumSelection {
    session: String,
    speed: u8,
    sections: Vec<String>,
}

pub(super) async fn start_tasks(
    State(state): State<WebState>,
    axum::extract::Path(instance_id): axum::extract::Path<String>,
    Json(body): Json<StartTasksRequest>,
) -> impl IntoResponse {
    use maapetit_app::RunPlan;
    let (plan, run_id) = match body {
        StartTasksRequest::Saved { saved_revision, run_id, selected } => (
            RunPlan::web(&state.maa_state, &state.app_config, &instance_id, saved_revision, &selected),
            run_id,
        ),
        StartTasksRequest::Album { run_id, source_id, album } if instance_id == "maapetit-album-sync" => (
            RunPlan::web_album(&state.maa_state, &state.app_config, &source_id, &album.session, album.speed, &album.sections),
            Some(run_id),
        ),
        _ => return StatusCode::FORBIDDEN.into_response(),
    };
    let plan = match plan {
        Ok(plan) => plan,
        Err(error) => {
            return (
                StatusCode::FORBIDDEN,
                Json(serde_json::json!({"error":error})),
            )
                .into_response()
        }
    };
    match maapetit_app::start_interactive(
        plan,
        &state.app_config,
        state.events.clone(),
        &state.maa_state,
        run_id,
    )
    .await
    {
        Ok(task_ids) => Json(serde_json::json!({ "taskIds": task_ids })).into_response(),
        Err(e) => (
            if e == "MXU_PRE_ACTION_CANCELLED" {
                StatusCode::CONFLICT
            } else {
                StatusCode::INTERNAL_SERVER_ERROR
            },
            Json(serde_json::json!({ "error": e })),
        )
            .into_response(),
    }
}

/// Reserve a manual run before the first prerequisite.
pub(super) async fn begin_manual(
    axum::Extension(lease): axum::Extension<session::Lease>,
    State(state): State<WebState>,
    axum::extract::Path(id): axum::extract::Path<String>,
) -> impl IntoResponse {
    maapetit_app::begin_manual_until(
        &state.app_config,
        state.events.clone(),
        &state.maa_state,
        id,
        move |run| lease.preparation_expired(run),
    )
    .await
    .map(Json)
    .map_err(|error| {
        (
            StatusCode::CONFLICT,
            Json(serde_json::json!({"error":error})),
        )
    })
}

/// Identity observed by the client when the stop was initiated.
#[derive(serde::Deserialize)]
pub(super) struct StopRequest {
    run_id: String,
    #[serde(default)]
    reason: maapetit_maa::StopReason,
}

pub(super) async fn renew(
    axum::Extension(lease): axum::Extension<session::Lease>,
    State(state): State<WebState>,
    axum::extract::Path(id): axum::extract::Path<String>,
    Json(body): Json<StopRequest>,
) -> StatusCode {
    if state
        .maa_state
        .preparation_signal(&id, &body.run_id)
        .is_err()
    {
        return StatusCode::CONFLICT;
    }
    lease.renew(body.run_id);
    StatusCode::NO_CONTENT
}

/// The host owns retries and cleanup after acknowledging this request.
pub(super) async fn stop_task(
    State(state): State<WebState>,
    axum::extract::Path(id): axum::extract::Path<String>,
    Json(body): Json<StopRequest>,
) -> impl IntoResponse {
    let outcome = maapetit_maa::request_stop(&state.maa_state, &id, &body.run_id, body.reason)
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    if outcome == maapetit_maa::StopOutcome::Requested {
        emit_state_changed(&state.events, &id, "stopping");
    }
    Ok::<_, StatusCode>(Json(outcome))
}

/// POST /api/maa/instances/:id/tasks/:task_id/pipeline 请求体
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct OverridePipelineRequest {
    saved_revision: u64,
}

/// POST /api/maa/instances/:id/tasks/:task_id/pipeline
/// Look up the original selection using the host task mapping.
pub(super) async fn override_pipeline(
    State(state): State<WebState>,
    axum::extract::Path((instance_id, task_id)): axum::extract::Path<(String, i64)>,
    Json(body): Json<OverridePipelineRequest>,
) -> impl IntoResponse {
    let Some(selected) = maapetit_maa::get_instance_state(&state.maa_state, &instance_id)
        .ok()
        .and_then(|s| s.task_run_state.mappings.get(&task_id).cloned())
    else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let task = match maapetit_app::prepare::live_task(
        &state.app_config,
        &instance_id,
        body.saved_revision,
        selected,
    ) {
        Ok(task) => task,
        Err(e) => return (StatusCode::CONFLICT, e).into_response(),
    };
    match maapetit_maa::override_pipeline(
        &state.maa_state,
        &instance_id,
        task_id,
        &task.pipeline_override,
    ) {
        Ok(success) => Json(serde_json::json!({ "success": success })).into_response(),
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(serde_json::json!({ "error": e })),
        )
            .into_response(),
    }
}

/// POST /api/maa/instances/:id/click
///
/// Body: `{ "x": 100, "y": 200 }`
#[derive(serde::Deserialize)]
pub(super) struct PostClickRequest {
    x: i32,
    y: i32,
}

pub(super) async fn post_click(
    State(state): State<WebState>,
    axum::extract::Path(instance_id): axum::extract::Path<String>,
    body: Result<Json<PostClickRequest>, axum::extract::rejection::JsonRejection>,
) -> impl IntoResponse {
    let body = match body {
        Ok(Json(b)) => b,
        Err(err) => {
            return (
                StatusCode::BAD_REQUEST,
                Json(serde_json::json!({ "error": err.body_text() })),
            )
                .into_response();
        }
    };

    match maapetit_maa::post_click(&state.maa_state, &instance_id, body.x, body.y) {
        Ok(id) => (StatusCode::OK, Json(serde_json::json!({ "clickId": id }))).into_response(),
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(serde_json::json!({ "error": e })),
        )
            .into_response(),
    }
}

/// Remote clients select registered actions, never executable paths or arguments.
#[derive(serde::Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase", deny_unknown_fields)]
pub(super) enum Preparation {
    Saved { run: String, revision: u64, selected: Vec<String> },
    StartGame { timeout: u16, run: String },
    Action { id: String, run: String },
}

/// Use the same host-owned preparation entrypoints as scheduled work.
pub(super) async fn prepare(
    State(state): State<WebState>,
    axum::extract::Path(instance): axum::extract::Path<String>,
    Json(request): Json<Preparation>,
) -> impl IntoResponse {
    let result = match request {
        Preparation::Saved { run, revision, selected } => {
            maapetit_app::prepare::saved(
                &state.app_config, &state.maa_state, &state.events,
                &instance, &run, revision, &selected,
            ).await.map(|()| 0)
        }
        Preparation::StartGame { timeout, run } => {
            maapetit_app::prepare::start_game(
                &state.app_config,
                &state.maa_state,
                &instance,
                &run,
                timeout,
            )
            .await
        }
        Preparation::Action { id, run } => {
            maapetit_app::prepare::action(&state.app_config, &state.maa_state, &instance, &run, &id)
                .await
        }
    };
    result.map(Json).map_err(|error| {
        // Spawn errors can include the local executable path. Only send public diagnostics.
        let message = match error.as_str() {
            "MXU_PRE_ACTION_CANCELLED" | "所选任务或配置已变化" | "加载期间配置已变化"
            | "检测到电脑处于锁屏状态，请先解锁后再运行任务" | "当前控制器需要管理员权限"
            | "多个窗口匹配，无法自动选择" | "等待游戏窗口或设备就绪超时"
            | "未发现匹配的游戏窗口或设备" | "需要唯一的 Gamescope 实例"
            | "游戏启动失败" | "前置操作失败" | "控制器连接超时" => error.as_str(),
            _ => "任务准备失败，请检查宿主日志",
        };
        log::warn!("Preparation failed for {instance}: {error}");
        (StatusCode::UNPROCESSABLE_ENTITY, Json(serde_json::json!({"error":message})))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{from_value, json};

    #[test]
    fn browser_cannot_supply_executor_fields() {
        let start = json!({"saved_revision":7, "selected":["a"]});
        assert!(from_value::<StartTasksRequest>(start.clone()).is_ok());
        for key in ["tasks", "agent_configs", "cwd", "pi_envs", "pipeline_override"] {
            let mut extra = start.clone();
            extra[key] = json!([]);
            assert!(from_value::<StartTasksRequest>(extra).is_err());
        }
        assert!(from_value::<StartTasksRequest>(json!({"selected":["a"]})).is_err());
        assert!(from_value::<Append>(json!({
            "run_id":"r", "saved_revision":7, "selected_task_id":"a", "tasks":[]
        })).is_err());
        assert!(from_value::<OverridePipelineRequest>(json!({
            "saved_revision":7, "pipelineOverride":"{}"
        })).is_err());
    }
}
