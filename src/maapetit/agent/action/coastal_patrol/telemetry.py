from __future__ import annotations


def _build_coastal_tracker_meta(
    *,
    target_quality: str,
    cast_strategy_key: str,
    maa_task_id: int | None,
    motion_lead: bool,
    adaptive_predict: bool,
) -> dict[str, object]:
    meta: dict[str, object] = {
        "target_quality": target_quality,
        "cast_strategy": cast_strategy_key,
        "maa_task_id": maa_task_id,
    }
    if cast_strategy_key == "adaptive_flick":
        meta["motion_lead"] = motion_lead
    elif cast_strategy_key == "independent_reticle":
        meta["cast_aim_adaptive_predict"] = adaptive_predict
    return meta
