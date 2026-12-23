import json
import unittest

from extract_benchmark import extract


class ExtractTests(unittest.TestCase):
    def test_extracts_and_validates_a_single_record(self):
        data = {"workload": {"scene": "cubes"}, "metrics": {
            "frame": {"value": 2.5, "unit": "ms", "direction": "lower"}
        }}
        line = "GANA_BENCH " + json.dumps(data)
        self.assertEqual(extract("startup\n" + line + "\ndone"), data)
        for text in ("", line + "\n" + line, "GANA_BENCH {}",
                     line.replace("2.5", "NaN")):
            with self.assertRaises(ValueError):
                extract(text)


if __name__ == "__main__":
    unittest.main()
