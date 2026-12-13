# DuoPlayer nodes for ComfyUI

Two nodes that connect ComfyUI to [DuoPlayer](https://github.com/WhiteWh/DuoPlayer), a Windows
player for reviewing animation: two versions side by side, overlaid or wiped, with comments
drawn on frame ranges.

**Send to DuoPlayer** saves the frames as the next version of a shot, `NAME_v1.mp4`,
`NAME_v2.mp4`..., and shows it in DuoPlayer. The new version appears as B, next to the version
before it as A.
- Inputs: `images`, `name`, `fps`, `format` (MP4, or a PNG sequence).
- Optional: `audio`, which goes into the MP4; `folder`, by default `output/duoplayer`; `send`.
- Output: the saved file's path.

**DuoPlayer Comments** reads what the reviewer wrote. The node runs again on every queue.
- `text`: all comments, one per line, such as `v2 frames 5-9: Too fast here`, or comment N alone.
- `frame`: the frame a comment starts on, with its drawing on it.
- `start`, `end`: the comment's frame range.

The frame with the drawing can go straight into an image-editing model to fix that spot.

## Install

1. Install DuoPlayer and start it once: it records where it is, and the nodes find its `duo.exe`
   there (or set `DUO_EXE`).
2. Unpack `DuoPlayer-ComfyUI.zip` from the
   [latest release](https://github.com/WhiteWh/DuoPlayer/releases/latest) into
   `ComfyUI/custom_nodes/` (it holds the folder `comfyui-duoplayer`), and restart ComfyUI.

MP4 is written with PyAV, which ComfyUI comes with. Without it the node saves a PNG sequence;
DuoPlayer plays those at the frame rate set in its settings (24 by default).

## Review loop

Open `output/duoplayer` in DuoPlayer as a review folder (Ctrl+Shift+O, or drop the folder on the
window). Every shot you generate shows up there. Each new run of a shot comes in as its
next version, next to the one before. Comment on frames in DuoPlayer, read the comments back with
**DuoPlayer Comments**, generate again.
