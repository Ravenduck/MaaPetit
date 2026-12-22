from __future__ import annotations

from collections import Counter
from typing import Any
from maapetit.agent.daily.runtime import Runtime
from maapetit.agent.fishing_stats import FishingSessionTracker
from .state import _SessionCounters


def _inland_stop_code(counters: _SessionCounters, stopped: bool) -> str:
    if stopped:
        return "stopped"
    if counters.eat_metrics.blocked:
        return counters.eat_metrics.stop_code
    if counters.telemetry_stop_reason:
        return counters.telemetry_stop_reason
    if counters.eat_metrics.failure or counters.stop_reason == "联机生机值已耗尽":
        return "stamina_exhausted"
    return "user_goal" if counters.stop_reason else "completed"


def _finish_inland_tracker(
    runtime: Runtime,
    tracker: FishingSessionTracker,
    counters: _SessionCounters,
    harvest_counts: Counter[str],
) -> None:
    finish_status = (
        "stopped"
        if runtime.stopped or counters.bank_failed or counters.stop_reason in ("手动停止", "丢失白线")
        else (
            "interrupted"
            if counters.eat_metrics.blocked or counters.telemetry_stop_reason in ("overlay_blocked", "network_disconnected")
            else "completed"
        )
    )
    tracker.finish(
        status=finish_status,
        stop_reason=counters.stop_reason,
        casts=counters.casts,
        catches=counters.catches,
        gold_catches=counters.gold_catches,
        eats=counters.eats,
        escaped=counters.escaped,
        timeouts=counters.misses,
        fish=harvest_counts,
    )


def _build_inland_tracker_meta(
    *,
    target_quality: str,
    cast_strategy_key: str,
    route_end_mode: str,
    patrol_strategy: str,
    active_line_model: str,
    patrol_profile: str,
    maa_task_id: int | None,
    knock_sound_gate: bool,
    motion_lead: bool,
    adaptive_predict: bool,
) -> dict[str, Any]:
    meta: dict[str, Any] = {
        "target_quality": target_quality,
        "cast_strategy": cast_strategy_key,
        "route_end_mode": route_end_mode,
        "patrol_strategy": patrol_strategy,
        "knock_sound_gate": knock_sound_gate,
        "line_model": active_line_model,
        "patrol_profile": patrol_profile,
        "maa_task_id": maa_task_id,
    }
    if cast_strategy_key == "adaptive_flick":
        meta["motion_lead"] = motion_lead
    elif cast_strategy_key == "independent_reticle":
        meta["cast_aim_adaptive_predict"] = adaptive_predict
    return meta
