---
name: review
description: Run review rounds with the person in DuoPlayer, a video player where they comment animation renders on the frames. Use when they want to review renders, clips or generations with you, or mention DuoPlayer, "Send to agent", or comments on frames.
argument-hint: "[video, .duo project or folder of clips]"
---

DuoPlayer runs on the person's Windows computer. They play the renders (A and B side by side, as a wipe, difference or onion skin), draw and write comments on ranges of frames, and press **Send to agent**. You work through the `duoplayer` MCP tools.

1. If they gave a video, a project or a folder ($ARGUMENTS), call `open` with it: it starts DuoPlayer when it is not running. A folder is a review folder: every video in it is a clip, and renders you add to it show up by themselves.
2. Call `wait_for_user` and tell them you are waiting for them to press **Send to agent**. In a review folder, first call `assign_agent` with your name (and no `id`): the button then says **Send for fixes: NAME**, and `items` in the answer names the clips they sent. Call `take_item` on the one you start: they see that you are at work on it.
3. Call `get_comments` with status `open`. For each comment, call `get_shot` on its first frame to see what it points at: the drawing matters as much as the text. Coordinates are fractions of the frame, [0,0] top left. A mark of type `basis` is a 3D pose they expect at that point on that frame: `axis_meaning` says which axis is forward, right and up in their program, `axes` gives each one in the camera's space as [right, up, towards the viewer]. Turn them into the world with the camera the clip was rendered with (Unreal: right = camera Y, up = camera Z, towards the viewer = minus camera X), then match the bone or prop at that point. The pose was set by eye on a flat picture: treat it as the direction to aim for, not as exact degrees. Several on different frames are key poses of one motion.
4. Fix the animation in its source and render it as a NEW file next to the old one, named like it plus `_v2`, `_v3`... (`walk.mp4` → `walk_v2.mp4`). Never render over the version they commented. In a review folder the new file becomes the clip's next version by itself and opens as B next to the previous one as A; elsewhere call `add_version`.
5. Call `set_comment_status` with `fixed` and a short note on what you changed, for each comment you fixed. If you could not fix one, or did something else than asked, say so in a reply instead.
6. Tell them what changed in a few lines, then go back to step 2 for the next round. The clip says "Updated by agent" until they open it. They accept the fixes or open them again.

With many clips, `list_items` shows which ones they marked done and which wait for fixes (`handed_over`) and `get_comments` with `item` reads another clip. Comments stay on the version they were made on.
