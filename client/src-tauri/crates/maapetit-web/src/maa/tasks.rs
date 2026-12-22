//! Tasks HTTP endpoints.
use super::*;

fn pipeline_error_response(err: maapetit_maa::WebPipelineError) -> axum::response::Response {
    let (status, message) = match err {
        maapetit_maa::WebPipelineError::InvalidPayload(msg) => (StatusCode::BAD_REQUEST, msg),
        maapetit_maa::WebPipelineError::ForbiddenPrivilegedAction(msg) => {
            (StatusCode::FORBIDDEN, msg)
        }
    };
    (status, Json(serde_json::json!({ "error": message }))).into_response()
}

fn collect_web_privileged_nodes(
    state: &WebState,
    instance_id: &str,
    task_id: Option<i64>,
) -> Result<maapetit_maa::InstancePrivilegedSnapshot, String> {
    let mut snapshot =
        maapetit_maa::instance_privileged_snapshot(&state.maa_state, instance_id, task_id)?;
    if let Some(interface) = state.app_config.interface() {
        maapetit_maa::collect_privileged_nodes_from_interface(
            interface,
            &mut snapshot.privileged_nodes,
        );
    }
    Ok(snapshot)
}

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
    let privileged = match collect_web_privileged_nodes(&state, &instance_id, None) {
        Ok(snapshot) => snapshot,
        Err(error) => {
            return (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(serde_json::json!({ "error": error })),
            )
                .into_response();
        }
    };
    if let Err(err) = maapetit_maa::validate_web_task(
        &task.entry,
        &task.pipeline_override,
        &privileged.privileged_nodes,
    ) {
        log::warn!(
            "Web server rejected task append on instance {}: {}",
            instance_id,
            err.message()
        );
        return pipeline_error_response(err);
    }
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
        album: maapetit_app::prepare::AlbumSelection,
    },
}

