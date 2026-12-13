# SPDX-License-Identifier: GPL-3.0-or-later
"""DuoPlayer Review: renders go to DuoPlayer, its comments come back as timeline markers.

DuoPlayer (https://github.com/WhiteWh/DuoPlayer) is a video player for reviewing animation:
two versions side by side or overlaid, comments drawn on frame ranges. This add-on talks to it
through duo.exe, its command line, which comes with it:

* after an animation render, the render is shown in DuoPlayer: as the next version of the
  shot on screen (B next to the one before as A), or opened;
* "Render Next Version" renders with _v2, _v3... in the output path;
* "Import Comments" puts the comments of the videos on screen on the timeline as markers.
"""

import json
import os
import re
import shutil
import subprocess

import bpy
from bpy.app.handlers import persistent
from bpy.props import BoolProperty, EnumProperty, StringProperty

# Marker names made from comments start with this, to tell them from the others.
MARKER = "DP "
IMAGE_EXT = {".png", ".jpg", ".jpeg", ".bmp", ".tif", ".tiff", ".exr", ".webp"}
VERSION = re.compile(r"(?<=[_\-. ])[vV](\d{1,6})(?=$|[_\-. #/\\])")


class DuoError(Exception):
    pass


def prefs(context=None):
    context = context or bpy.context
    addon = context.preferences.addons.get(__package__)
    return addon.preferences if addon else None


def find_duo(context=None):
    """duo.exe: as set in the preferences or DUO_EXE, else where DuoPlayer last ran from, else on
    PATH."""
    env = os.environ.get("DUO_EXE")
    if env and os.path.isfile(env):
        return env
    p = prefs(context)
    if p and p.duo_path:
        path = bpy.path.abspath(p.duo_path)
        if os.path.isdir(path):
            path = os.path.join(path, "duo.exe")
        if os.path.isfile(path):
            return path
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
    """Runs duo.exe; its output (JSON for most commands)."""
    exe = find_duo()
    if not exe:
        raise DuoError("duo.exe not found: start DuoPlayer once, or set its folder in the add-on preferences")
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


def running():
    """DuoPlayer's state, or None if it is not running (or not reachable)."""
    try:
        return duo_json("status", timeout=10)
    except DuoError:
        return None


# ---------------------------------------------------------------------------
# Names: which renders are versions of the same shot (as DuoPlayer sees it)
# ---------------------------------------------------------------------------

def _split_frame(stem):
    """("walk_", "0012") of "walk_0012"; the number is empty for a version ("walk_v2")."""
    m = re.search(r"(\d+|#+)$", stem)
    if not m:
        return stem, ""
    head = stem[: m.start()]
    if re.search(r"(^|[_\-. ])[vV]$", head):
        return stem, ""
    return head, m.group(1)


def shot_of(path):
    """(folder, name) of the shot a render is of: walk_v2.mp4, walk_v2_0001.png, walk_v2/0001.png
    and walk_0001-0048.mp4 are all of "walk"."""
    folder, name = os.path.split(os.path.normpath(path))
    stem, ext = os.path.splitext(name)
    if ext.lower() in IMAGE_EXT:
        head, num = _split_frame(stem)
        if num:
            stem = head.rstrip("_-. ")
            if not stem:
                folder, stem = os.path.split(folder)
    else:
        m = re.match(r"^(.*?)(\d{4,})-(\d{4,})$", stem)
        if m and len(m.group(2)) >= len(m.group(3)):
            stem = (m.group(1) + m.group(2)[: len(m.group(2)) - len(m.group(3))]).rstrip("_-. ")
    m = re.match(r"^(.*?)[_\-. ][vV]\d{1,6}$", stem)
    if m and m.group(1):
        stem = m.group(1)
    return os.path.normcase(folder), stem.lower()


def render_path(scene):
    """The file the last animation render of `scene` wrote first: the video, or the first frame."""
    return bpy.path.abspath(scene.render.frame_path(frame=scene.frame_start))


def _cut(path):
    """(head with its separator, last part). By hand: os.path takes Blender's // for a network path."""
    i = max(path.rfind("/"), path.rfind("\\"))
    return path[: i + 1], path[i + 1:]


def _versioned(name):
    """"shot_v2_" of "shot_", "shot_v2.mp4" of "shot.mp4"; None for a name of digits or #."""
    stem, ext = os.path.splitext(name)
    if ext.lower() not in IMAGE_EXT | {".mp4", ".mov", ".mkv", ".avi", ".webm"}:
        stem, ext = name, ""
    base = stem.rstrip("#").rstrip("_-. ")
    if not base:
        return None
    return base + "_v2" + stem[len(base):] + ext


def next_version_path(path):
    """`path` with its version number one up (_v2 → _v3); with _v2 added when it has none."""
    found = list(VERSION.finditer(path))
    if found:
        m = found[-1]
        n = int(m.group(1)) + 1
        return path[: m.start(1)] + str(n).zfill(len(m.group(1))) + path[m.end(1):]
    head, tail = _cut(path)
    new = _versioned(tail) if tail else None
    if new is not None:
        return head + new
    # A folder of frames (//render/shot/), or frames named by number only (//render/####.png):
    # the folder gets the version.
    up, folder = _cut(head[:-1])
    return up + (_versioned(folder) or folder + "_v2") + head[-1:] + tail


