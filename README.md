# DuoPlayer

Play two videos at once on Windows, side by side or one over the other, to compare takes, encodes, edits or reference footage frame by frame. Comment them with drawings and text tied to frames, and hand the comments to an AI agent that fixes the animation with you.

DuoPlayer is portable: there is nothing to install. Decoding is done by Windows Media Foundation.

![A review round: play the render, comment it on the frame, send it to the agent; its v2 opens next to v1 with the note marked fixed, then wipe between them and accept](docs/demo.gif)

## Download

Get `DuoPlayer.exe` from the [latest release](https://github.com/WhiteWh/DuoPlayer/releases/latest) and run it. Put `duo.exe` from the same release next to it if you work with AI agents. The zip has both, with this README and the license. For Claude Code and Claude Desktop there is a plugin and an MCP bundle: see [MCP server](#mcp-server). For Blender and ComfyUI there are plug-ins: see [Blender and ComfyUI](#blender-and-comfyui).

DuoPlayer checks for new versions at startup. When there is one, an **Update** button appears in the title bar: it downloads the new version, checks its SHA-256 against the release, and restarts into it. You can turn the check off in Help.

## Features

- **Three layouts**: side by side, B overlaid on A, or a single video at full size to go through one clip on its own.
- **Overlay modes**: B over A with adjustable opacity, a **wipe** (A left of a line you drag, B right of it), or the **difference** of the two (black where they match, with adjustable gain), to find what changed between two renders.
- **Onion skin**: when paused, the frames before and after show faintly around the current one (red before, blue after), only where they differ.
- **Versions**: each clip keeps every render of it. A new render arrives as B next to the version before it as A; any two versions can be compared, and each comment stays on the version it was made on. See [Versions and comment status](#versions-and-comment-status).
- **Image sequences**: a numbered sequence of PNG, JPG, TIFF, BMP, WebP or EXR frames (multilayer EXR from Blender too) plays like a video. Drop any frame of it or its folder. The frame rate of sequences is set in Settings.
- **Sound**: the sound of one of the two videos plays in step with the picture, at any speed. The speaker on a video's card picks which one you hear; M mutes; the volume is in the **⋯** menu right of the timeline (shown when a video has sound).
- **Per-video trim and speed**: set a start and end for each video and a speed from 0.05× to 8×. The videos share one timeline, with optional looping. Loop, mirror, grey, playing as pairs and the sound sit in the **⋯** menu right of the timeline; it lights up while loop, mirror or grey is on.
- **Frame-accurate**: step frame by frame. Scrubbing is instant in both directions because recently decoded frames are kept in memory.
- **Overlay layers**: draw on a video with a pen, line, arrow, rectangle, ellipse or eraser, or add text comments, from a floating tool palette you can drag anywhere over the videos. Drawing supports undo and redo.
  - Text comments: click to type, drag to move, click one to edit it. Enter finishes and Shift+Enter starts a new line. A line too long for the picture wraps at its right edge, and a comment placed near that edge moves left to stay in the picture.
  - Each layer is shown on a range of frames of its video.
  - The layers are listed under the timeline, on the same time scale:
    - drag a range end to change it, or double-click it to type a frame;
    - drag the bar to move the whole layer.
  - The list can be collapsed. It shows three layers before it scrolls; drag its top edge to show more.
- **3D basis**: put colored X, Y and Z axes with a box on a point of a frame to show how something should be turned there. Drag a ring to turn it around that axis (Shift: in steps of 15°), the tip of an axis to aim it, a square to stretch the box, the box itself to move it, or anywhere else to turn it freely. The axes stay in the middle of the box. Pick whose axes they are (Unreal, Unity, Blender or Maya): the tool says which one is forward, right and up, and the pose stays the same when you switch. The next basis starts in the pose of the last one, so a motion can be set out frame by frame. Agents read it as numbers.
- **Projects (`.duo`)**: a project keeps both videos, their trim and speed, the view and the layers. You can save it in two ways:
  - with links to the video files, which gives a tiny file;
  - with the videos embedded, which gives one portable file. The videos play straight from it.
- **Review folders**: open a folder of clips — dropped there by an AI agent or sent by a colleague — and go through them one by one. See [Reviewing a folder of clips](#reviewing-a-folder-of-clips).
- **Autosave**: review folders and projects save themselves as you work, and the app reopens what you had open when it starts again.
- **Export** to MP4 (H.264): exports the side-by-side or overlay result (opacity, wipe or difference) with trim, speed and layers applied. It can use the original or a smaller size and a frame rate of your choice. With the comparison beat by beat on, it exports that, with its labels and outlines: a demo of a diff to hand on. Agents export too (`duo export OUT.mp4`, MCP `export_video`); you see the progress and can cancel it.
- **Comment status**: a comment is open (to fix), fixed (the agent says so, with a note on what it did) or accepted. Accept or reopen it with one click in the layer list.
- **Looking closer**: zoom and pan both videos together, mirror the picture to see poses and silhouettes fresh, or show it in shades of grey to judge values. Only on screen: comments are drawn on the real frame and exports are unchanged.
- **AI agents**: an agent such as Claude Code or Codex reads your comments with their frames and screenshots, adds its new render as the next version, marks what it fixed and replies. It works through `duo.exe` from the command line or as an MCP server. See [Working with an AI agent](#working-with-an-ai-agent).
- **Updates** from GitHub releases, from inside the app.
- **Interface languages**: English and Russian (Settings → Language).

| Wipe | Difference | Onion skin |
| --- | --- | --- |
| ![Wipe between v1 and v2](docs/screenshots/wipe.png) | ![Difference of v1 and v2](docs/screenshots/difference.png) | ![Onion skin around a bounce](docs/screenshots/onion.png) |
| A on the left of the line, B on the right | black where the versions match | the frames before (red) and after (blue) |

## Keyboard shortcuts

| Keys | Action |
| --- | --- |
| Space | play / pause |
| ← / → | previous / next frame |
| Shift + ← / → | ±1 second |
| Home / End | start / end |
| 1 / 2 / 3 | side by side / overlay / single video |
| ↑ / ↓ | overlay: opacity of B, wipe line or difference gain |
| W / X | overlay: wipe / difference (again: back to opacity) |
| O | onion skin |
| Wheel / + / − | zoom in and out (at the pointer) |
| Middle button drag | move the picture (left button too when zoomed in and not drawing) |
| Z or 0 | fit the picture again |
| H | mirror the picture left to right |
| G | shades of grey |
| M | sound on / off |
| [ / ] | previous / next pair of versions |
| S | swap A and B |
| L | loop |
| D | drawing on / off |
| P / A / R / T / E | pen / arrow / 3D basis / text / eraser |
| Ctrl + Z / Ctrl + Y | undo / redo drawing |
| Ctrl + N / O / S | new / open / save project |
| Ctrl + Shift + S | save project as |
| Ctrl + Shift + O | open a folder to review |
| B | projects panel |
| PgUp / PgDn | previous / next clip of the folder |
| Ctrl + Enter | mark the clip as reviewed and open the next one |
| Ctrl + E | export video |
| Shift + , / . | previous / next beat (when the clip has beats) |
| Shift + S | beat sync on / off |
| C | compare beat by beat on / off |

Opening files:
- Drop video files into the window (a frame of an image sequence counts as its video): one file goes to a free slot, two files fill A and B. When both slots are taken, a dropped video can replace A or B or come in **as a new version**.
- Drop a `.duo` file to open a project, or a folder to review its clips.
- You can also pass videos, a project or a folder on the command line.

## Reviewing a folder of clips

When an agent renders a batch of variants, or a colleague sends a pile of shots, open the folder with **Open folder to review…** in the project menu or the projects panel (B), or drop it into the window.

- The panel on the left lists the folder's videos and `.duo` projects (subfolders too, three levels deep) with a frame of each, its length and how many comments it has. Files added to the folder later appear by themselves.
- Click a clip to open it. Comment it as usual: everything you do — comments, trim, speed, view — is kept per clip.
- **Done — next clip** (Ctrl + Enter) marks the clip as reviewed and opens the next one still to review. PgUp / PgDn move through the list. The filters show all clips, the ones still to review, or the reviewed ones; right-click a clip to change its mark, show it in Explorer or take it off the list.
- An agent can add clips of two videos to compare (before / after) with `duo add`.
- Files named like an earlier one plus a version number — `walk.mp4`, `walk_v2.mp4`, `walk_v3.mp4` (also `-v2`, `.v2`, ` v2`) — are one clip with several versions. A new version that appears in the folder is shown as B next to the previous one as A.

- **Send for fixes**: when a clip has an agent that fixes it, the button under the list (and in the layer list) sends that clip's comments to it: only the ones it has not got yet, their number is on the button. The clip then says who has it. See [Who fixes a clip](#who-fixes-a-clip).
- **Updated by agent** on a clip: a new version came, or its comments were marked fixed or answered, since you last opened it. Hover over the clip to see what changed and when. The mark goes out once you open the clip.

Everything is saved in the folder as you go, in `duoplayer-review.json`, so whoever made the clips can read your comments there or through `duo`. A `.duo` project in the folder keeps its own state in its own file.

### Autosave

- Review folders are saved as they change.
- A project with a file (`.duo`) is saved a moment after each change when that is quick: its videos are linked, or all already inside the file. Saving a project that has to copy videos stays manual. Turn this off in Settings (**Save projects automatically**).
- On start without files, DuoPlayer reopens the folder or project you had open, or the unsaved videos and comments (Settings → **Reopen the last project at startup**).
- A video on screen that is rendered again over the same file is reloaded once it stops changing; the comments stay.

## Versions and comment status

A clip can hold any number of versions: renders of the same shot after each round of fixes.

![Two versions of a shot side by side in a review folder, with comments, their status and the agent's note](docs/screenshots/review.png)

- **A new version** comes from the folder (a file named `NAME_v2`, `NAME_v3`... next to `NAME`), from `duo version FILE`, or from a video dropped into the window (**As a new version**) or added with **Add a version…** in the version menu. It is shown as B, next to the previous version of the same shot as A, so you always compare the fix with what you commented.
- **Compare any two**: the chip next to each video's name (`v2 ⌄`) lists the clip's versions, newest first, with their comment count; pick one for that slot. `[` and `]` step through consecutive pairs (v1/v2, v2/v3...).
- **Comments stay on their version**: a comment made on v2 is drawn on v2 wherever it is shown, and is kept while v2 is not on screen.
- **Status**: next to each comment in the layer list, an empty ring means it is open, a blue ring with a dot means the agent marked it fixed (hover to read its note), a green tick means you accepted it. Click the mark to accept a comment, or to open an accepted one again; accepting hides it. The right-click menu has the same. The clip list shows how many comments are still to fix.

## Checking a recording against a reference: beats

For QA of a game or an animation recorded again: video A is the reference, B a new recording with timing of its own (it runs faster or slower, skips things, the frame rate differs). The events A must show, in order, are its **beats**: an id, the frames on A, what to look for (the anchor) and a kind.

- **Import** them from a JSON list of events (`duo beats import events.json`): an array, or `{"marks": [...]}`, each with `id`, `t_s: [from, to]` in seconds on A (or `frames`), `anchor` and `kind`. Seconds become frames by the file's own frame rate. Importing again updates the anchors and keeps what the checks found.
- **The beat row** under the timeline shows the beats on A above and where they were found on B below, coloured by what the check found: there, lost, broken or not checked yet. A beat not found on B is outlined where it should be: between its neighbours. Click a beat to go to it on A and B together (without the sync by beats, that turns Compare on), right-click it to set its state, or to say it starts or ends at the playhead on B. Shift + , / . step through the beats.
- **The Beats tab** of the left panel (next to Projects, when the clip has beats) lists them as tickets: id and state, what to look for, where it is as one pair — `A 0:50.0–1:05.0 ↔ B 5:05.3–5:15.3`, frames under it (or where it is expected on B) — with **Play as pair** to loop that beat on both, the note, and the comments about it — yours and agents' told apart, each with its video, frames, state and text; click one to go to it on A and B together, as on the beat row. On the beat at hand, type a comment, pick A or B and press Enter to add it on the beat's frames. Filter all, not checked, or problems (lost or broken); click one to go to it; right-click for its state, its frames on B, a note, or a comment about it on A or B. Changes an agent makes through `duo` or MCP show up as they happen.
- **Sync** (Shift + S): B plays and A follows it beat by beat, so each beat found on both starts at the same moment on both sides. Before the first linked beat A plays from its start and waits for B; after the last one it plays its tail.
- **Compare**, or playing as pairs (C, the pair button next to Play, the switch under the beat row or the ⋯ menu): Play and the timeline go beat by beat, the beats are marked on the timeline and dragging snaps to them; a timeline cut from the beats, to show a diff whatever the timing of B. Each beat starts at the same moment on A and B. A, the reference, plays at its own pace; B is sped up or slowed down to take as long, up to a cap (2×, 4× or 8×; 4× by default). When B can not keep up, A waits on its last frame; the labels over the videos show the beat, each side's speed and who waits. Between beats B is fitted to A (by default), cut out, or kept at 1×. A beat not found on B is shown where it should be, outlined in red with a label (B stands still there when that stretch is too short to slow down); a broken one is outlined in yellow with its note. The arrow next to the switch sets the gaps, the cap and **only lost and broken** (each with the beats around it; when none is, all are shown and the switch says so). **Diff of this beat** (right-click a beat) plays that beat over and over, with a second around it. The settings are kept in the clip.
- **Comments** can be about a beat: on A what should be seen, on B what is wrong.
- **A report** (`duo beats --report md --out run/REPORT.md`): what is lost or broken, each with a picture of A and B side by side, then every beat in a table.

An agent does the checking through `duo` or MCP: it imports the events, looks for each beat on B (`duo shot --beat E5`), records where it is (`duo beat E5 --time 1:02-1:09 --state ok`) and writes the report.

## Working with an AI agent

DuoPlayer is meant for polishing animations together with an AI agent: you watch and comment, the agent reads the comments, fixes the animation and renders it again.

1. Open the rendered animation in DuoPlayer and comment it: draw on the frames, add text comments (T). A comment starts on the one frame you make it on; drag its end in the layer list to cover more.
2. In Help, press **Copy instructions for the agent** and paste them into the chat with your agent. They tell it where `duo.exe` is and how to use it.
3. When your comments are ready, press **Send to agent** in the layer list. The agent, waiting with `duo wait --sent`, gets them.
4. The agent renders the fix as a new file (`walk_v2.mp4`) and adds it with `duo version` (in a review folder it is picked up by itself). It appears as B next to the version you commented as A. The agent marks the comments it fixed with `duo fixed ID --note "..."`; you check them and accept them or open them again, then send the next round.

An agent can also render over the same file and run `duo reload` (DuoPlayer notices a re-rendered file by itself within a few seconds): the video is reopened and your comments stay. Its own comments are drawn in cyan.

With many clips, the agent renders them into one folder and you review it (see [Reviewing a folder of clips](#reviewing-a-folder-of-clips)): `duo open FOLDER` opens it for you, `duo items` shows what you have reviewed, and `duo comments --all` / `duo shots --all` collect your comments on every clip.

### Who fixes a clip

In a review folder the agent can put its name on the button you send clips with: `duo assign --folder --to "Animator"` for the whole folder, `duo assign ID --to "Jumps"` for one clip. When you press **Send for fixes: Animator**, the clip is noted as sent (in the folder's file, so it is not lost when nobody is waiting) and:

- with a Zerus (`hgs`) session bound to the name (`--session self`, or its `zerus://session?...` reference), DuoPlayer sends the comments into that session as a message: the clip, its versions, each new comment with its frames and text, and which of them were made on an older version. It is found by its conversation, so it can have been started again since. When Zerus can not confirm the delivery the clip says so, and nothing is sent twice by itself;
- without one, the agent gets it with `duo wait --sent`, also when you sent the clip before it started to wait.

`duo take ID` shows you that the agent is at work on the clip. A new version or `duo fixed` ends the round, and the clip says **Updated by agent**.

DuoPlayer keeps the video files open for reading only and lets other programs write them, so the animation can be rendered over the file while it is open.

### `duo` commands

Run `duo help` for the full list. Everything prints JSON.

| Command | What it does |
| --- | --- |
| `duo status` | the app and the open videos |
| `duo comments [--text] [--open]` | the videos, versions and every comment: video A/B, version, status, frame range, time, text, shapes, replies (`--open`: only those still to fix) |
| `duo shots --out DIR [--ends] [--clean] [--open]` | `DIR/comments.json` and a PNG of each comment on its first frame (`--ends`: also its last frame; `--clean`: also without drawings) |
| `duo shot --video A --frame 120 --out f.png` | any frame as PNG, with or without the comments (`--layers all\|none`) |
| `duo wait --sent` | waits until you send comments for fixes; prints the clips sent |
| `duo assign ID\|--folder --to NAME [--session self]` | who fixes a clip, or the folder's clips (`--nobody`: takes it away) |
| `duo take ID [--author NAME]` | shows you that the agent is at work on the clip |
| `duo wait` | waits until the comments change |
| `duo comment --video A --frames 40-60 --text "..." [--at X,Y] [--arrow X0,Y0,X1,Y1]` | adds a comment; `\n` in the text starts a new line, and long lines wrap at the edge of the picture |
| `duo delete ID` | removes a comment |
| `duo fixed ID... [--note "..."]` | marks comments fixed, with a note on what changed |
| `duo reply ID "..."`, `duo reopen ID...`, `duo accept ID...` | answers a comment; sets its status back to open, or to accepted |
| `duo version FILE` | adds a render as the clip's next version: B, next to the previous version as A |
| `duo compare V1 V2` | shows two versions, e.g. `duo compare v2 v4` |
| `duo open FILE [FILE]` / `duo reload` | opens videos or a project / reopens the videos from disk |
| `duo seek --video A --frame N`, `duo play`, `duo pause` | moves the playhead, plays |
| `duo open FOLDER` | opens a folder of clips to review |
| `duo items [--text]` | the folder's clips: id, name, status (`new`, `seen`, `done`), comments, open comments, versions, videos, who fixes it, sent for fixes, updated |
| `duo add A.mp4 [B.mp4] [--name N] [--open]` | adds a clip of one or two videos (A and B) to the folder |
| `duo item ID [--status new\|seen\|done]` | opens that clip for the person, or sets its status |
| `duo beats import FILE [--replace]` | puts a list of events on video A as beats (see [beats](#checking-a-recording-against-a-reference-beats)) |
| `duo beats [--text]` | the beats: frames and seconds on A and B, where a beat not found on B should be, state, note, comments |
| `duo beat ID --frames F-T \| --time M:SS-M:SS \| --not-found [--state ok\|lost\|broken\|pending] [--note "..."]` | where the beat is on B and what the check found |
| `duo beats sync on\|off` | B plays and A follows it beat by beat |
| `duo beats compare [on\|off] [--gaps fit\|cut\|keep] [--cap 4] [--problems \| --all] [--beats E1,E5] [--beat ID]` | compare beat by beat (no argument: the piece at the playhead, speeds, who waits) |
| `duo export OUT.mp4 [--height H] [--fps N] [--no-layers]` | the view as on screen (the comparison too) to an MP4; waits for it |
| `duo beats --report md --out DIR/REPORT.md` | a report of what is lost or broken, with a PNG of A and B for each, then every beat |
| `--beat ID` | `seek` (on A and B together; Compare comes on without the sync by beats), `shot` (A and B side by side) and `comment` (on the beat's frames) about a beat |
| `--item ID`, `--all` | `comments`, `shots`, `shot`, `comment`, `delete`, `fixed`, `reply`, `version`, `compare`, `beats` and `beat` work on another clip; `comments` and `shots` on all of them (`shots --all`: a subfolder per clip) |

Coordinates are fractions of the video frame, `[0,0]` at the top left and `[1,1]` at the bottom right; comments also give them in pixels of the video (`points_px`). A mark of type `basis` is a pose the person expects at that point: `system` and `axis_meaning` (whose axes, and which is forward, right and up), `axes` (each axis as [right, up, towards the viewer] on the picture), `on_picture` (the same in words) and `box`. Frame numbers count from 0.

### MCP server

`duo mcp` serves the same as [Model Context Protocol](https://modelcontextprotocol.io) tools over stdio, for agents that prefer tools to a command line. Its `open` tool starts DuoPlayer when it is not running.

- **Claude Code**: install the plugin, which brings the MCP server and a `/duoplayer:review` skill that runs review rounds:
  ```
  claude plugin marketplace add WhiteWh/DuoPlayer
  claude plugin install duoplayer@duoplayer
  ```
  On Claude Code 2.1.275 or later, in a session: `/plugin install duoplayer --marketplace WhiteWh/DuoPlayer`.
- **Claude Desktop** and other clients that take MCP bundles: download `DuoPlayer.mcpb` from the [latest release](https://github.com/WhiteWh/DuoPlayer/releases/latest) and open it (in Claude Desktop: Settings → Extensions). It holds both `DuoPlayer.exe` and `duo.exe`.
- **Any other MCP client**: run `duo.exe mcp` over stdio, e.g. `claude mcp add duoplayer -- "C:\path\to\duo.exe" mcp`.

The tools: `status`, `get_comments` (with a `status` filter), `get_shot` (returns the frame as an image), `add_comment`, `set_comment_status`, `delete_comment`, `wait_for_user`, `list_items`, `open_item`, `set_item_status`, `add_item`, `add_version`, `compare_versions`, `open`, `reload`, `seek`, and for beats `get_beats`, `import_beats`, `set_beat`, `beat_sync`, `beat_compare`, and `export_video`. Replies are signed with the MCP client's name.

### Local API

`duo` talks to the app over HTTP on `127.0.0.1`, so any tool can do the same. While DuoPlayer runs, `%APPDATA%\DuoPlayer\api.json` holds the port (47651 when it is free) and a token that changes every run. Every request needs `Authorization: Bearer <token>`.

```
curl -H "Authorization: Bearer <token>" http://127.0.0.1:47651/v1/comments
```

`GET /v1` lists the endpoints. Besides reading, it can add and delete comments, set a comment's status or reply (`POST /v1/comments/ID {"status": "fixed", "note": "..."}`), add a version (`POST /v1/versions {"video": "..."}`) and show two versions (`POST /v1/versions/show {"a": "v1", "b": "v3"}`), and read, import and check beats (`GET` and `POST /v1/beats`, `POST /v1/beats/ID {"frames": [120, 180], "state": "ok"}`), and compare beat by beat (`POST /v1/compare {"gaps": "fit", "problems": true}`). The API only answers on this computer and refuses requests coming from web pages. You can turn it off in Help (**Let AI agents connect**).

## Blender and ComfyUI

Two plug-ins bring renders and generations into DuoPlayer as versions, with the comments going back the other way. Both are in every [release](https://github.com/WhiteWh/DuoPlayer/releases/latest) and find DuoPlayer by themselves once it has been started.

- **Blender** (`DuoPlayer-Blender.zip`, an extension for Blender 4.2 and later): a finished animation render opens in DuoPlayer, or comes in as the next version of the shot on screen. **Render Next Version** raises the version in the output path and renders. **Import Comments** puts the comments on the timeline as markers. See [integrations/blender](integrations/blender).
- **ComfyUI** (`DuoPlayer-ComfyUI.zip`, for `custom_nodes`): **Send to DuoPlayer** saves the frames, with sound if there is any, as `NAME_v1.mp4`, `NAME_v2.mp4`... and shows each next to the one before. **DuoPlayer Comments** gives the comments back as text, with the commented frame and its drawing as an image. See [integrations/comfyui](integrations/comfyui).

## Formats

- Video: anything Windows Media Foundation can decode: MP4, MOV, MKV, AVI, WMV, WebM and others, with H.264, MPEG-4 and similar codecs out of the box. HEVC, AV1 and VP9 need the free video extensions from the Microsoft Store.
- Image sequences: PNG, JPG, TIFF, BMP, WebP (with the Microsoft Store extension) and OpenEXR, numbered like `walk_0001.png` or `walk.0001.exr`, or numbered frames alone in a folder. EXR is shown in sRGB.
- Sound: whatever the video carries that Media Foundation decodes (AAC, MP3, PCM and others). Exports are silent.

## Building

You need Rust 1.85 or newer (edition 2024) with the MSVC toolchain, on Windows 10 or 11.

```
cargo build --release
```

The results are `target\release\duoplayer.exe` and `target\release\duo.exe` (the command line tool). They are statically linked against the C runtime and have the icon and version information embedded.

`scripts\package.ps1` builds both and puts a release in `dist\`: `DuoPlayer.exe`, `duo.exe`, a zip with both and the docs, the MCP bundle, the Blender and ComfyUI plug-ins, and `SHA256SUMS.txt`. Releases must carry `DuoPlayer.exe` and `duo.exe` under these names for updates to find them.

### Tests

```
cargo test --release
```

Tests that need video files run when these environment variables are set:

| Variable | Test |
| --- | --- |
| `DUO_TEST_FILE` | decoder: frame accuracy and seeking |
| `DUO_TEST_SCRUB_FILE` | decoder: backward scrubbing |
| `DUO_TEST_OFFSET_FILE` | decoder: clips whose first frame starts after 0 |
| `DUO_TEST_END_FILE` | decoder: seeking to the last frames |
| `DUO_TEST_EXPORT_A`, `DUO_TEST_EXPORT_B` | export |
| `DUO_TEST_AUDIO_FILE` | sound: keeping in step with the picture (a video with sound) |

Debug builds have a few switches for trying things by hand:

| Variable | Effect |
| --- | --- |
| `DUO_API_FILE` | where the app writes, and `duo` reads, the API port and token (instead of `%APPDATA%`) |
| `DUO_SESSION_FILE` | where the app keeps what to reopen at the next start (instead of `%APPDATA%\DuoPlayer\session.json`); scripted runs only touch the session when it is set |
| `DUO_FAKE_VERSION` | pretend to be this version, to be offered an update |
| `DUO_UPDATE_RELEASE` | read the release from this JSON file; its assets may be `file:///` paths |

`examples/gen.rs` generates test clips with the frame number encoded in every frame:

```
cargo run --release --example gen -- out.mp4 A 1920 1080 30 1 12 40,90,160
```

## Project file format

A `.duo` file is one of two things:

- **Linked**: plain JSON. It stores each video's absolute path and its path relative to the project. When the project is opened, videos are looked up by absolute path, then by relative path, then by name in the project folder.
- **Embedded**: a container:
  - the 8-byte magic `DUOPLAY\0`;
  - a little-endian `u32` format version;
  - a `u32` header capacity;
  - the same JSON, padded with spaces to that capacity;
  - the video files, each at the 4096-aligned offset recorded in the JSON.

  When only the description changes, saving rewrites the header in place.

The JSON holds `slots` (videos A and B with trim and speed), `layers` (the comments on them: frame range, shapes, text, `author`, and `state` — `fixed` or `accepted`, absent when open — and `replies`, and `beat` for a comment about a beat), the view (`mode`, `opacity`, `blend`: `wipe` or `difference` when not plain opacity, `wipe`), and, when the clip has versions, `versions` (each with an `id`, a `label`, and for a version not on screen its `video` and `layers`) with `shown`: the ids of the versions in A and B. Versions not on screen are kept aside, so an older DuoPlayer still opens the file with the two versions on screen. A clip with beats has `beats` (each with `id`, `text`, `kind`, `a` and `b`: frames `[from, to]` on A and on B, `state` — `ok`, `lost` or `broken`, absent when not checked — `note` and `author`), `beat_sync`, and `compare` (`on`, `gaps`, `cap`, `problems`, `beats`, `beat`) when it was used.

A review folder's `duoplayer-review.json` lists its clips: `{"app": "DuoPlayer review", "version": 1, "current": ID, "items": [...]}`. Each item has an `id`, a `name`, a `status` (`new`, `seen` or `done`), and either `project` (a `.duo` file, relative to the folder) or `data`: the same JSON as a linked project, with the videos, trims, view and layers.

## License

DuoPlayer is free software: you can redistribute it and/or modify it under the terms of the GNU General Public License as published by the Free Software Foundation, either version 3 of the License, or (at your option) any later version. See [LICENSE](LICENSE).

## Support

DuoPlayer is free. If it saves you time at work, please consider a donation in crypto tokens: it keeps the project going.

Donation addresses will be listed here soon.
