# SPDX-License-Identifier: GPL-3.0-or-later
"""DuoPlayer nodes for ComfyUI.

DuoPlayer (https://github.com/WhiteWh/DuoPlayer) is a Windows video player for reviewing
animation: two versions side by side or overlaid, comments drawn on frame ranges. These nodes
talk to it through duo.exe, its command line, which comes with it:

* Send to DuoPlayer: saves the frames as the next version (NAME_v1.mp4, NAME_v2.mp4...) and shows
  it in DuoPlayer, next to the version before it;
* DuoPlayer Comments: the person's comments as text, and the frame a comment is on with its
  drawing, to feed the next generation.
"""

import json
import os
import re
import shutil
import subprocess
import tempfile
from fractions import Fraction

import numpy as np

try:
    import folder_paths  # ComfyUI
except ImportError:  # outside ComfyUI (tests)
    folder_paths = None

IMAGE_EXT = {".png", ".jpg", ".jpeg", ".bmp", ".tif", ".tiff", ".exr", ".webp"}
VIDEO_EXT = {".mp4", ".mov", ".mkv", ".avi", ".webm"}


class DuoError(Exception):
    pass


def find_duo():
    """duo.exe: DUO_EXE, else where DuoPlayer last ran from, else on PATH."""
    env = os.environ.get("DUO_EXE")
    if env and os.path.isfile(env):
        return env
    appdata = os.environ.get("APPDATA")
    if appdata:
        try:
            with open(os.path.join(appdata, "DuoPlayer", "location.json"), encoding="utf-8") as f:
                loc = json.load(f)
            for path in (loc.get("duo"), os.path.join(os.path.dirname(loc.get("app") or ""), "duo.exe")):
                if path and os.path.isfile(path):
                    return path
        except (OSError, ValueError):
            pass
    return shutil.which("duo")


def duo(*args, timeout=40):
    exe = find_duo()
    if not exe:
        raise DuoError("duo.exe not found: start DuoPlayer once (or set DUO_EXE)")
    flags = 0x08000000 if os.name == "nt" else 0  # CREATE_NO_WINDOW
    try:
        r = subprocess.run([exe, *args], capture_output=True, text=True, encoding="utf-8", errors="replace", timeout=timeout, creationflags=flags)
    except (OSError, subprocess.TimeoutExpired) as e:
        raise DuoError(f"duo.exe: {e}") from e
    if r.returncode != 0:
        raise DuoError((r.stderr or r.stdout).strip() or f"duo.exe failed ({r.returncode})")
    return r.stdout


def duo_json(*args, **kw):
    out = duo(*args, **kw)
    try:
        return json.loads(out)
    except ValueError as e:
        raise DuoError(f"duo.exe: not JSON: {out[:200]}") from e


# ---------------------------------------------------------------------------
# Names (as DuoPlayer reads them)
# ---------------------------------------------------------------------------

def shot_of(path):
    """(folder, name) of the shot a file is of: walk_v2.mp4, walk_v2_0001.png, walk.mp4 → walk."""
    folder, name = os.path.split(os.path.normpath(path))
    stem, ext = os.path.splitext(name)
    if ext.lower() in IMAGE_EXT:
        m = re.search(r"(\d+)$", stem)
        if m and not re.search(r"(^|[_\-. ])[vV]$", stem[: m.start()]):
            stem = stem[: m.start()].rstrip("_-. ")
            if not stem:
                folder, stem = os.path.split(folder)
    m = re.match(r"^(.*?)[_\-. ][vV]\d{1,6}$", stem)
    if m and m.group(1):
        stem = m.group(1)
    return os.path.normcase(folder), stem.lower()


def safe_name(name):
    name = re.sub(r'[<>:"/\\|?*\x00-\x1f]', "_", (name or "").strip()).strip(" .")
    # A trailing version is ours to number.
    return re.sub(r"[_\-. ][vV]\d{1,6}$", "", name) or "comfy"


def next_version(folder, name):
    """The number of the next version of `name` in `folder`: one past the highest there."""
    taken = 0
    pattern = re.compile(re.escape(name) + r"(?:[_\-. ][vV](\d{1,6}))?(?:_\d+)?$", re.IGNORECASE)
    try:
        entries = os.listdir(folder)
    except OSError:
        entries = []
    for e in entries:
        stem, ext = os.path.splitext(e)
        if ext.lower() not in IMAGE_EXT | VIDEO_EXT:
            continue
        m = pattern.match(stem)
        if m:
            taken = max(taken, int(m.group(1) or 1))
    return taken + 1


