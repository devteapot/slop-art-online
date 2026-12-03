#!/usr/bin/env python3
"""Exercise the tool exit paths without touching a running server."""
import signal
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path
from types import SimpleNamespace
from unittest.mock import patch

import genesis_fuel
import look_cost
import nav_arena
import trials


class WorldCleanup(unittest.TestCase):
    def test_trial_evidence_failure_still_finishes_world(self):
        inst = object.__new__(trials.Instance)
        with tempfile.TemporaryDirectory() as folder:
            inst.__dict__.update(published=True, db="verify-test", dir=Path(folder),
                                 database_identity="id", world_epoch=123, shared={"token": "token"},
                                 opts=SimpleNamespace(keep_db=False), trial={}, outage_since=None, status="done")
            with (patch.object(inst, "setup"), patch.object(inst, "loop"),
                  patch.object(inst, "stop_mind"), patch.object(inst, "save", side_effect=[OSError("disk"), None]),
                  patch.object(inst, "log"), patch.object(trials.trial_archive, "finish", return_value="archive") as finish):
                with self.assertRaisesRegex(OSError, "disk"):
                    inst.run()
            self.assertFalse(inst.published)
            finish.assert_called_once_with(inst.dir, trials.URL, trials.CONTAINER, inst.db, "id",
                                           "token", delete=True, archive_commitlog=True, expected_epoch=123)

    def test_genesis_publish_interrupt_deletes(self):
        args = ["genesis_fuel", "--seed", "island", "--wasm", "step.wasm"]
        published = []

        def interrupt_during_publish(*_args, start_new_session):
            self.assertTrue(start_new_session)
            signal.raise_signal(signal.SIGINT)
            published.append(True)  # Simulate the server finishing after Ctrl-C.

        def delete_after_publish(_):
            self.assertEqual(published, [True])

        with (patch.object(sys, "argv", args), patch.object(look_cost, "stdb", side_effect=interrupt_during_publish),
              patch.object(look_cost, "delete_world", side_effect=delete_after_publish) as delete):
            with self.assertRaises(KeyboardInterrupt):
                genesis_fuel.main()
        delete.assert_called_once()
        self.assertTrue(delete.call_args.args[0].startswith("verify-lookcost-gfuel-island-"))

    def test_look_evidence_failure_deletes(self):
        with tempfile.TemporaryDirectory() as folder:
            args = ["look_cost", "--label", "test", "--wasm", "test.wasm", "--load", "unused", "--out", folder]
            with (patch.object(sys, "argv", args), patch.object(look_cost, "stdb", side_effect=RuntimeError("publish")),
                  patch.object(Path, "write_text", side_effect=OSError("disk")),
                  patch.object(look_cost, "delete_world") as delete):
                with self.assertRaisesRegex(OSError, "disk"):
                    look_cost.main()
        delete.assert_called_once()
        self.assertTrue(delete.call_args.args[0].startswith("verify-lookcost-test-"))

    def test_nav_pauses_even_when_loading_world_fails(self):
        scene = SimpleNamespace(db="verify-core-nav-test")
        def call(reducer, value, *, check):
            self.assertEqual((reducer, value), ("set_paused", True))
            scene.paused = True
            return subprocess.CompletedProcess([], 0)
        def command(*args, check):
            self.assertEqual(args[-1], "SELECT paused FROM world")
            return subprocess.CompletedProcess([], 0, stdout=str(scene.paused).lower())
        scene.call, scene.command, scene.paused = call, command, False
        with (patch.object(nav_arena.scenes, "Scene", return_value=scene),
              patch.object(nav_arena, "World", side_effect=KeyboardInterrupt)):
            with self.assertRaises(KeyboardInterrupt), nav_arena.paused_on_exit("core-nav-test"):
                self.fail("world load unexpectedly succeeded")
        self.assertTrue(scene.paused)


if __name__ == "__main__":
    unittest.main()
