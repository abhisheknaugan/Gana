import json
import unittest

from compare_viewport_profiles import compare, read_profile


def record(**changes):
    value = dict(version=1, scene="mixed_grid_v1", view="overview", width=100,
                 height=80, device="test", cpu_p50_ms=1, cpu_p95_ms=2,
                 frame_p50_ms=3, frame_p95_ms=4, gpu=None)
    value.update(changes)
    return value


def log(value):
    return "noise\nGANA_PROFILE " + json.dumps(value)


class ProfileTests(unittest.TestCase):
    def test_compare_and_reject_incompatible(self):
        a = read_profile(log(record()))
        b = read_profile(log(record(frame_p50_ms=4)))
        self.assertIn(("overview", "frame_p50_ms", 3, 4), compare(a, b))
        with self.assertRaises(ValueError):
            compare(a, read_profile(log(record(device="other"))))

    def test_reject_missing_duplicate_and_invalid(self):
        for text in ("", log(record()) + "\n" + log(record()),
                     log(record(cpu_p50_ms=-1))):
            with self.assertRaises(ValueError):
                read_profile(text)


if __name__ == "__main__":
    unittest.main()
