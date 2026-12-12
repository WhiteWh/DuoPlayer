# DuoPlayer

Play two videos at once on Windows, side by side or one over the other, to compare takes, encodes, edits or reference footage frame by frame. Comment them with drawings and text tied to frames, and hand the comments to an AI agent that fixes the animation with you.

DuoPlayer is portable: there is nothing to install. Decoding is done by Windows Media Foundation.

## Download

Get `DuoPlayer.exe` from the [latest release](https://github.com/WhiteWh/DuoPlayer/releases/latest) and run it. Put `duo.exe` from the same release next to it if you work with AI agents. The zip has both, with this README and the license.

DuoPlayer checks for new versions at startup. When there is one, an **Update** button appears in the title bar: it downloads the new version, checks its SHA-256 against the release, and restarts into it. You can turn the check off in Help.

## Features

- **Three layouts**: side by side, B overlaid on A with adjustable opacity, or a single video at full size to go through one clip on its own.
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
- **Export** to MP4 (H.264): exports the side-by-side or overlay result with trim, speed and layers applied. It can use the original or a smaller size and a frame rate of your choice.
- **AI agents**: an agent such as Claude Code or Codex reads your comments with their frames and screenshots, replies with its own comments, and reloads the video after it renders a new version. See [Working with an AI agent](#working-with-an-ai-agent).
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
| ↑ / ↓ | opacity of B |
| S | swap A and B |
| L | loop |
| D | drawing on / off |
| P / A / T / E | pen / arrow / text / eraser |
| Ctrl + Z / Ctrl + Y | undo / redo drawing |
| Ctrl + N / O / S | new / open / save project |
| Ctrl + Shift + S | save project as |
| Ctrl + E | export video |

Opening files:
- Drop video files into the window: one file goes to a free slot, two files fill A and B.
- Drop a `.duo` file to open a project.
- You can also pass videos or a project on the command line.

## Working with an AI agent

DuoPlayer is meant for polishing animations together with an AI agent: you watch and comment, the agent reads the comments, fixes the animation and renders it again.

1. Open the rendered animation in DuoPlayer and comment it: draw on the frames, add text comments (T), each on the range of frames it is about.
2. In Help, press **Copy instructions for the agent** and paste them into the chat with your agent. They tell it where `duo.exe` is and how to use it.
3. When your comments are ready, press **Send to agent** in the layer list. The agent, waiting with `duo wait --sent`, gets them.
4. The agent renders a new version over the same file and runs `duo reload`. DuoPlayer reopens the video, keeping your comments; the agent can answer with comments of its own, drawn in cyan.

DuoPlayer keeps the video files open for reading only and lets other programs write them, so the animation can be rendered over the file while it is open.

### `duo` commands

Run `duo help` for the full list. Everything prints JSON.

| Command | What it does |
| --- | --- |
| `duo status` | the app and the open videos |
| `duo comments [--text]` | the videos and every comment: video A/B, frame range, time, text, shapes |
| `duo shots --out DIR [--ends] [--clean]` | `DIR/comments.json` and a PNG of each comment on its first frame (`--ends`: also its last frame; `--clean`: also without drawings) |
| `duo shot --video A --frame 120 --out f.png` | any frame as PNG, with or without the comments (`--layers all\|none`) |
| `duo wait --sent` | waits until you press **Send to agent** |
| `duo wait` | waits until the comments change |
| `duo comment --video A --frames 40-60 --text "..." [--at X,Y] [--arrow X0,Y0,X1,Y1]` | adds a comment |
| `duo delete ID` | removes a comment |
| `duo open FILE [FILE]` / `duo reload` | opens videos or a project / reopens the videos from disk |
| `duo seek --video A --frame N`, `duo play`, `duo pause` | moves the playhead, plays |

Coordinates are fractions of the video frame, `[0,0]` at the top left and `[1,1]` at the bottom right; comments also give them in pixels of the video (`points_px`). Frame numbers count from 0.

### Local API

`duo` talks to the app over HTTP on `127.0.0.1`, so any tool can do the same. While DuoPlayer runs, `%APPDATA%\DuoPlayer\api.json` holds the port (47651 when it is free) and a token that changes every run. Every request needs `Authorization: Bearer <token>`.

```
curl -H "Authorization: Bearer <token>" http://127.0.0.1:47651/v1/comments
```

`GET /v1` lists the endpoints. The API only answers on this computer and refuses requests coming from web pages. You can turn it off in Help (**Let AI agents connect**).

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

## License

DuoPlayer is free software: you can redistribute it and/or modify it under the terms of the GNU General Public License as published by the Free Software Foundation, either version 3 of the License, or (at your option) any later version. See [LICENSE](LICENSE).

## Support

DuoPlayer is free. If it saves you time at work, please consider a donation in crypto tokens: it keeps the project going.

Donation addresses will be listed here soon.

---

## Кратко по-русски

DuoPlayer — плеер для Windows, который показывает два видео одновременно: рядом или наложением с регулируемой прозрачностью.

Возможности:
- режим одного видео — разбирать один ролик отдельно;
- у каждого видео своё начало, конец и скорость;
- пошаговый просмотр по кадрам и мгновенная перемотка в обе стороны;
- слои с рисованием и текстовыми комментариями поверх видео, каждый на заданном диапазоне кадров;
- проекты `.duo` — со ссылками на видео или со встроенными видео;
- экспорт результата в MP4;
- работа вместе с ИИ-агентом: агент через `duo.exe` забирает ваши комментарии с привязкой к кадрам и скриншотами, отвечает своими комментариями и перезагружает видео, когда отрендерит новую версию (Справка → «Скопировать инструкцию для агента», в списке слоёв — «Отправить агенту»);
- обновление из релизов GitHub прямо из приложения.

Установка не нужна: скачайте `DuoPlayer.exe` (и `duo.exe` для агентов) со [страницы релизов](https://github.com/WhiteWh/DuoPlayer/releases/latest). Язык интерфейса меняется в настройках. Лицензия — GNU GPL v3 или новее.

DuoPlayer бесплатен. Если он экономит вам время, поддержите проект донатом в криптотокенах — адреса скоро появятся в разделе [Support](#support).
