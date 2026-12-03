#!/usr/bin/env python3
"""Photograph a foundation GLB's face while the game's own face driver blinks and talks.

    python3 living/tools/blender/found/live_face.py MIX.glb OUT.png --y HEAD_MIDDLE_M

The asset view opens the file in its bind pose, which is the path that registers the face with
the game's rig. The driver closes the lids for 0.15 s of every 3.7 s, and a photograph takes
about a quarter of a second, so the tool takes a long run of frames that fall all over the
blink's cycle and picks by what they show: the eyes open, and the frame with no eye
white and the least showing between the lids, the lids shut. A second, shorter run with the look-dev Talk act gives the mouth at its
widest. `--y` is the head's middle in metres, which head.py prints as `middle_y`.
The game binary is the one head_sheet.py builds (`.local/head-sheet-target`).
"""

import argparse
import json
import os
from pathlib import Path
import subprocess
import tempfile

import numpy as np
from PIL import Image, ImageDraw, ImageFont

import render_lock

ROOT = Path(__file__).resolve().parents[4]
GAME = ROOT / ".local/head-sheet-target/release/living-game"
SIZE = 420


def capture(glb, y, frames, settle, out, act):
    env = {k: v for k, v in os.environ.items() if not k.startswith(("LIVING_GAME_", "LIVING_VIEW_"))}
    env.update(
        LIVING_GAME_SIZE=f"{SIZE}x{SIZE}", LIVING_GAME_HOUR="11", LIVING_GAME_DAY_MINUTES="0",
        LIVING_GAME_VIEW_SHOTS=",".join(["front"] * frames), LIVING_GAME_VIEW_CLIP="bind",
        LIVING_GAME_VIEW_SETTLE=str(settle), LIVING_GAME_ACT=act, LIVING_GAME_VIEW_PLATE="0",
        LIVING_GAME_VIEW_ORTHO="1", LIVING_GAME_VIEW_ORTHO_M="0.3", LIVING_GAME_VIEW_ORTHO_Y=str(y),
        LIVING_GAME_VIEW=str(glb), LIVING_GAME_VIEW_OUT=str(out), LIVING_GAME_VIEW_HEIGHT="",
        RUST_LOG="warn",
    )
    with render_lock.shared(f"live_face {glb.stem} {act}"):
        subprocess.run([str(GAME)], cwd=ROOT, env=env, check=True, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    return sorted((out / glb.stem).glob("*.png"))


def measure(path):
    """A frame's eye white, what shows between and round the lids (white, iris and lashes), the
    mouth's inside (teeth and dark) and the skin it shows, in pixels."""
    a = np.asarray(Image.open(path).convert("RGB"), dtype=np.int16)
    pale = (a.min(2) > 205) & (a.max(2) - a.min(2) < 30)
    r, g, b = a[..., 0], a[..., 1], a[..., 2]
    dark = (r > 50) & (r < 170) & (g < 80) & (b < 85)
    eyes = pale[: int(SIZE * 0.55)].sum()
    box = np.s_[int(SIZE * 0.58) : int(SIZE * 0.75), int(SIZE * 0.36) : int(SIZE * 0.64)]
    mouth = pale[box].sum() + dark[box].sum()
    skin = (r > 190) & (r - b > 35)
    band = np.s_[int(SIZE * 0.36) : int(SIZE * 0.55), int(SIZE * 0.2) : int(SIZE * 0.8)]
    shown = (~skin[band] & (b[band] <= r[band] + 5)).sum()  # neither skin nor the backdrop
    return int(eyes), int(mouth), int(skin.sum()), int(shown)


def main():
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    p.add_argument("glb", type=Path)
    p.add_argument("output", type=Path)
    p.add_argument("--y", type=float, required=True, help="the head's middle in metres (head.py prints middle_y)")
    p.add_argument("--frames", type=int, default=240, help="frames of the blinking run")
    p.add_argument("--talk-frames", type=int, default=50, help="frames of the talking run")
    p.add_argument("--settle", type=float, default=0.03, help="the view's wait before each frame, seconds")
    a = p.parse_args()
    if not GAME.exists():
        raise SystemExit(f"{GAME} is missing: run head_sheet.py once to build it")
    with tempfile.TemporaryDirectory(dir=ROOT / ".local") as tmp:
        runs = {}
        for act, n in (("idle", a.frames), ("talk", a.talk_frames)):
            frames = capture(a.glb.resolve(), a.y, n, a.settle, Path(tmp) / act, act)
            stats = np.array([measure(f) for f in frames])
            shown = stats[:, 2] > 0.5 * stats[:, 2].max()  # the first frames come before the model
            runs[act] = frames, np.where(shown, stats[:, 0], stats[:, 0].max()), stats[:, 1], shown, np.where(shown, stats[:, 3], stats[:, 3].max())
        frames, white, mouth, shown, eye = runs["idle"]
        rest = int(np.argmax(np.where(shown, white, -1)))
        # shut lids show no white and the least of anything else: an iris still peeps through a
        # blink that is only nearly shut
        blink = int(np.argmin(np.where(white == white.min(), eye, eye.max() + 1)))
        talk_frames, talk_white, talk_mouth, talk_shown, _ = runs["talk"]
        speech = int(np.argmax(np.where(talk_shown & (talk_white >= 0.9 * talk_white.max()), talk_mouth, -1)))
        picks = (
            ("rest", frames[rest], white[rest], mouth[rest]),
            ("blink, lids shut", frames[blink], white[blink], mouth[blink]),
            ("speech, mouth open", talk_frames[speech], talk_white[speech], talk_mouth[speech]),
        )
        font = ImageFont.truetype("/usr/share/fonts/urw-base35/NimbusSans-Regular.otf", 18)
        sheet = Image.new("RGB", (SIZE * 3, SIZE + 34), "#e6e7e5")
        draw = ImageDraw.Draw(sheet)
        for i, (label, frame, _, _) in enumerate(picks):
            sheet.paste(Image.open(frame).convert("RGB"), (i * SIZE, 34))
            draw.text((i * SIZE + 8, 7), f"{a.glb.stem} · live face driver · {label}", font=font, fill="#233037")
        a.output.parent.mkdir(parents=True, exist_ok=True)
        sheet.save(a.output)
        record = {
            "frames": {"idle": len(frames), "talk": len(talk_frames)},
            "picked": {label: {"frame": frame.name, "eye_white_px": int(w), "mouth_inside_px": int(m)} for label, frame, w, m in picks},
            "eye_white_px_open": int(white.max()),
            "eye_shown_px": {"open": int(eye[rest]), "blink": int(eye[blink])},
        }
        a.output.with_suffix(".json").write_text(json.dumps(record, indent=2) + "\n")
        print(json.dumps(record))


if __name__ == "__main__":
    main()