def send(path, author="ComfyUI"):
    """Shows `path` in DuoPlayer: the next version of the shot on screen, or opened."""
    try:
        state = duo_json("status", timeout=10)
    except DuoError:
        state = None
    if state is None:
        duo("open", path, timeout=60)
        return f"opened in DuoPlayer: {os.path.basename(path)}"
    mine = shot_of(path)
    shown = [v.get("path") for v in state.get("videos") or [] if v.get("path")]
    if any(shot_of(p) == mine for p in shown):
        out = duo_json("version", path, "--author", author)
        return f"added to DuoPlayer as {out.get('version', 'a new version')}"
    folder = state.get("folder")
    if folder and os.path.normcase(os.path.abspath(path)).startswith(os.path.normcase(os.path.abspath(folder)) + os.sep):
        return f"DuoPlayer picks it up in the review folder: {os.path.basename(path)}"
    duo("open", path, timeout=60)
    return f"opened in DuoPlayer: {os.path.basename(path)}"


# ---------------------------------------------------------------------------
# Writing
# ---------------------------------------------------------------------------

def to_uint8(images):
    """IMAGE (torch [B,H,W,C] floats 0..1, or numpy) → numpy uint8 [B,H,W,3]."""
    if hasattr(images, "detach"):
        images = images.detach().cpu().float().numpy()
    a = np.asarray(images, dtype=np.float32)
    if a.ndim == 3:
        a = a[None]
    if a.shape[-1] == 1:
        a = np.repeat(a, 3, axis=-1)
    a = a[..., :3]
    return (np.clip(a, 0.0, 1.0) * 255.0 + 0.5).astype(np.uint8)


def write_png(folder, stem, frames):
    from PIL import Image

    paths = []
    for i, f in enumerate(frames):
        p = os.path.join(folder, f"{stem}_{i + 1:04d}.png")
        Image.fromarray(f).save(p, compress_level=4)
        paths.append(p)
    return paths[0]


def write_mp4(path, frames, fps, audio=None):
    """H.264 MP4 (and AAC when there is sound), through PyAV, which ComfyUI comes with."""
    import av

    h, w = frames.shape[1:3]
    # 4:2:0 wants even sizes: repeat the last row or column.
    if h % 2 or w % 2:
        frames = np.pad(frames, ((0, 0), (0, h % 2), (0, w % 2), (0, 0)), mode="edge")
        h, w = frames.shape[1:3]
    rate = Fraction(round(fps * 1000), 1000)
    with av.open(path, mode="w") as out:
        vs = out.add_stream("h264", rate=rate)
        vs.width, vs.height = w, h
        vs.pix_fmt = "yuv420p"
        vs.options = {"crf": "17"}
        as_ = None
        if audio is not None:
            sr = int(audio["sample_rate"])
            wave = audio["waveform"]
            if hasattr(wave, "detach"):
                wave = wave.detach().cpu().float().numpy()
            wave = np.asarray(wave, dtype=np.float32)
            wave = wave[0] if wave.ndim == 3 else wave  # [channels, samples]
            channels = 2 if wave.shape[0] >= 2 else 1
            wave = np.ascontiguousarray(wave[:channels])
            as_ = out.add_stream("aac", rate=sr)
            as_.layout = "stereo" if channels == 2 else "mono"
        for f in frames:
            for packet in vs.encode(av.VideoFrame.from_ndarray(f, format="rgb24")):
                out.mux(packet)
        for packet in vs.encode(None):
            out.mux(packet)
        if as_ is not None:
            step = 1024
            for start in range(0, wave.shape[1], step):
                chunk = np.ascontiguousarray(wave[:, start:start + step])
                af = av.AudioFrame.from_ndarray(chunk, format="fltp", layout=as_.layout.name)
                af.sample_rate = sr
                af.pts = start
                for packet in as_.encode(af):
                    out.mux(packet)
            for packet in as_.encode(None):
                out.mux(packet)
    return path


def output_folder(folder):
    if folder:
        return folder if os.path.isabs(folder) or folder_paths is None else os.path.join(folder_paths.get_output_directory(), folder)
    base = folder_paths.get_output_directory() if folder_paths else os.getcwd()
    return os.path.join(base, "duoplayer")


# ---------------------------------------------------------------------------
# Nodes
# ---------------------------------------------------------------------------

