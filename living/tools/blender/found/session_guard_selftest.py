#!/usr/bin/env python3
"""Dry-run the staged session guard through its CLI with a fake clock."""

import json
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest


GUARD = Path(__file__).with_name("session_guard.py")


class SessionGuardTest(unittest.TestCase):
    def setUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.directory = Path(directory.name) / "session"

    def command(self, cmd, *options, now=1000, code=0, contains=""):
        result = subprocess.run(
            [sys.executable, str(GUARD), cmd, "--dir", str(self.directory),
             "--now", str(now), *options],
            capture_output=True, text=True,
        )
        output = result.stdout + result.stderr
        self.assertEqual(result.returncode, code, output)
        self.assertIn(contains, output)

    def start(self, *options):
        self.command("start", "--hours", "12", "--stages", "head,hair,body,clothing", *options)

    def state(self):
        return json.loads((self.directory / "session.json").read_text())

    def record(self, score, **expected):
        self.command("record", "--score", str(score), **expected)

    def test_wall_clock(self):
        self.start()
        self.command("check", now=44199.999, contains="Current stage: head")
        self.command("check", now=44200, code=1, contains="wall clock")
        self.command("check", now=44201, code=1, contains="wall clock")
        self.record(30, now=44201)
        self.command("status", now=44202, contains="Wall clock limit: reached")

    def test_no_session_iteration_cap(self):
        self.start()
        for score in range(10):
            self.command("check")
            self.record(score)
        self.command("check", contains="Current stage: head")
        self.command("status", contains="Iterations: 10")

    def test_optional_iteration_cap_advances_each_stage(self):
        self.start("--max-iters", "2")
        self.record(1, contains="Current stage: head")
        self.record(2, contains="Current stage: hair")
        self.command("check", contains="Current stage: hair")
        self.record(1, contains="Current stage: hair")
        self.record(2, contains="Current stage: body")
        self.assertEqual(self.state()["stage_history"][0]["outcome"], "iteration limit reached")

    def test_ties_and_first_two_scores(self):
        self.start()
        for _ in range(2):
            self.record(30, contains="Current stage: head")
            self.command("check", contains="Current stage: head")
        self.record(30, now=1010, contains="Current stage: hair")
        self.command("check", contains="Current stage: hair")
        self.command("status", contains="Best score: none")
        self.record(1)
        self.record(1, contains="Current stage: hair")
        self.assertEqual(self.state()["stage_history"], [dict(
            stage="head", outcome="stalled", ended_at=1010, note="",
            scores=[dict(score=30, note="", recorded_at=t) for t in (1000, 1000, 1010)],
        )])
        self.command("status", contains='"outcome": "stalled"')

    def test_gain_resets_streak_and_prior_best_matters(self):
        self.start()
        for score in (30, 29, 31, 28):
            self.record(score, contains="Current stage: head")
        self.command("status", contains="Best score: 31")
        self.record(29, contains="Current stage: hair")

    def test_pass_stage_and_finish_session(self):
        self.start()
        for stage, next_stage in (("head", "hair"), ("hair", "body"),
                                  ("body", "clothing"), ("clothing", "none")):
            self.command("check", contains=f"Current stage: {stage}")
            self.record(30)
            self.command("pass-stage", "--note", f"{stage} approved",
                         now=1020, contains=f"Current stage: {next_stage}")
        self.command("check", code=1, contains="all stages finished")
        self.record(40, code=1, contains="all stages finished")
        history = self.state()["stage_history"]
        self.assertEqual(history, [
            dict(stage=stage, outcome="passed", ended_at=1020, note=f"{stage} approved",
                 scores=[dict(score=30, note="", recorded_at=1000)])
            for stage in ("head", "hair", "body", "clothing")
        ])

    def test_old_state_is_single_stage(self):
        self.directory.mkdir()
        scores = [dict(score=25, note="legacy", recorded_at=1010)]
        (self.directory / "session.json").write_text(json.dumps(
            dict(started_at=1000, hours=2, max_iters=6, scores=scores),
        ))
        self.command("status", contains="Best score: 25")
        self.command("check", contains="Current stage: head")
        self.command("pass-stage", now=1030, contains="all stages finished")
        self.command("check", code=1, contains="all stages finished")
        self.assertEqual(self.state()["stages"], ["head"])
        self.assertEqual(self.state()["stage_history"][0]["scores"], scores)

    def test_errors_and_persisted_note(self):
        self.command("check", code=2, contains="run start first")
        self.command("start", "--hours", "0", code=2, contains="positive")
        self.command("start", "--hours", "0.5", "--max-iters", "4")
        self.command("start", code=2, contains="already started")
        self.command("record", "--score", "nan", code=2, contains="finite")
        self.command("record", "--score", "24.5", "--note", "first sheet")
        self.command("status", contains="Iterations: 1 / 4")
        state = json.loads((self.directory / "session.json").read_text())
        self.assertEqual(state["scores"], [dict(score=24.5, note="first sheet", recorded_at=1000)])
        self.command("check", now=2799, code=0)
        self.command("check", now=2800, code=1, contains="wall clock")


if __name__ == "__main__":
    unittest.main(verbosity=2)
