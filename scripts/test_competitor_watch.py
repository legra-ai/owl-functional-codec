"""The competitor-watch verdict fails only when a competitor wins."""
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest

SCRIPT = Path(__file__).resolve().parent / "competitor_watch.py"
HEADER = "operation\tsubject\tside\tnanos\tpeak_bytes\n"


class CompetitorWatchTests(unittest.TestCase):
    def judge(self, rows: str, *flags: str) -> int:
        with tempfile.TemporaryDirectory() as directory:
            results = Path(directory) / "run.tsv"
            results.write_text(HEADER + rows)
            report = Path(directory) / "report.md"
            return subprocess.run(
                [sys.executable, str(SCRIPT), str(results), "--report", str(report), *flags],
                capture_output=True,
                check=False,
            ).returncode

    def test_we_win(self):
        rows = "read\tours\tours\t100\t100\nread\trival\tcompetitor\t200\t50\n"
        self.assertEqual(self.judge(rows), 0)

    def test_competitor_wins_on_both(self):
        rows = "read\tours\tours\t100\t100\nread\trival\tcompetitor\t50\t50\n"
        self.assertEqual(self.judge(rows), 1)

    def test_speed_metric(self):
        rows = "read\tours\tours\t100\t100\nread\trival\tcompetitor\t50\t500\n"
        self.assertEqual(self.judge(rows, "--metric", "speed"), 1)
        self.assertEqual(self.judge(rows), 0)

    def test_no_competitors_is_an_error(self):
        self.assertEqual(self.judge("read\tours\tours\t100\t100\n"), 2)


if __name__ == "__main__":
    unittest.main()
