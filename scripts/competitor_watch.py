#!/usr/bin/env python3
"""Decide whether any competitor beats this crate in the comparison benchmark.

Each benchmark run writes a TSV file (path from `BENCH_RESULTS`) with the
header `operation	subject	side	nanos	peak_bytes`, where `side` is `ours` or
`competitor`. This script takes the median of every (operation, subject)
over all runs, compares each competitor against our best subject for the
same operation, and exits 1 with a Markdown report when a competitor wins.

A competitor wins when, by more than the margin, it is
  * `both`:   faster AND uses less peak heap (the default rule), or
  * `speed`:  faster, or
  * `memory`: uses less peak heap.
The margin (default 10 %) absorbs shared-runner noise.
"""

import argparse
import csv
import statistics
import sys
from collections import defaultdict
from pathlib import Path


class Sample:
    def __init__(self, side: str):
        self.side = side
        self.nanos: list[int] = []
        self.peaks: list[int] = []

    def add(self, nanos: int, peak: int) -> None:
        self.nanos.append(nanos)
        self.peaks.append(peak)

    def nanos_median(self) -> float:
        return statistics.median(self.nanos)

    def peak_median(self) -> float:
        return statistics.median(self.peaks)


class Board:
    def __init__(self) -> None:
        self.samples: dict[tuple[str, str], Sample] = {}

    def load(self, path: Path) -> None:
        with path.open(newline="") as handle:
            for row in csv.DictReader(handle, delimiter="\t"):
                key = (row["operation"], row["subject"])
                sample = self.samples.setdefault(key, Sample(row["side"]))
                sample.add(int(row["nanos"]), int(row["peak_bytes"]))

    def operations(self) -> dict[str, dict[str, Sample]]:
        grouped: dict[str, dict[str, Sample]] = defaultdict(dict)
        for (operation, subject), sample in self.samples.items():
            grouped[operation][subject] = sample
        return grouped


class Verdict:
    def __init__(self, metric: str, margin: float) -> None:
        self.metric = metric
        self.factor = 1.0 - margin
        self.rows: list[str] = []
        self.losses = 0

    def judge(self, operation: str, subjects: dict[str, Sample]) -> None:
        ours = {name: s for name, s in subjects.items() if s.side == "ours"}
        if not ours:
            return
        best_time = min(s.nanos_median() for s in ours.values())
        best_peak = min(s.peak_median() for s in ours.values())
        for name, sample in sorted(subjects.items()):
            if sample.side == "ours":
                continue
            faster = sample.nanos_median() < best_time * self.factor
            smaller = sample.peak_median() < best_peak * self.factor
            lost = {
                "both": faster and smaller,
                "speed": faster,
                "memory": smaller,
            }[self.metric]
            self.losses += lost
            self.rows.append(
                f"| {operation} | {name} | {sample.nanos_median() / 1e6:.2f} | "
                f"{best_time / 1e6:.2f} | {sample.peak_median() / 2**20:.2f} | "
                f"{best_peak / 2**20:.2f} | {'**LOSS**' if lost else 'win'} |"
            )

    def report(self, runs: int) -> str:
        head = (
            f"Rule: a competitor loses us the operation when it is better by more "
            f"than {round((1 - self.factor) * 100)} % on `{self.metric}` "
            f"(median of {runs} runs).\n\n"
            "| operation | competitor | its ms | our ms | its peak MiB | our peak MiB | result |\n"
            "|---|---|---:|---:|---:|---:|---|\n"
        )
        return head + "\n".join(self.rows) + "\n"


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("results", nargs="+", type=Path)
    parser.add_argument("--metric", choices=["both", "speed", "memory"], default="both")
    parser.add_argument("--margin", type=float, default=0.10)
    parser.add_argument("--report", type=Path, required=True)
    args = parser.parse_args()
    board = Board()
    for path in args.results:
        board.load(path)
    verdict = Verdict(args.metric, args.margin)
    for operation, subjects in sorted(board.operations().items()):
        verdict.judge(operation, subjects)
    if not verdict.rows:
        print("no competitor rows found", file=sys.stderr)
        return 2
    args.report.write_text(verdict.report(len(args.results)))
    print(args.report.read_text())
    return 1 if verdict.losses else 0


if __name__ == "__main__":
    sys.exit(main())
