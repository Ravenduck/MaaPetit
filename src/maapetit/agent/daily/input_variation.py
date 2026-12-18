"""Bounded variations for ordinary UI actions in normalized game coordinates."""
from random import triangular

from maapetit.agent.game_view import REFERENCE_SIZE


def _near_center(start: int, size: int) -> int:
    radius = min(6, (size - 1) // 4)
    return start + size // 2 + round(triangular(-radius, radius, 0))


def point_in_box(box: tuple[int, int, int, int]) -> tuple[int, int] | None:
    """Pick a point near the center of the visible part of a recognized target."""
    x, y, w, h = box
    left, top = max(0, x), max(0, y)
    right, bottom = min(REFERENCE_SIZE[0], x + w), min(REFERENCE_SIZE[1], y + h)
    if left >= right or top >= bottom:
        return None
    return _near_center(left, right - left), _near_center(top, bottom - top)


def post_action_delay(seconds: float) -> float:
    """Keep fast inputs exact and allow a short extra pause after UI settling."""
    if seconds < 0.2:
        return seconds
    return seconds + triangular(0, min(0.06, seconds * 0.10), 0)


def swipe_duration_ms(requested_ms: int) -> int:
    nominal = max(80, min(1500, int(requested_ms)))
    return round(triangular(max(80, nominal * 0.92), min(1500, nominal * 1.08), nominal))
