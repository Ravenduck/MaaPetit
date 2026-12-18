from types import SimpleNamespace
import unittest
from unittest.mock import Mock, patch

from maapetit.agent.daily.exploration import Exploration
from maapetit.agent.daily.input_variation import point_in_box, post_action_delay, swipe_duration_ms
from maapetit.agent.daily.runtime import Runtime


class TestInputVariation(unittest.TestCase):
    def test_sampling_extremes(self):
        for index, point, duration, delay in (
            (0, (114, 124), 230, 0.4),
            (1, (126, 132), 270, 0.44),
        ):
            with self.subTest(index=index), patch(
                "maapetit.agent.daily.input_variation.triangular", side_effect=lambda *args: args[index]
            ):
                self.assertEqual(point_in_box((100, 120, 40, 17)), point)
                self.assertEqual(swipe_duration_ms(250), duration)
                self.assertGreaterEqual(swipe_duration_ms(10), 80)
                self.assertLessEqual(swipe_duration_ms(2000), 1500)
                self.assertAlmostEqual(post_action_delay(0.4), delay)
                self.assertLessEqual(post_action_delay(2), 2.06)

    def test_fast_actions_keep_the_requested_delay(self):
        with patch("maapetit.agent.daily.input_variation.triangular") as sample:
            for seconds in (0, 0.02, 0.08, 0.18):
                self.assertEqual(post_action_delay(seconds), seconds)
            sample.assert_not_called()

    def test_daily_and_dialogue_click_only_visible_targets(self):
        controller = Mock()
        controller.post_click.return_value.wait.return_value.succeeded = True
        context = SimpleNamespace(get_node_data=lambda _: {}, tasker=SimpleNamespace(controller=controller, stopping=False))
        daily = Runtime(context)
        assist = Exploration(context)
        adapter = Mock()
        adapter.click_window_pos.return_value = True

        # A partially visible box leaves exactly one clickable pixel.
        box = (1279, 719, 40, 17)
        self.assertTrue(daily.click_box(box, post_delay=0))
        self.assertTrue(assist._click_choice(adapter, box, foreground=False))
        for invalid in ((1280, 25, 4, 4), (40, 50, 0, 12), (-6, 6, 4, 4)):
            self.assertFalse(daily.click_box(invalid, post_delay=0))
            self.assertFalse(assist._click_choice(adapter, invalid, foreground=False))
        controller.post_click.assert_called_once_with(1279, 719)
        adapter.click_window_pos.assert_called_once_with(
            1279, 719, assist._assist_pause, seconds=0.05, ref_size=(1280, 720)
        )
