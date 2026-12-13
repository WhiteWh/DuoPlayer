# DuoPlayer Review for Blender

A Blender extension (4.2 and later, Windows) that connects Blender to
[DuoPlayer](https://github.com/WhiteWh/DuoPlayer):

- **after an animation render**, the render opens in DuoPlayer. If DuoPlayer already shows an
  earlier version of the same shot, the render is added as the next version: the new one is
  shown as B next to the one before as A.
- **Render Next Version** renders the animation with the version in the output path raised:
  `//render/shot_` becomes `//render/shot_v2_`, `shot_v2.mp4` becomes `shot_v3.mp4`.
- **Import Comments** puts the reviewer's comments on the timeline as markers, on the frames they
  start on: `DP v1 12-30 Lands like a robot`. **Clear Comment Markers** removes them.

Movies and image sequences (PNG, JPG, EXR, multilayer EXR too) both work: DuoPlayer plays a
numbered sequence as a video.

## Install

1. Install DuoPlayer and start it once: it records where it is, and the extension finds its
   `duo.exe` there.
2. Download `DuoPlayer-Blender.zip` from the
   [latest release](https://github.com/WhiteWh/DuoPlayer/releases/latest).
3. In Blender: Edit → Preferences → Get Extensions → ⌄ (top right) → Install from Disk, and pick
   the zip.

The tools are in Properties → Output → DuoPlayer; the comment import also in the timeline's
Marker menu.

## Settings

In the extension's preferences:

- **duo.exe**: DuoPlayer's `duo.exe` or its folder, if it is not found by itself. The variable
  `DUO_EXE` works too.
- **After Rendering**: send each finished animation render to DuoPlayer, or nothing (then use
  **Send to DuoPlayer** by hand). Renders in the background (`blender -b`) are never sent.
- **Author**: the name on the versions it adds.

## How versions are told apart

The same way DuoPlayer sees them: files named `NAME_v2`, `NAME_v3`... in one folder are versions
of `NAME`. So are `NAME_v2_0001.png...` (a sequence), a folder `NAME_v2/` of numbered frames, and
`NAME_v2_0001-0250.mp4` (the frame range Blender adds when the path has no extension). Open the
render folder in DuoPlayer as a review folder, and every shot rendered there shows up by itself.