# ---------------------------------------------------------------------------
# Sending a render
# ---------------------------------------------------------------------------

def send(path, author="Blender"):
    """Shows the render in DuoPlayer. Returns what was done, for the status bar."""
    if not os.path.exists(path):
        raise DuoError(f"no render at {path}")
    state = running()
    if state is None:
        duo("open", path, timeout=60)
        return f"Opened in DuoPlayer: {os.path.basename(path)}"
    mine = shot_of(path)
    shown = [v.get("path") for v in state.get("videos") or [] if v.get("path")]
    if any(shot_of(p) == mine for p in shown):
        out = duo_json("version", path, "--author", author)
        return f"Added to DuoPlayer as {out.get('version', 'a new version')}"
    folder = state.get("folder")
    if folder and os.path.normcase(os.path.abspath(path)).startswith(os.path.normcase(os.path.abspath(folder)) + os.sep):
        # DuoPlayer reviews this folder: the render shows up there by itself.
        return f"DuoPlayer picks it up in the review folder: {os.path.basename(path)}"
    duo("open", path, timeout=60)
    return f"Opened in DuoPlayer: {os.path.basename(path)}"


_render_jobs = {"frames": 0, "send": False}


@persistent
def _on_render_init(scene, *_):
    _render_jobs["frames"] = 0


@persistent
def _on_render_post(scene, *_):
    _render_jobs["frames"] += 1


@persistent
def _on_render_cancel(scene, *_):
    _render_jobs["send"] = False


@persistent
def _on_render_complete(scene, *_):
    p = prefs()
    forced = _render_jobs["send"]
    _render_jobs["send"] = False
    animation = _render_jobs["frames"] > 1 or forced
    if bpy.app.background or not animation or not (forced or (p and p.after_render == "SEND")):
        return
    path = render_path(scene)
    author = (p.author if p else "") or "Blender"

    # Outside the render job: the UI is free again.
    def later():
        try:
            msg = send(path, author)
            print(f"DuoPlayer: {msg}")
        except DuoError as e:
            print(f"DuoPlayer: {e}")
        return None

    bpy.app.timers.register(later, first_interval=0.2)


# ---------------------------------------------------------------------------
# Operators
# ---------------------------------------------------------------------------

class DUO_OT_send(bpy.types.Operator):
    """Show the last animation render in DuoPlayer: as the next version of the shot on screen, or opened"""

    bl_idname = "duoplayer.send"
    bl_label = "Send to DuoPlayer"

    def execute(self, context):
        p = prefs(context)
        try:
            self.report({"INFO"}, send(render_path(context.scene), (p.author if p else "") or "Blender"))
        except DuoError as e:
            self.report({"ERROR"}, str(e))
            return {"CANCELLED"}
        return {"FINISHED"}


class DUO_OT_render_version(bpy.types.Operator):
    """Render the animation as the next version (_v2, _v3... in the output path) and send it to DuoPlayer"""

    bl_idname = "duoplayer.render_version"
    bl_label = "Render Next Version"

    def execute(self, context):
        r = context.scene.render
        old = r.filepath
        r.filepath = next_version_path(old)
        self.report({"INFO"}, f"Output: {r.filepath}")
        _render_jobs["send"] = True
        bpy.ops.render.render("INVOKE_DEFAULT", animation=True)
        return {"FINISHED"}


class DUO_OT_import_comments(bpy.types.Operator):
    """Put DuoPlayer's comments on the timeline as markers, at the frames they start on"""

    bl_idname = "duoplayer.import_comments"
    bl_label = "Import Comments"
    bl_options = {"REGISTER", "UNDO"}

    only_open: BoolProperty(name="Only Open", description="Only the comments still to fix", default=True)

    def execute(self, context):
        try:
            data = duo_json("comments", timeout=15)
        except DuoError as e:
            self.report({"ERROR"}, str(e))
            return {"CANCELLED"}
        scene = context.scene
        clear_markers(scene)
        count = 0
        for c in data.get("comments") or []:
            if self.only_open and c.get("status") != "open":
                continue
            start, end = (c.get("frames") or [0, 0])[:2]
            text = " ".join((c.get("text") or c.get("name") or "").split())
            where = f"{start}-{end}" if end != start else f"{start}"
            label = f"{MARKER}{c.get('version') or c.get('video') or ''} {where} {text}".strip()
            m = scene.timeline_markers.new(label[:63], frame=scene.frame_start + int(start))
            m.select = False
            count += 1
        self.report({"INFO"}, f"{count} comment(s) from DuoPlayer on the timeline" if count else "No comments to import")
        return {"FINISHED"}


def clear_markers(scene):
    for m in [m for m in scene.timeline_markers if m.name.startswith(MARKER)]:
        scene.timeline_markers.remove(m)