class SendToDuoPlayer:
    """Saves the frames as the next version of a shot and shows it in DuoPlayer."""

    @classmethod
    def INPUT_TYPES(cls):
        return {
            "required": {
                "images": ("IMAGE",),
                "name": ("STRING", {"default": "shot", "tooltip": "Shot name: files are NAME_v1, NAME_v2..."}),
                "fps": ("FLOAT", {"default": 24.0, "min": 1.0, "max": 240.0, "step": 0.001}),
                "format": (["mp4", "png sequence"], {"default": "mp4"}),
            },
            "optional": {
                "audio": ("AUDIO",),
                "folder": ("STRING", {"default": "", "tooltip": "Where to save; empty: output/duoplayer. Open it in DuoPlayer as a review folder to see every shot"}),
                "send": ("BOOLEAN", {"default": True, "tooltip": "Show it in DuoPlayer (else only save)"}),
            },
        }

    RETURN_TYPES = ("STRING",)
    RETURN_NAMES = ("path",)
    FUNCTION = "run"
    OUTPUT_NODE = True
    CATEGORY = "DuoPlayer"
    DESCRIPTION = "Saves the frames as the next version (NAME_v2...) and shows it in DuoPlayer next to the one before."

    def run(self, images, name, fps, format, audio=None, folder="", send=True):
        frames = to_uint8(images)
        out_dir = output_folder(folder)
        os.makedirs(out_dir, exist_ok=True)
        stem = safe_name(name)
        n = next_version(out_dir, stem)
        if format == "mp4":
            try:
                path = write_mp4(os.path.join(out_dir, f"{stem}_v{n}.mp4"), frames, fps, audio)
            except ImportError:
                path = write_png(out_dir, f"{stem}_v{n}", frames)
        else:
            path = write_png(out_dir, f"{stem}_v{n}", frames)
        msg = f"saved {path}"
        if send:
            try:
                msg = send_path(path)
            except DuoError as e:
                msg = f"saved {os.path.basename(path)}; DuoPlayer: {e}"
        print(f"[DuoPlayer] {msg}")
        return {"ui": {"text": [msg]}, "result": (path,)}


send_path = send


class DuoPlayerComments:
    """The comments in DuoPlayer: as text, and the frame of one with its drawing."""

    @classmethod
    def INPUT_TYPES(cls):
        return {
            "required": {
                "only_open": ("BOOLEAN", {"default": True, "tooltip": "Only the comments still to fix"}),
                "index": ("INT", {"default": 0, "min": 0, "max": 9999, "tooltip": "0: all comments as text, the first one's frame; N: comment N"}),
            },
        }

    RETURN_TYPES = ("STRING", "IMAGE", "INT", "INT")
    RETURN_NAMES = ("text", "frame", "start", "end")
    FUNCTION = "run"
    CATEGORY = "DuoPlayer"
    DESCRIPTION = "Reads the person's comments from DuoPlayer: their text, and the frame a comment is on with its drawing."

    @classmethod
    def IS_CHANGED(cls, **_):
        return float("nan")  # the comments change outside the graph: read them every time

    def run(self, only_open, index):
        import torch

        data = duo_json("comments", timeout=15)
        comments = [c for c in data.get("comments") or [] if not only_open or c.get("status") == "open"]

        def line(c):
            a, b = (c.get("frames") or [0, 0])[:2]
            where = f"frames {a}-{b}" if a != b else f"frame {a}"
            return f"{c.get('version') or c.get('video') or ''} {where}: {(c.get('text') or c.get('name') or '').strip()}".strip()

        if not comments:
            return ("", torch.zeros((1, 64, 64, 3)), 0, 0)
        chosen = comments[min(index, len(comments)) - 1] if index > 0 else comments[0]
        text = line(chosen) if index > 0 else "\n".join(line(c) for c in comments)
        with tempfile.TemporaryDirectory() as tmp:
            png = os.path.join(tmp, "shot.png")
            duo("shot", "--comment", str(chosen["id"]), "--out", png, timeout=30)
            from PIL import Image

            img = np.asarray(Image.open(png).convert("RGB"), dtype=np.float32) / 255.0
        a, b = (chosen.get("frames") or [0, 0])[:2]
        return (text, torch.from_numpy(img)[None], int(a), int(b))


NODE_CLASS_MAPPINGS = {"SendToDuoPlayer": SendToDuoPlayer, "DuoPlayerComments": DuoPlayerComments}
NODE_DISPLAY_NAME_MAPPINGS = {"SendToDuoPlayer": "Send to DuoPlayer", "DuoPlayerComments": "DuoPlayer Comments"}
