# DuoPlayer

Play two videos at once on Windows, side by side or one over the other, to compare takes, encodes, edits or reference footage frame by frame. Comment them with drawings and text tied to frames, and hand the comments to an AI agent that fixes the animation with you.

DuoPlayer is portable: there is nothing to install. Decoding is done by Windows Media Foundation.

## Download

Get `DuoPlayer.exe` from the [latest release](https://github.com/WhiteWh/DuoPlayer/releases/latest) and run it. Put `duo.exe` from the same release next to it if you work with AI agents. The zip has both, with this README and the license.

DuoPlayer checks for new versions at startup. When there is one, an **Update** button appears in the title bar: it downloads the new version, checks its SHA-256 against the release, and restarts into it. You can turn the check off in Help.

## Features

- **Three layouts**: side by side, B overlaid on A, or a single video at full size to go through one clip on its own.
- **Overlay modes**: B over A with adjustable opacity, a **wipe** (A left of a line you drag, B right of it), or the **difference** of the two (black where they match, with adjustable gain), to find what changed between two renders.
- **Onion skin**: when paused, the frames before and after show faintly around the current one (red before, blue after), only where they differ.
- **Versions**: each clip keeps every render of it. A new render arrives as B next to the version before it as A; any two versions can be compared, and each comment stays on the version it was made on. See [Versions and comment status](#versions-and-comment-status).
- **Per-video trim and speed**: set a start and end for each video and a speed from 0.05× to 8×. The videos share one timeline, with optional looping.
- **Frame-accurate**: step frame by frame. Scrubbing is instant in both directions because recently decoded frames are kept in memory.
- **Overlay layers**: draw on a video with a pen, line, arrow, rectangle, ellipse or eraser, or add text comments, from a floating tool palette you can drag anywhere over the videos. Drawing supports undo and redo.
  - Text comments: click to type, drag to move, click one to edit it. Enter finishes and Shift+Enter starts a new line.
  - Each layer is shown on a range of frames of its video.
  - The layers are listed under the timeline, on the same time scale:
    - drag a range end to change it, or double-click it to type a frame;
    - drag the bar to move the whole layer.
  - The list can be collapsed. It shows three layers before it scrolls; drag its top edge to show more.
- **Projects (`.duo`)**: a project keeps both videos, their trim and speed, the view and the layers. You can save it in two ways:
  - with links to the video files, which gives a tiny file;
  - with the videos embedded, which gives one portable file. The videos play straight from it.
- **Review folders**: open a folder of clips — dropped there by an AI agent or sent by a colleague — and go through them one by one. See [Reviewing a folder of clips](#reviewing-a-folder-of-clips).
- **Autosave**: review folders and projects save themselves as you work, and the app reopens what you had open when it starts again.
- **Export** to MP4 (H.264): exports the side-by-side or overlay result (opacity, wipe or difference) with trim, speed and layers applied. It can use the original or a smaller size and a frame rate of your choice.
- **Comment status**: a comment is open (to fix), fixed (the agent says so, with a note on what it did) or accepted. Accept or reopen it with one click in the layer list.
- **AI agents**: an agent such as Claude Code or Codex reads your comments with their frames and screenshots, adds its new render as the next version, marks what it fixed and replies. It works through `duo.exe` from the command line or as an MCP server. See [Working with an AI agent](#working-with-an-ai-agent).
- **Updates** from GitHub releases, from inside the app.
- **Interface languages**: English and Russian (Settings → Language).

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
| [ / ] | previous / next pair of versions |
| S | swap A and B |
| L | loop |
| D | drawing on / off |
| P / A / T / E | pen / arrow / text / eraser |
| Ctrl + Z / Ctrl + Y | undo / redo drawing |
| Ctrl + N / O / S | new / open / save project |
| Ctrl + Shift + S | save project as |
| Ctrl + Shift + O | open a folder to review |
| B | projects panel |
| PgUp / PgDn | previous / next clip of the folder |
| Ctrl + Enter | mark the clip as reviewed and open the next one |
| Ctrl + E | export video |

Opening files:
- Drop video files into the window: one file goes to a free slot, two files fill A and B. When both slots are taken, a dropped video can replace A or B or come in **as a new version**.
- Drop a `.duo` file to open a project, or a folder to review its clips.
- You can also pass videos, a project or a folder on the command line.

## Reviewing a folder of clips

When an agent renders a batch of variants, or a colleague sends a pile of shots, open the folder with **Open folder to review…** in the project menu or the projects panel (B), or drop it into the window.

- The panel on the left lists the folder's videos and `.duo` projects (subfolders too, three levels deep) with a frame of each, its length and how many comments it has. Files added to the folder later appear by themselves.
- Click a clip to open it. Comment it as usual: everything you do — comments, trim, speed, view — is kept per clip.
- **Done — next clip** (Ctrl + Enter) marks the clip as reviewed and opens the next one still to review. PgUp / PgDn move through the list. The filters show all clips, the ones still to review, or the reviewed ones; right-click a clip to change its mark, show it in Explorer or take it off the list.
- An agent can add clips of two videos to compare (before / after) with `duo add`.
- Files named like an earlier one plus a version number — `walk.mp4`, `walk_v2.mp4`, `walk_v3.mp4` (also `-v2`, `.v2`, ` v2`) — are one clip with several versions. A new version that appears in the folder is shown as B next to the previous one as A.

Everything is saved in the folder as you go, in `duoplayer-review.json`, so whoever made the clips can read your comments there or through `duo`. A `.duo` project in the folder keeps its own state in its own file.

### Autosave

- Review folders are saved as they change.
- A project with a file (`.duo`) is saved a moment after each change when that is quick: its videos are linked, or all already inside the file. Saving a project that has to copy videos stays manual. Turn this off in Settings (**Save projects automatically**).
- On start without files, DuoPlayer reopens the folder or project you had open, or the unsaved videos and comments (Settings → **Reopen the last project at startup**).
- A video on screen that is rendered again over the same file is reloaded once it stops changing; the comments stay.

## Versions and comment status

A clip can hold any number of versions: renders of the same shot after each round of fixes.

- **A new version** comes from the folder (a file named `NAME_v2`, `NAME_v3`... next to `NAME`), from `duo version FILE`, or from a video dropped into the window (**As a new version**) or added with **Add a version…** in the version menu. It is shown as B, next to the previous version of the same shot as A, so you always compare the fix with what you commented.
- **Compare any two**: the chip next to each video's name (`v2 ⌄`) lists the clip's versions, newest first, with their comment count; pick one for that slot. `[` and `]` step through consecutive pairs (v1/v2, v2/v3...).
- **Comments stay on their version**: a comment made on v2 is drawn on v2 wherever it is shown, and is kept while v2 is not on screen.
- **Status**: next to each comment in the layer list, an empty ring means it is open, a blue ring with a dot means the agent marked it fixed (hover to read its note), a green tick means you accepted it. Click the mark to accept a comment, or to open an accepted one again; accepting hides it. The right-click menu has the same. The clip list shows how many comments are still to fix.

## Working with an AI agent

DuoPlayer is meant for polishing animations together with an AI agent: you watch and comment, the agent reads the comments, fixes the animation and renders it again.

1. Open the rendered animation in DuoPlayer and comment it: draw on the frames, add text comments (T), each on the range of frames it is about.
2. In Help, press **Copy instructions for the agent** and paste them into the chat with your agent. They tell it where `duo.exe` is and how to use it.
3. When your comments are ready, press **Send to agent** in the layer list. The agent, waiting with `duo wait --sent`, gets them.
4. The agent renders the fix as a new file (`walk_v2.mp4`) and adds it with `duo version` (in a review folder it is picked up by itself). It appears as B next to the version you commented as A. The agent marks the comments it fixed with `duo fixed ID --note "..."`; you check them and accept them or open them again, then send the next round.

An agent can also render over the same file and run `duo reload` (DuoPlayer notices a re-rendered file by itself within a few seconds): the video is reopened and your comments stay. Its own comments are drawn in cyan.

With many clips, the agent renders them into one folder and you review it (see [Reviewing a folder of clips](#reviewing-a-folder-of-clips)): `duo open FOLDER` opens it for you, `duo items` shows what you have reviewed, and `duo comments --all` / `duo shots --all` collect your comments on every clip.

DuoPlayer keeps the video files open for reading only and lets other programs write them, so the animation can be rendered over the file while it is open.

### `duo` commands

Run `duo help` for the full list. Everything prints JSON.

| Command | What it does |
| --- | --- |
| `duo status` | the app and the open videos |
| `duo comments [--text] [--open]` | the videos, versions and every comment: video A/B, version, status, frame range, time, text, shapes, replies (`--open`: only those still to fix) |
| `duo shots --out DIR [--ends] [--clean] [--open]` | `DIR/comments.json` and a PNG of each comment on its first frame (`--ends`: also its last frame; `--clean`: also without drawings) |
| `duo shot --video A --frame 120 --out f.png` | any frame as PNG, with or without the comments (`--layers all\|none`) |
| `duo wait --sent` | waits until you press **Send to agent** |
| `duo wait` | waits until the comments change |
| `duo comment --video A --frames 40-60 --text "..." [--at X,Y] [--arrow X0,Y0,X1,Y1]` | adds a comment |
| `duo delete ID` | removes a comment |
| `duo fixed ID... [--note "..."]` | marks comments fixed, with a note on what changed |
| `duo reply ID "..."`, `duo reopen ID...`, `duo accept ID...` | answers a comment; sets its status back to open, or to accepted |
| `duo version FILE` | adds a render as the clip's next version: B, next to the previous version as A |
| `duo compare V1 V2` | shows two versions, e.g. `duo compare v2 v4` |
| `duo open FILE [FILE]` / `duo reload` | opens videos or a project / reopens the videos from disk |
| `duo seek --video A --frame N`, `duo play`, `duo pause` | moves the playhead, plays |
| `duo open FOLDER` | opens a folder of clips to review |
| `duo items [--text]` | the folder's clips: id, name, status (`new`, `seen`, `done`), comments, open comments, versions, videos |
| `duo add A.mp4 [B.mp4] [--name N] [--open]` | adds a clip of one or two videos (A and B) to the folder |
| `duo item ID [--status new\|seen\|done]` | opens that clip for the person, or sets its status |
| `--item ID`, `--all` | `comments`, `shots`, `shot`, `comment`, `delete`, `fixed`, `reply`, `version` and `compare` work on another clip; `comments` and `shots` on all of them (`shots --all`: a subfolder per clip) |

Coordinates are fractions of the video frame, `[0,0]` at the top left and `[1,1]` at the bottom right; comments also give them in pixels of the video (`points_px`). Frame numbers count from 0.

### MCP server

`duo mcp` serves the same as [Model Context Protocol](https://modelcontextprotocol.io) tools over stdio, for agents that prefer tools to a command line. For Claude Code:

```
claude mcp add duoplayer -- "C:\path\to\duo.exe" mcp
```

The tools: `status`, `get_comments` (with a `status` filter), `get_shot` (returns the frame as an image), `add_comment`, `set_comment_status`, `delete_comment`, `wait_for_user`, `list_items`, `open_item`, `set_item_status`, `add_item`, `add_version`, `compare_versions`, `open`, `reload`, `seek`. Replies are signed with the MCP client's name.

### Local API

`duo` talks to the app over HTTP on `127.0.0.1`, so any tool can do the same. While DuoPlayer runs, `%APPDATA%\DuoPlayer\api.json` holds the port (47651 when it is free) and a token that changes every run. Every request needs `Authorization: Bearer <token>`.

```
curl -H "Authorization: Bearer <token>" http://127.0.0.1:47651/v1/comments
```

`GET /v1` lists the endpoints. Besides reading, it can add and delete comments, set a comment's status or reply (`POST /v1/comments/ID {"status": "fixed", "note": "..."}`), add a version (`POST /v1/versions {"video": "..."}`) and show two versions (`POST /v1/versions/show {"a": "v1", "b": "v3"}`). The API only answers on this computer and refuses requests coming from web pages. You can turn it off in Help (**Let AI agents connect**).

## Formats

Anything Windows Media Foundation can decode: MP4, MOV, MKV, AVI, WMV, WebM and others, with H.264, MPEG-4 and similar codecs out of the box. HEVC, AV1 and VP9 need the free video extensions from the Microsoft Store.

## Building

You need Rust 1.85 or newer (edition 2024) with the MSVC toolchain, on Windows 10 or 11.

```
cargo build --release
```

The results are `target\release\duoplayer.exe` and `target\release\duo.exe` (the command line tool). They are statically linked against the C runtime and have the icon and version information embedded.

`scripts\package.ps1` builds both and puts a release in `dist\`: `DuoPlayer.exe`, `duo.exe`, a zip with both and the docs, and `SHA256SUMS.txt`. Releases must carry `DuoPlayer.exe` and `duo.exe` under these names for updates to find them.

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
| `DUO_TEST_EXPORT_A`, `DUO_TEST_EXPORT_B` | export |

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

The JSON holds `slots` (videos A and B with trim and speed), `layers` (the comments on them: frame range, shapes, text, `author`, and `state` — `fixed` or `accepted`, absent when open — and `replies`), the view (`mode`, `opacity`, `blend`: `wipe` or `difference` when not plain opacity, `wipe`), and, when the clip has versions, `versions` (each with an `id`, a `label`, and for a version not on screen its `video` and `layers`) with `shown`: the ids of the versions in A and B. Versions not on screen are kept aside, so an older DuoPlayer still opens the file with the two versions on screen.

A review folder's `duoplayer-review.json` lists its clips: `{"app": "DuoPlayer review", "version": 1, "current": ID, "items": [...]}`. Each item has an `id`, a `name`, a `status` (`new`, `seen` or `done`), and either `project` (a `.duo` file, relative to the folder) or `data`: the same JSON as a linked project, with the videos, trims, view and layers.

## License

DuoPlayer is free software: you can redistribute it and/or modify it under the terms of the GNU General Public License as published by the Free Software Foundation, either version 3 of the License, or (at your option) any later version. See [LICENSE](LICENSE).

## Support

DuoPlayer is free. If it saves you time at work, please consider a donation in crypto tokens: it keeps the project going.

Donation addresses will be listed here soon.

---

## Кратко по-русски

DuoPlayer — плеер для Windows, который показывает два видео одновременно: рядом или наложением — с прозрачностью, шторкой или разницей кадров.

Возможности:
- режим одного видео — разбирать один ролик отдельно;
- у каждого видео своё начало, конец и скорость;
- пошаговый просмотр по кадрам и мгновенная перемотка в обе стороны;
- слои с рисованием и текстовыми комментариями поверх видео, каждый на заданном диапазоне кадров;
- версии: у ролика хранятся все его рендеры; новая версия встаёт в B, прежняя — в A, любые две можно сравнить (меню у имени видео, `[` / `]`); файлы `walk_v2.mp4`, `walk_v3.mp4` рядом с `walk.mp4` сами становятся версиями одного ролика;
- статусы комментариев: открыт → исправлен (агент пишет, что сделал) → принят; принять или вернуть — одним кликом по значку в списке слоёв;
- луковая кожа (O): на паузе слабо видны соседние кадры — красным предыдущие, синим следующие;
- проекты `.duo` — со ссылками на видео или со встроенными видео;
- экспорт результата в MP4;
- работа вместе с ИИ-агентом: агент через `duo.exe` забирает ваши комментарии с привязкой к кадрам и скриншотами, добавляет новый рендер версией (`duo version`), отмечает исправленное (`duo fixed`) и отвечает (Справка → «Скопировать инструкцию для агента», в списке слоёв — «Отправить агенту»); `duo mcp` — то же самое как MCP-сервер (`claude mcp add duoplayer -- "путь\duo.exe" mcp`);
- папки на просмотр: откройте папку с роликами от ИИ-агента или коллеги — слева появится список с превью, отметками «просмотрено» и кнопкой «Готово — следующий» (Ctrl+Enter); новые файлы в папке появляются сами, всё сохраняется в папке (`duoplayer-review.json`), агент забирает комментарии по всем роликам через `duo comments --all`;
- автосохранение: папки и проекты сохраняются сами, при запуске открывается то, что было открыто; перерендеренное видео подхватывается само;
- обновление из релизов GitHub прямо из приложения.

Установка не нужна: скачайте `DuoPlayer.exe` (и `duo.exe` для агентов) со [страницы релизов](https://github.com/WhiteWh/DuoPlayer/releases/latest). Язык интерфейса меняется в настройках. Лицензия — GNU GPL v3 или новее.

DuoPlayer бесплатен. Если он экономит вам время, поддержите проект донатом в криптотокенах — адреса скоро появятся в разделе [Support](#support).