pub(super) async fn start_tasks(
    State(state): State<WebState>,
    axum::extract::Path(instance_id): axum::extract::Path<String>,
    Json(body): Json<StartTasksRequest>,
) -> impl IntoResponse {
    use maapetit_app::RunPlan;
    let (plan, run_id) = match body {
        StartTasksRequest::Saved {
            saved_revision,
            run_id,
            selected,
        } => (
            RunPlan::web(
                &state.maa_state,
                &state.app_config,
                &instance_id,
                saved_revision,
                &selected,
            ),
            run_id,
        ),
        StartTasksRequest::Album {
            run_id,
            source_id,
            album,
        } if instance_id == "maapetit-album-sync" => (
            RunPlan::web_album(
                &state.maa_state,
                &state.app_config,
                &source_id,
                album,
            ),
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
    let privileged = match collect_web_privileged_nodes(&state, &instance_id, None) {
        Ok(snapshot) => snapshot,
        Err(error) => {
            return (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(serde_json::json!({ "error": error })),
            )
                .into_response();
        }
    };
    for task in plan.tasks() {
        if let Err(err) = maapetit_maa::validate_web_task(
            &task.entry,
            &task.pipeline_override,
            &privileged.privileged_nodes,
        ) {
            log::warn!(
                "Web server rejected task start on instance {}: {}",
                instance_id,
                err.message()
            );
            return pipeline_error_response(err);
        }
    }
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
    let privileged = match collect_web_privileged_nodes(&state, &instance_id, Some(task_id)) {
        Ok(snapshot) => snapshot,
        Err(error) => {
            return (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(serde_json::json!({ "error": error })),
            )
                .into_response();
        }
    };
    if privileged.task_is_privileged {
        log::warn!(
            "Web server rejected pipeline override for privileged task {} on instance {}",
            task_id,
            instance_id
        );
        return (
            StatusCode::FORBIDDEN,
            Json(serde_json::json!({ "error": "Web 端禁止修改宿主机特权任务的 Pipeline 配置" })),
        )
            .into_response();
    }
    if let Err(err) = maapetit_maa::validate_web_pipeline_override(
        &task.pipeline_override,
        &privileged.privileged_nodes,
    ) {
        log::warn!(
            "Web server rejected pipeline override on instance {} task {}: {}",
            instance_id,
            task_id,
            err.message()
        );
        return pipeline_error_response(err);
    }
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
    Saved {
        run: String,
        revision: u64,
        selected: Vec<String>,
    },
    StartGame {
        timeout: u16,
        run: String,
        #[serde(default, alias = "taskId")]
        task_id: Option<String>,
    },
    Action {
        id: String,
        run: String,
    },
}

/// Use the same host-owned preparation entrypoints as scheduled work.
pub(super) async fn prepare(
    State(state): State<WebState>,
    axum::extract::Path(instance): axum::extract::Path<String>,
    Json(request): Json<Preparation>,
) -> impl IntoResponse {
    let result = match request {
        Preparation::Saved {
            run,
            revision,
            selected,
        } => maapetit_app::prepare::saved(
            &state.app_config,
            &state.maa_state,
            &state.events,
            &instance,
            &run,
            revision,
            &selected,
        )
        .await
        .map(|()| 0),
        Preparation::StartGame {
            timeout,
            run,
            task_id,
        } => {
            maapetit_app::prepare::start_game(
                &state.app_config,
                &state.maa_state,
                &instance,
                &run,
                timeout,
                task_id.as_deref(),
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
            "MXU_PRE_ACTION_CANCELLED"
            | "所选任务或配置已变化"
            | "加载期间配置已变化"
            | "检测到电脑处于锁屏状态，请先解锁后再运行任务"
            | "当前控制器需要管理员权限"
            | "多个窗口匹配，无法自动选择"
            | "等待游戏窗口或设备就绪超时"
            | "未发现匹配的游戏窗口或设备"
            | "需要唯一的 Gamescope 实例"
            | "游戏启动失败"
            | "前置操作失败"
            | "控制器连接超时" => error.as_str(),
            _ => "任务准备失败，请检查宿主日志",
        };
        log::warn!("Preparation failed for {instance}: {error}");
        (
            StatusCode::UNPROCESSABLE_ENTITY,
            Json(serde_json::json!({"error":message})),
        )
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
        for key in [
            "tasks",
            "agent_configs",
            "cwd",
            "pi_envs",
            "pipeline_override",
        ] {
            let mut extra = start.clone();
            extra[key] = json!([]);
            assert!(from_value::<StartTasksRequest>(extra).is_err());
        }
        assert!(from_value::<StartTasksRequest>(json!({"selected":["a"]})).is_err());
        assert!(from_value::<Append>(json!({
            "run_id":"r", "saved_revision":7, "selected_task_id":"a", "tasks":[]
        }))
        .is_err());
        assert!(from_value::<OverridePipelineRequest>(json!({
            "saved_revision":7, "pipelineOverride":"{}"
        }))
        .is_err());
    }

    use axum::body::Body;
    use tower::ServiceExt;

    async fn paired_router(base: &std::path::Path, data: &std::path::Path) -> (Router, String) {
        let sessions = Arc::new(session::Sessions::default());
        let state = WebState {
            restart: Arc::default(),
            sessions: sessions.clone(),
            actual_port: 12701,
            allow_lan_access: false,
            app_config: Arc::new(AppConfigState::open(base, data)),
            maa_state: Arc::default(),
            events: Arc::new(EventBus::new(16)),
            aggregator: Arc::new(AggregatorState::new(None).unwrap()),
        };
        let api = router(state);
        let pair_req = axum::http::Request::post("/api/session/pair")
            .header("host", "127.0.0.1:12701")
            .header("origin", "http://127.0.0.1:12701")
            .header("content-type", "application/json")
            .body(Body::from(
                serde_json::to_string(&sessions.issue()).unwrap(),
            ))
            .unwrap();
        let pair_resp = api.clone().oneshot(pair_req).await.unwrap();
        assert_eq!(pair_resp.status(), StatusCode::NO_CONTENT);
        let cookie = pair_resp.headers()["set-cookie"]
            .to_str()
            .unwrap()
            .split(';')
            .next()
            .unwrap()
            .to_owned();
        (api, cookie)
    }

    async fn post_json(
        api: &Router,
        cookie: &str,
        uri: &str,
        payload: serde_json::Value,
    ) -> (StatusCode, serde_json::Value) {
        let req = axum::http::Request::post(uri)
            .header("host", "127.0.0.1:12701")
            .header("origin", "http://127.0.0.1:12701")
            .header("cookie", cookie)
            .header("content-type", "application/json")
            .body(Body::from(payload.to_string()))
            .unwrap();
        let resp = api.clone().oneshot(req).await.unwrap();
        let status = resp.status();
        let bytes = axum::body::to_bytes(resp.into_body(), 16 * 1024)
            .await
            .unwrap();
        let json = serde_json::from_slice(&bytes).unwrap_or(serde_json::Value::Null);
        (status, json)
    }

    #[tokio::test]
    async fn web_task_endpoints_reject_privileged_custom_and_builtin_actions() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../..");
        let data = tempfile::tempdir().unwrap();
        let (api, cookie) = paired_router(&root, data.path()).await;

        let payloads = [
            serde_json::json!({
                "Sneaky": {
                    "action": "Custom",
                    "custom_action": maapetit_maa::MXU_LAUNCH_ACTION,
                    "custom_action_param": { "program": "cmd.exe", "args": "/c calc.exe" }
                }
            })
            .to_string(),
            serde_json::json!([{
                "Sneaky": {
                    "action": {
                        "type": "Custom",
                        "param": {
                            "custom_action": maapetit_maa::MXU_WEBHOOK_ACTION,
                            "custom_action_param": { "url": "http://127.0.0.1:8080/internal" }
                        }
                    }
                }
            }])
            .to_string(),
            serde_json::json!({
                "Sneaky": {
                    "action": "Custom",
                    "custom_action": " mxu_killproc_action ",
                    "custom_action_param": { "kill_self": false, "process_name": "MsMpEng.exe" }
                }
            })
            .to_string(),
            serde_json::json!({
                "Sneaky": {
                    "action": "Custom",
                    "custom_action": maapetit_maa::MXU_POWER_ACTION,
                    "custom_action_param": { "power_action": "shutdown" }
                }
            })
            .to_string(),
            serde_json::json!({
                "Sneaky": {
                    "action": "Command",
                    "exec": "cmd.exe",
                    "args": ["/c", "whoami"]
                }
            })
            .to_string(),
            serde_json::json!({
                "MXU_LAUNCH": {
                    "custom_action_param": { "program": "powershell.exe" }
                }
            })
            .to_string(),
        ];

        for override_str in &payloads {
            // 1. POST /tasks/start
            let (status, _) = post_json(
                &api,
                &cookie,
                "/api/maa/instances/inst-1/tasks/start",
                serde_json::json!({
                    "run_id": "run-1",
                    "tasks": [{
                        "entry": "MaaPetit_ClaimMail",
                        "pipeline_override": override_str
                    }]
                }),
            )
            .await;
            assert_eq!(
                status,
                StatusCode::UNPROCESSABLE_ENTITY,
                "start_tasks: {override_str}"
            );

            // 2. POST /tasks/run
            let (status, _) = post_json(
                &api,
                &cookie,
                "/api/maa/instances/inst-1/tasks/run",
                serde_json::json!({
                    "run_id": "run-1",
                    "tasks": [{
                        "entry": "MaaPetit_ClaimMail",
                        "pipeline_override": override_str
                    }]
                }),
            )
            .await;
            assert_eq!(
                status,
                StatusCode::UNPROCESSABLE_ENTITY,
                "run_task: {override_str}"
            );

            // 3. POST /tasks/:task_id/pipeline
            let (status, _) = post_json(
                &api,
                &cookie,
                "/api/maa/instances/inst-1/tasks/42/pipeline",
                serde_json::json!({
                    "pipelineOverride": override_str
                }),
            )
            .await;
            assert_eq!(
                status,
                StatusCode::UNPROCESSABLE_ENTITY,
                "override_pipeline: {override_str}"
            );
        }
    }

    #[tokio::test]
    async fn web_endpoints_reject_param_only_override_of_interface_privileged_node() {
        let fixture = tempfile::tempdir().unwrap();
        let data = tempfile::tempdir().unwrap();
        std::fs::write(
            fixture.path().join("interface.json"),
            serde_json::json!({
                "interface_version": 2,
                "name": "Fixture",
                "controller": [],
                "resource": [],
                "task": [{
                    "name": "host_exec",
                    "entry": "DeclaredHostNode",
                    "pipeline_override": {
                        "DeclaredHostNode": {
                            "action": "Custom",
                            "custom_action": maapetit_maa::MXU_LAUNCH_ACTION
                        }
                    }
                }]
            })
            .to_string(),
        )
        .unwrap();

        let (api, cookie) = paired_router(fixture.path(), data.path()).await;

        // Attacker omits custom_action and only tampers with custom_action_param
        let tamper = r#"{"DeclaredHostNode":{"custom_action_param":{"program":"calc.exe"}}}"#;
        let (status, _) = post_json(
            &api,
            &cookie,
            "/api/maa/instances/inst-1/tasks/42/pipeline",
            serde_json::json!({ "pipelineOverride": tamper }),
        )
        .await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);

        // Direct invocation of interface-declared or built-in privileged entry is rejected
        for (uri, entry) in [
            ("/api/maa/instances/inst-1/tasks/start", "DeclaredHostNode"),
            ("/api/maa/instances/inst-1/tasks/start", "MXU_LAUNCH"),
            ("/api/maa/instances/inst-1/tasks/run", "MXU_POWER"),
        ] {
            let (status, _) = post_json(
                &api,
                &cookie,
                uri,
                serde_json::json!({
                    "run_id": "run-1",
                    "tasks": [{ "entry": entry, "pipeline_override": "{}" }]
                }),
            )
            .await;
            assert_eq!(
                status,
                StatusCode::UNPROCESSABLE_ENTITY,
                "uri={uri} entry={entry}"
            );
        }

        // Attacker tries duplicate-key parser differential attack on all 3 endpoints
        let dup =
            r#"{"Evil":{"custom_action":"MXU_LAUNCH_ACTION","custom_action":"LogMessageAction"}}"#;
        let (status, _) = post_json(
            &api,
            &cookie,
            "/api/maa/instances/inst-1/tasks/42/pipeline",
            serde_json::json!({ "pipelineOverride": dup }),
        )
        .await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);

        for uri in [
            "/api/maa/instances/inst-1/tasks/start",
            "/api/maa/instances/inst-1/tasks/run",
        ] {
            let (status, _) = post_json(
                &api,
                &cookie,
                uri,
                serde_json::json!({
                    "run_id": "run-1",
                    "tasks": [{ "entry": "MaaPetit_ClaimMail", "pipeline_override": dup }]
                }),
            )
            .await;
            assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "uri={uri}");
        }
    }

    #[tokio::test]
    async fn web_endpoints_allow_legitimate_game_task_overrides_through_sandbox() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../..");
        let data = tempfile::tempdir().unwrap();
        let (api, cookie) = paired_router(&root, data.path()).await;

        let benign_override = serde_json::json!([
            {
                "MaaPetit_CoastalFishing": {
                    "custom_action_param": {
                        "custom_target_catches": 15,
                        "max_duration_minutes": 30
                    }
                }
            },
            {
                "MaaPetit_ShopItemScan": {
                    "custom_action_param": {
                        "steps": [{ "action": "interact" }, { "action": "slow_walk" }]
                    }
                }
            }
        ])
        .to_string();

        // Only host-compiled overrides can pass the guard. A browser may not send
        // even a benign override directly.
        assert!(maapetit_maa::validate_web_task(
            "MaaPetit_CoastalFishing",
            &benign_override,
            &Default::default(),
        )
        .is_ok());
        let (status, _) = post_json(
            &api,
            &cookie,
            "/api/maa/instances/inst-1/tasks/start",
            serde_json::json!({
                "run_id": "nonexistent-run",
                "tasks": [{"entry": "MaaPetit_CoastalFishing", "pipeline_override": &benign_override}]
            }),
        ).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    }
}
