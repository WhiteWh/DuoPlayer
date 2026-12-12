# DuoPlayer

Play two videos at once on Windows, side by side or one over the other, to compare takes, encodes, edits or reference footage frame by frame.

DuoPlayer ships as a single portable `.exe`: there is nothing to install. Decoding is done by Windows Media Foundation.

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

## Formats

Anything Windows Media Foundation can decode: MP4, MOV, MKV, AVI, WMV, WebM and others, with H.264, MPEG-4 and similar codecs out of the box. HEVC, AV1 and VP9 need the free video extensions from the Microsoft Store.

## Building

You need Rust 1.85 or newer (edition 2024) with the MSVC toolchain, on Windows 10 or 11.

```
cargo build --release
```

The result is `target\release\duoplayer.exe`. It is statically linked against the C runtime and has the icon and version information embedded.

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

---

## Кратко по-русски

DuoPlayer — плеер для Windows, который показывает два видео одновременно: рядом или наложением с регулируемой прозрачностью.

Возможности:
- режим одного видео — разбирать один ролик отдельно;
- у каждого видео своё начало, конец и скорость;
- пошаговый просмотр по кадрам и мгновенная перемотка в обе стороны;
- слои с рисованием и текстовыми комментариями поверх видео, каждый на заданном диапазоне кадров;
- проекты `.duo` — со ссылками на видео или со встроенными видео;
- экспорт результата в MP4.

Это один `.exe`, установка не нужна. Язык интерфейса меняется в настройках. Лицензия — GNU GPL v3 или новее.
