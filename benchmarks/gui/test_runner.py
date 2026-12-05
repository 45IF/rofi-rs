import unittest
from unittest.mock import patch

from runner import MONOTONIC, SampleError, Trace, wait_for_presentation


class PresentationTests(unittest.TestCase):
    def trace(self):
        trace = Trace(-1, 1_000_000, matched=True)
        trace.observe(["CLOCK", str(MONOTONIC)])
        trace.observe(["COUNTS", "4", "0", "1"])
        return trace

    def frame(self, lead, flags=7, refresh=16_666_388, callback=30_000_000):
        return [
            "FRAME", "4", str(callback + lead), "13", "420", "318", "1",
            str(flags), str(refresh), "123456", str(callback), "eDP-1",
        ]

    def test_accepts_observed_leads_without_changing_presentation_time(self):
        for lead in (102_187, 227_827):
            with self.subTest(lead=lead):
                trace = self.trace()
                trace.observe(self.frame(lead))
                self.assertEqual(trace.frames[0]["ns"], 30_000_000 + lead)
                self.assertEqual(trace.frames[0]["callback_ns"], 30_000_000)
                self.assertEqual(trace.presentation_leads, [dict(serial=4, lead_ns=lead)])

    def test_requires_hardware_clock_completion_and_known_refresh(self):
        for flags, refresh in ((1, 16_666_388), (3, 16_666_388), (5, 16_666_388), (7, 0)):
            with self.subTest(flags=flags, refresh=refresh):
                with self.assertRaisesRegex(SampleError, "limit 0 ns"):
                    self.trace().observe(self.frame(1, flags, refresh))

    def test_bounds_lead_by_fraction_and_absolute_limit(self):
        for refresh, limit in ((16_666_388, 833_319), (33_333_333, 1_000_000)):
            with self.subTest(refresh=refresh):
                self.trace().observe(self.frame(limit, refresh=refresh))
                with self.assertRaisesRegex(SampleError, f"limit {limit} ns"):
                    self.trace().observe(self.frame(limit + 1, refresh=refresh))

    def test_rejects_wrong_clock_and_presample_events(self):
        with self.assertRaisesRegex(SampleError, "differs from CLOCK_MONOTONIC"):
            Trace(-1, 1_000_000).observe(["CLOCK", "0"])
        for event in (self.frame(0, callback=999_999), self.frame(-2, callback=1_000_001)):
            with self.assertRaisesRegex(SampleError, "outside the sample"):
                self.trace().observe(event)

    def test_waits_only_for_a_timestamp_that_has_not_passed(self):
        with patch("runner.now", return_value=30_000_000), patch("runner.time.sleep") as sleep:
            wait_for_presentation(29_900_000)
            sleep.assert_not_called()
            wait_for_presentation(30_227_827)
            sleep.assert_called_once_with(227_827 / 1e9)


if __name__ == "__main__":
    unittest.main()