class DUO_OT_clear_markers(bpy.types.Operator):
    """Remove the markers made from DuoPlayer's comments"""

    bl_idname = "duoplayer.clear_markers"
    bl_label = "Clear Comment Markers"
    bl_options = {"REGISTER", "UNDO"}

    def execute(self, context):
        clear_markers(context.scene)
        return {"FINISHED"}


# ---------------------------------------------------------------------------
# UI
# ---------------------------------------------------------------------------

class DUO_PT_panel(bpy.types.Panel):
    bl_label = "DuoPlayer"
    bl_space_type = "PROPERTIES"
    bl_region_type = "WINDOW"
    bl_context = "output"
    bl_options = {"DEFAULT_CLOSED"}

    def draw(self, context):
        layout = self.layout
        p = prefs(context)
        col = layout.column(align=True)
        col.operator(DUO_OT_render_version.bl_idname, icon="RENDER_ANIMATION")
        col.operator(DUO_OT_send.bl_idname, icon="PLAY")
        row = layout.row(align=True)
        row.operator(DUO_OT_import_comments.bl_idname, icon="MARKER_HLT")
        row.operator(DUO_OT_clear_markers.bl_idname, text="", icon="X")
        if p:
            layout.prop(p, "after_render")
        if not find_duo(context):
            layout.label(text="duo.exe not found: see the add-on preferences", icon="ERROR")


def marker_menu(self, context):
    self.layout.separator()
    self.layout.operator(DUO_OT_import_comments.bl_idname, text="Import DuoPlayer Comments", icon="MARKER_HLT")
    self.layout.operator(DUO_OT_clear_markers.bl_idname, text="Clear DuoPlayer Comments")


class DuoPreferences(bpy.types.AddonPreferences):
    bl_idname = __package__

    duo_path: StringProperty(
        name="duo.exe",
        description="DuoPlayer's duo.exe, or its folder. Empty: where DuoPlayer last ran from",
        subtype="FILE_PATH",
    )
    after_render: EnumProperty(
        name="After Rendering",
        description="What to do when an animation render finishes",
        items=[
            ("SEND", "Send to DuoPlayer", "Show the render in DuoPlayer: the next version of the shot on screen, or opened"),
            ("NOTHING", "Nothing", "Send renders by hand"),
        ],
        default="SEND",
    )
    author: StringProperty(name="Author", description="Name on the versions added", default="Blender")

    def draw(self, context):
        layout = self.layout
        layout.prop(self, "duo_path")
        found = find_duo(context)
        layout.label(text=f"Using {found}" if found else "duo.exe not found: start DuoPlayer once, or choose it above", icon="CHECKMARK" if found else "ERROR")
        layout.prop(self, "after_render")
        layout.prop(self, "author")


# Russian interface.
translations = {
    "ru_RU": {
        ("*", "DuoPlayer"): "DuoPlayer",
        ("Operator", "Send to DuoPlayer"): "Отправить в DuoPlayer",
        ("*", "Send to DuoPlayer"): "Отправить в DuoPlayer",
        ("Operator", "Render Next Version"): "Рендер следующей версии",
        ("Operator", "Import Comments"): "Загрузить комментарии",
        ("Operator", "Import DuoPlayer Comments"): "Загрузить комментарии DuoPlayer",
        ("Operator", "Clear Comment Markers"): "Убрать маркеры комментариев",
        ("Operator", "Clear DuoPlayer Comments"): "Убрать комментарии DuoPlayer",
        ("*", "After Rendering"): "После рендера",
        ("*", "Nothing"): "Ничего",
        ("*", "Author"): "Автор",
        ("*", "Only Open"): "Только открытые",
        ("*", "duo.exe not found: see the add-on preferences"): "duo.exe не найден: см. настройки аддона",
    }
}

# The Marker menus of the timeline (Blender 4) and of the dope sheet (the timeline in Blender 5).
MARKER_MENUS = ("TIME_MT_marker", "DOPESHEET_MT_marker")

classes = (DuoPreferences, DUO_OT_send, DUO_OT_render_version, DUO_OT_import_comments, DUO_OT_clear_markers, DUO_PT_panel)
handlers = (
    (bpy.app.handlers.render_init, _on_render_init),
    (bpy.app.handlers.render_post, _on_render_post),
    (bpy.app.handlers.render_complete, _on_render_complete),
    (bpy.app.handlers.render_cancel, _on_render_cancel),
)


def register():
    for c in classes:
        bpy.utils.register_class(c)
    for name in MARKER_MENUS:
        menu = getattr(bpy.types, name, None)
        if menu:
            menu.append(marker_menu)
    for h, f in handlers:
        h.append(f)
    bpy.app.translations.register(__package__, translations)


def unregister():
    bpy.app.translations.unregister(__package__)
    for h, f in handlers:
        if f in h:
            h.remove(f)
    for name in MARKER_MENUS:
        menu = getattr(bpy.types, name, None)
        if menu:
            menu.remove(marker_menu)
    for c in reversed(classes):
        bpy.utils.unregister_class(c)
