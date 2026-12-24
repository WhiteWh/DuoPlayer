//! Interface strings. English is the default; the language is picked in Settings.
//!
//! Templates use `{}` placeholders, filled in order by [`fill`].

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Lang {
    #[default]
    En,
    Ru,
}

impl Lang {
    pub const ALL: [Lang; 2] = [Lang::En, Lang::Ru];

    /// The language's name in itself.
    pub fn native_name(self) -> &'static str {
        match self {
            Lang::En => "English",
            Lang::Ru => "Русский",
        }
    }

    pub fn tr(self) -> &'static Tr {
        match self {
            Lang::En => &EN,
            Lang::Ru => &RU,
        }
    }
}

/// Replaces the `{}` placeholders of `template` with `args`, in order.
pub fn fill(template: &str, args: &[&dyn std::fmt::Display]) -> String {
    let mut out = String::with_capacity(template.len() + 16);
    let mut args = args.iter();
    let mut rest = template;
    while let Some(i) = rest.find("{}") {
        out.push_str(&rest[..i]);
        match args.next() {
            Some(a) => out.push_str(&a.to_string()),
            None => out.push_str("{}"),
        }
        rest = &rest[i + 2..];
    }
    out.push_str(rest);
    out
}

macro_rules! strings {
    ($($key:ident: $en:expr, $ru:expr;)*) => {
        pub struct Tr {
            $(pub $key: &'static str,)*
        }
        pub static EN: Tr = Tr { $($key: $en,)* };
        pub static RU: Tr = Tr { $($key: $ru,)* };
    };
}

strings! {
    // Title bar
    side_by_side: "Side by side", "Рядом";
    side_by_side_tip: "Left and right (1)", "Слева и справа (1)";
    overlay: "Overlay", "Наложение";
    overlay_tip: "B on top of A (2)", "B поверх A (2)";
    single: "Single", "Одно";
    single_tip: "One video, full size, to go through it alone (3)", "Одно видео во весь размер — разбирать его отдельно (3)";
    show_video: "Show video {}", "Показать видео {}";
    opacity: "Opacity", "Прозрачность";
    opacity_tip: "Opacity of video B (↑ / ↓)", "Непрозрачность видео B (↑ / ↓)";
    swap_tip: "Swap videos A and B (S)", "Поменять видео A и B местами (S)";
    draw: "Draw", "Рисовать";
    draw_tip: "Overlay layers: draw on the videos (D)", "Слои поверх видео: рисование (D)";
    export: "Export", "Экспорт";
    export_tip: "Export the result as an MP4 video (Ctrl+E)", "Сохранить результат в видео MP4 (Ctrl+E)";
    settings: "Settings", "Настройки";
    language: "Language", "Язык";
    help: "Keyboard shortcuts", "Горячие клавиши";
    shortcuts: "Space\tplay / pause\n← / →\tprevious / next frame\nShift + ← / →\t±1 second\nHome / End\tstart / end\n1 / 2 / 3\tside by side / overlay / single\nW / X\twipe / difference\n↑ / ↓\topacity, wipe, gain\nO\tonion skin\nWheel / middle drag\tzoom / move the picture\nZ or 0\tfit the picture\nH / G\tmirror / shades of grey\nM\tsound on / off\n[ / ]\tprevious / next pair of versions\nShift + , / .\tprevious / next beat\nShift + S\tsync by beats\nC\tcompare beat by beat\nS\tswap A and B\nL\tloop\nD\tdrawing on / off\nP / A / R / T / E\tpen / arrow / 3D basis / text / eraser\nCtrl + Z / Y\tundo / redo drawing\nCtrl + N / O / S\tnew / open / save project\nCtrl + Shift + O\topen a review folder\nB\tprojects panel\nPgUp / PgDn\tprevious / next clip\nCtrl + Enter\tdone, next clip\nCtrl + E\texport video",
        "Пробел\tпуск / пауза\n← / →\tкадр назад / вперёд\nShift + ← / →\t±1 секунда\nHome / End\tв начало / в конец\n1 / 2 / 3\tрядом / наложение / одно\nW / X\tшторка / разница\n↑ / ↓\tпрозрачность, шторка, усиление\nO\tкалька\nКолесо / средняя кнопка\tзум / сдвиг картинки\nZ или 0\tвписать картинку\nH / G\tотражение / оттенки серого\nM\tзвук вкл. / выкл.\n[ / ]\tпредыдущая / следующая пара версий\nShift + , / .\tпредыдущий / следующий бит\nShift + S\tсинхронизация по битам\nC\tсравнение по битам\nS\tпоменять A и B\nL\tповтор\nD\tрисование вкл. / выкл.\nP / A / R / T / E\tперо / стрелка / 3D-базис / текст / ластик\nCtrl + Z / Y\tотменить / повторить рисование\nCtrl + N / O / S\tновый / открыть / сохранить проект\nCtrl + Shift + O\tоткрыть папку на просмотр\nB\tпанель проектов\nPgUp / PgDn\tпредыдущий / следующий ролик\nCtrl + Enter\tготово, следующий ролик\nCtrl + E\tэкспорт видео";
    drop_help: "Drop video files into the window: one goes to a free slot, two fill A and B. A frame of a numbered image sequence (PNG, JPG, EXR) brings the whole sequence. Drop a .duo file to open a project, a folder to review its clips.",
        "Видео можно перетащить в окно: один файл — в свободный слот, два — сразу в A и B. Кадр нумерованной секвенции (PNG, JPG, EXR) откроет всю секвенцию. Файл .duo откроет проект, папка — её ролики на просмотр.";
    minimize: "Minimize", "Свернуть";
    maximize: "Maximize", "Развернуть";
    restore: "Restore", "Восстановить";
    close: "Close", "Закрыть";

    // Project
    untitled: "Untitled", "Без названия";
    not_saved_yet: "The project has not been saved yet", "Проект ещё не сохранён";
    new_project: "New project", "Новый проект";
    open_project: "Open project…", "Открыть проект…";
    recent: "Recent projects", "Недавние проекты";

    // Projects panel and review folders
    projects: "Projects", "Проекты";
    projects_tip: "Projects and review folders (B)", "Проекты и папки на просмотр (B)";
    hide_panel: "Hide the panel (B)", "Скрыть панель (B)";
    open_folder: "Open folder to review…", "Открыть папку на просмотр…";
    close_folder: "Close the folder", "Закрыть папку";
    folder_hint: "Open a folder of clips — rendered by an AI agent or sent by a colleague — to go through them one by one and comment. Everything is saved in the folder as you go.",
        "Откройте папку с роликами — от ИИ-агента или коллеги, — чтобы отсмотреть и откомментировать их по очереди. Всё сохраняется в папке само.";
    recent_folders: "Recent folders", "Недавние папки";
    reviewed_of: "{} of {} reviewed", "Просмотрено {} из {}";
    filter_all: "All", "Все";
    filter_to_review: "To review", "К просмотру";
    filter_done: "Done", "Готово";
    folder_empty: "No videos in this folder yet. New ones appear here as they are added.", "В папке пока нет видео. Новые появятся здесь сами.";
    nothing_here: "Nothing here", "Здесь пусто";
    done_next: "Done — next clip", "Готово — следующий";
    done_next_tip: "Mark this clip as reviewed and open the next one to review (Ctrl+Enter)", "Отметить ролик просмотренным и открыть следующий (Ctrl+Enter)";
    all_reviewed: "All clips are reviewed", "Все ролики просмотрены";
    file_missing: "file not found", "файл не найден";
    n_comments: "{} comments", "комментариев: {}";
    one_comment: "1 comment", "1 комментарий";
    added_by: "from {}", "от {}";
    updated_n: "updated: {}", "обновлено: {}";
    updated_by_agent: "Updated by agent", "Обновлено агентом";
    updated: "Updated", "Обновлено";
    update_again: "rendered again", "перерендерено";
    update_fixed: "fixed: {}", "исправлено: {}";
    update_replies: "replies: {}", "ответов: {}";
    update_comments: "comments: {}", "комментариев: {}";
    just_now: "just now", "только что";
    minutes_ago: "{} min ago", "{} мин назад";
    hours_ago: "{} h ago", "{} ч назад";
    days_ago: "{} d ago", "{} дн назад";
    hand_off: "Send for fixes: {}", "Отдать на правки: {}";
    hand_off_again: "Send again: {}", "Отдать ещё раз: {}";
    hand_off_tip: "Send this clip and its open comments to {}. It answers with a new version, and the clip is marked “Updated by agent”.", "Отдать этот ролик с открытыми комментариями: {}. В ответ придёт новая версия, и на ролике появится «Обновлено агентом».";
    hand_off_session: "session {}", "сессия {}";
    handed: "Sent for fixes: {}", "Отдано на правки: {}";
    handed_taken: "Being fixed: {}", "Правит: {}";
    handed_failed: "Not delivered: {}", "Не доставлено: {}";
    handed_failed_tip: "The message did not reach the session: {}. The clip stays handed over: the agent can still fetch it (duo wait --sent), or send it again.", "Сообщение не дошло до сессии: {}. Ролик остаётся отданным: агент может забрать его сам (duo wait --sent), или отдайте ещё раз.";
    handed_unsure: "Delivery not confirmed: {}", "Доставка не подтверждена: {}";
    handed_unsure_tip: "The message may have reached the session: {}. Ask there before sending it again.", "Сообщение могло дойти до сессии: {}. Спросите там, прежде чем отдавать ещё раз.";
    hand_off_cancel: "No longer sent for fixes", "Снять отметку «отдано»";
    fixes_clip: "Fixed by {}", "Правит {}";
    msg_head: "[DuoPlayer] The clip “{}” is handed to you for fixes. Review folder: {}; clip id: {}{}.", "[DuoPlayer] Ролик «{}» отдан тебе на правки. Папка: {}; id ролика: {}{}.";
    msg_version: "; newest version: {}", "; последняя версия: {}";
    msg_comments: "Comments to fix ({}):", "Комментарии к исправлению ({}):";
    msg_new_comments: "New comments ({}):", "Новые комментарии ({}):";
    msg_known: "Handed over before and still open: {}", "Отданы раньше и ещё открыты: {}";
    msg_shown: "On screen: {}", "На экране: {}";
    msg_old: "on {}, there is a newer {}", "на {}, есть новее: {}";
    msg_no_comments: "It has no open comments.", "Открытых комментариев нет.";
    msg_comment: "#{} [{}, frames: {}] {}", "#{} [{}, кадры: {}] {}";
    msg_drawing: "(a drawing, see the frame)", "(рисунок, смотри кадр)";
    msg_and_drawing: "(+ a drawing)", "(+ рисунок)";
    msg_basis: "3D basis at {}%, {}% of the frame, how it should be turned there; {} axes ({}). On the picture: {}",
        "3D-базис в точке {}%, {}% кадра: как там должно быть повёрнуто; оси {} ({}). На картинке: {}";
    msg_more: "...and {} more: duo comments --open --item {}", "...и ещё {}: duo comments --open --item {}";
    you_user: "the person", "пользователь";
    msg_steps: "1. duo take {} — shows that you are on it.\n2. duo shots --item {} --open --ends --out DIR — the frames with the drawings.\n3. Put the new render next to the old one as the next version (NAME_v2, NAME_v3...), or: duo version FILE --item {}\n4. duo fixed COMMENT_ID --item {} --note \"what changed\" — for each comment.", "1. duo take {} — покажет, что ролик в работе.\n2. duo shots --item {} --open --ends --out DIR — кадры с рисунками.\n3. Новый рендер положи рядом со старым следующей версией (NAME_v2, NAME_v3...) или: duo version FILE --item {}\n4. duo fixed ID_КОММЕНТАРИЯ --item {} --note \"что изменено\" — на каждый комментарий.";
    status_new: "Not opened yet", "Ещё не открывался";
    status_seen: "Opened", "Открывался";
    status_done: "Reviewed", "Просмотрен";
    mark_done: "Mark as reviewed", "Отметить просмотренным";
    mark_not_done: "Mark as not reviewed", "Снять отметку";
    show_in_folder: "Show in folder", "Показать в папке";
    remove_from_list: "Remove from the list", "Убрать из списка";
    show_removed: "Return removed clips: {}", "Вернуть убранные: {}";
    saved_in_folder: "Saved in the review folder", "Сохранено в папке";
    autosave_setting: "Save projects automatically", "Сохранять проекты автоматически";
    restore_setting: "Reopen the last project at startup", "Открывать последний проект при запуске";
    save: "Save", "Сохранить";
    save_as: "Save as…", "Сохранить как…";
    project_filter: "DuoPlayer project", "Проект DuoPlayer";
    save_title: "Save project", "Сохранение проекта";
    link_title: "Link to video files", "Ссылки на видеофайлы";
    link_desc: "A small project file. The videos stay where they are — moving or deleting them breaks the project.",
        "Маленький файл проекта. Видео остаются на своих местах — если их переместить или удалить, проект их не найдёт.";
    embed_title: "Embed videos in the project", "Видео внутри проекта";
    embed_desc: "One self-contained file you can move or send to someone. Size: about {}.",
        "Один самодостаточный файл — его можно переносить и пересылать. Размер: около {}.";
    extract_note: "Video {} is stored inside the current project; it will be saved as a separate file next to the project.",
        "Видео {} сейчас хранится внутри проекта; оно будет сохранено отдельным файлом рядом с проектом.";
    missing_note: "Video {} was not found, so it cannot be embedded.", "Видео {} не найдено, его нельзя встроить.";
    choose_location: "Save…", "Сохранить…";
    cancel: "Cancel", "Отмена";
    ok: "OK", "OK";
    saving: "Saving the project…", "Сохраняю проект…";
    progress_of: "{} of {}", "{} из {}";
    save_failed: "Could not save the project", "Не удалось сохранить проект";
    open_failed: "Could not open the project", "Не удалось открыть проект";
    not_a_project: "This file is not a DuoPlayer project, or it is damaged.", "Это не проект DuoPlayer, или файл повреждён.";
    newer_project: "This project was made by a newer version of DuoPlayer.", "Проект создан более новой версией DuoPlayer.";
    unsaved_title: "Save changes to “{}”?", "Сохранить изменения в «{}»?";
    unsaved_untitled: "Save this project?", "Сохранить проект?";
    unsaved_desc: "If you don't save, your changes will be lost.", "Если не сохранить, изменения пропадут.";
    dont_save: "Don't save", "Не сохранять";
    bytes_kb: "KB", "КБ";
    bytes_mb: "MB", "МБ";
    bytes_gb: "GB", "ГБ";

    // Transport
    to_start: "To start (Home)", "В начало (Home)";
    step_back: "Previous frame (←)", "Кадр назад (←)";
    step_fwd: "Next frame (→)", "Кадр вперёд (→)";
    play: "Play (Space)", "Воспроизвести (Пробел)";
    pause: "Pause (Space)", "Пауза (Пробел)";
    loop_on: "Loop is on (L)", "Повтор включён (L)";
    loop_off: "Loop is off (L)", "Повтор выключен (L)";
    more: "More", "Ещё";
    menu_loop: "Loop", "Повтор";
    menu_flip: "Mirror", "Отразить";
    menu_gray: "Shades of grey", "Оттенки серого";
    menu_sound: "Sound", "Звук";
    pairs: "Play as pairs", "Играть парой";
    pairs_tip: "Play and the timeline go beat by beat: each beat starts on A and B together, B sped up or slowed down to match A; dragging the timeline snaps to the beats. The same as the comparison (C).",
        "Проигрывание и таймлайн идут по битам: каждый бит начинается на A и B одновременно, B ускорена или замедлена под A; бегунок прилипает к битам. То же, что сравнение (C).";

    // Slot cards
    video_n: "Video {}", "Видео {}";
    remove_video: "Remove video", "Убрать видео";
    open: "Open", "Открыть";
    replace: "Replace", "Заменить";
    position_tip: "Frame and position in the file", "Кадр и позиция в файле";
    fps: "fps", "к/с";
    frame_short: "fr. {}", "к. {}";
    embedded_tip: "Stored inside the project file", "Хранится внутри файла проекта";
    opening: "Opening…", "Открываю…";
    empty_hint: "Drop a file into the window or click “Open”", "Перетащите файл в окно или нажмите «Открыть»";
    start: "Start", "Начало";
    from_here: "From here", "Отсюда";
    from_here_tip: "Start = current frame", "Начало = текущий кадр";
    end: "End", "Конец";
    to_here: "To here", "Досюда";
    to_here_tip: "End = current frame (inclusive)", "Конец = текущий кадр (включительно)";
    reset_trim: "Reset trim", "Сбросить обрезку";
    speed: "Speed", "Скорость";
    custom_speed_tip: "Custom speed: drag, or click and type", "Своя скорость: тяните или кликните и введите число";
    custom_speed: "Custom", "Своя";
    speed_menu_tip: "Speed: click for presets, drag to adjust", "Скорость: щелчок — варианты, тяните — точнее";
    time_tip: "Drag, or click and type a time (min:sec.ms)", "Тяните мышью или кликните и введите время (мин:сек.мс)";
    video_dialog: "Video {}", "Видео {}";
    video_filter: "Video", "Видео";
    image_filter: "Images and frame sequences", "Картинки и секвенции кадров";
    seq_fps_setting: "Frame sequences, frames per second", "Секвенции кадров, кадров в секунду";
    all_files: "All files", "Все файлы";

    // Viewport
    placeholder_hint: "Drop a file here or click to choose", "Перетащите файл сюда или нажмите, чтобы выбрать";
    loading: "Loading…", "Загрузка…";
    cant_open: "Could not open", "Не удалось открыть";
    not_loaded: "Video {} is not loaded — click to open", "Видео {} не загружено — нажмите, чтобы открыть";
    err_not_found: "File not found", "Файл не найден";
    err_unsupported: "Unsupported file format", "Формат файла не поддерживается";
    err_decoder: "No decoder for this video. For HEVC / AV1 / VP9, install the extensions from the Microsoft Store",
        "Нет декодера для этого видео. Для HEVC / AV1 / VP9 установите расширения из Microsoft Store";
    err_no_video: "The file has no video track", "В файле нет видеодорожки";
    err_other: "Could not open the video: {}", "Не удалось открыть видео: {}";
    err_decode: "The video opened, but its frames could not be decoded: {}", "Видео открылось, но его кадры не декодируются: {}";

    // Drag and drop
    release: "Release to open", "Отпустите, чтобы открыть";
    drop_two: "The first file goes to A, the second to B", "Первый файл — в A, второй — в B";
    drop_into: "The file will open in slot {}", "Файл откроется в слоте {}";
    drop_ask: "Both slots are taken — you will choose which one to replace", "Оба слота заняты — спрошу, какой заменить";
    drop_project: "The project will open", "Откроется проект";
    where_open: "Where to open the file?", "Куда открыть файл?";
    into_slot: "Slot {}", "В слот {}";

    // Layers
    layers: "Layers", "Слои";
    tool_pen: "Pen (P)", "Перо (P)";
    tool_line: "Line", "Линия";
    tool_arrow: "Arrow (A)", "Стрелка (A)";
    tool_rect: "Rectangle", "Прямоугольник";
    tool_ellipse: "Ellipse", "Эллипс";
    tool_eraser: "Eraser (E)", "Ластик (E)";
    tool_text: "Text comment (T): click to type, drag to move; Enter finishes, Shift+Enter for a new line",
        "Текстовый комментарий (T): щёлкните и пишите, тяните — двигать; Enter — готово, Shift+Enter — новая строка";
    tool_basis: "3D basis with a box (R): click to place; drag a ring to turn around its axis (Shift: by 15°), a tip to aim the axis, a square to stretch the box (Shift: both sides), the box itself to move, outside to turn freely; Delete removes it",
        "3D-базис с коробкой (R): щёлкните, чтобы поставить; тяните кольцо — поворот вокруг оси (Shift — по 15°), стрелку — направить ось, квадратик — размер коробки (Shift — с двух сторон), саму коробку — сдвинуть, мимо — вращать свободно; Delete — удалить";
    basis_unreal: "Unreal: X forward, Y right, Z up; left-handed. An actor looks along +X, a character's mesh usually along +Y",
        "Unreal: X вперёд, Y вправо, Z вверх; левая система. Актёр смотрит по +X, меш персонажа обычно по +Y";
    basis_unity: "Unity: X right, Y up, Z forward; left-handed. A character looks along +Z. The same in Cinema 4D",
        "Unity: X вправо, Y вверх, Z вперёд; левая система. Персонаж смотрит по +Z. Так же в Cinema 4D";
    basis_blender: "Blender: X right, Y forward (into the front view), Z up; right-handed. A character usually looks along -Y. The same in 3ds Max",
        "Blender: X вправо, Y вперёд (вглубь вида спереди), Z вверх; правая система. Персонаж обычно смотрит по −Y. Так же в 3ds Max";
    basis_maya: "Maya: X right, Y up, Z back (out of the front view); right-handed. A character usually looks along +Z. The same in MotionBuilder, Houdini and Godot",
        "Maya: X вправо, Y вверх, Z назад (из вида спереди на вас); правая система. Персонаж обычно смотрит по +Z. Так же в MotionBuilder, Houdini и Godot";
    basis_axis_words: "right\tleft\tup\tdown\tforward\tback", "вправо\tвлево\tвверх\tвниз\tвперёд\tназад";
    basis_left: "left-handed", "левая";
    basis_right: "right-handed", "правая";
    basis_reset_turn: "Turn it back as a new one", "Вернуть исходный поворот";
    basis_reset: "Reset", "Сброс";
    basis_reset_tip: "The turn, the box and the line width as of a new one; it stays where it is", "Вернуть исходные поворот, размер коробки и толщину; место не меняется";
    basis_words: "right\tleft\tup\tdown\tto the viewer\taway", "вправо\tвлево\tвверх\tвниз\tна зрителя\tот зрителя";
    color: "Color", "Цвет";
    custom_color: "Any color", "Любой цвет";
    thickness: "Size", "Толщина";
    palette_grip: "Drag to move the tools", "Перетащите, чтобы передвинуть панель";
    finish_drawing: "Finish drawing (D)", "Закончить рисование (D)";
    add_layer: "Add a layer from the current frame", "Добавить слой с текущего кадра";
    layer_on: "Layer on video {}", "Слой на видео {}";
    layer_n: "Layer {}", "Слой {}";
    show_list: "Show the layers", "Показать слои";
    hide_list: "Hide the layers", "Скрыть слои";
    resize_list: "Drag to show more or fewer layers; double-click for three", "Тяните, чтобы показать больше или меньше слоёв; двойной щелчок — три";
    handle_from: "First frame {} ({})\nDrag, or double-click to type a frame", "Первый кадр {} ({})\nТяните или дважды щёлкните, чтобы ввести кадр";
    handle_to: "Last frame {} ({})\nDrag, or double-click to type a frame", "Последний кадр {} ({})\nТяните или дважды щёлкните, чтобы ввести кадр";
    bar_tip: "Frames {}–{}: drag to move the layer, right-click for more", "Кадры {}–{}: тяните, чтобы сдвинуть слой; правый щелчок — ещё";
    outside_trim: "The layer is outside the trimmed part of the video", "Слой вне обрезанной части видео";
    start_here: "Start at the current frame", "Начинать с текущего кадра";
    end_here: "End at the current frame", "Заканчивать на текущем кадре";
    whole_video: "Whole video", "Всё видео";
    hide_layer: "Hide layer", "Скрыть слой";
    show_layer: "Show layer", "Показать слой";
    delete_layer: "Delete layer", "Удалить слой";
    clear_layer: "Erase the drawing", "Стереть рисунок";
    undo: "Undo (Ctrl+Z)", "Отменить (Ctrl+Z)";
    redo: "Redo (Ctrl+Y)", "Повторить (Ctrl+Y)";
    no_layers: "Pick a tool and draw on a video: a layer starting at the current frame is created for you.",
        "Выберите инструмент и рисуйте прямо на видео — слой с текущего кадра создастся сам.";
    video_missing: "video {} is not loaded", "видео {} не загружено";

    // Export
    export_title: "Export video", "Экспорт видео";
    export_layout: "Layout", "Компоновка";
    only_video: "Only {}", "Только {}";
    export_size: "Size", "Размер";
    export_original: "Original", "Исходный";
    export_fps: "Frame rate", "Частота кадров";
    export_layers: "Draw the overlay layers", "Рисовать слои";
    export_summary: "{} × {} · {} fps · {} · H.264 MP4", "{} × {} · {} к/с · {} · H.264 MP4";
    export_button: "Export…", "Экспортировать…";
    exporting: "Exporting the video…", "Экспортирую видео…";
    frame_of: "Frame {} of {}", "Кадр {} из {}";
    export_done: "The video is ready", "Видео готово";
    export_failed: "Could not export the video", "Не удалось экспортировать видео";
    mp4_filter: "MP4 video", "Видео MP4";
    export_nothing: "Open at least one video to export.", "Откройте хотя бы одно видео для экспорта.";
    // Help: updates, AI agents, license, support
    help_tip: "Help: shortcuts, updates, AI agents, license", "Справка: клавиши, обновления, ИИ-агенты, лицензия";
    updates: "Updates", "Обновления";
    current_version: "Version {}", "Версия {}";
    checking: "Checking for updates…", "Проверяю обновления…";
    up_to_date: "This is the latest version.", "Это последняя версия.";
    update_available: "DuoPlayer {} is available", "Доступен DuoPlayer {}";
    update_button: "Update to {}", "Обновить до {}";
    downloading: "Downloading the update… {}%", "Загружаю обновление… {}%";
    update_installed: "Version {} is installed and starts with the next launch.", "Версия {} установлена и запустится при следующем старте.";
    update_failed: "Could not update: {}", "Не удалось обновить: {}";
    update_error: "Update failed", "Обновление не удалось";
    install_update: "Install and restart", "Установить и перезапустить";
    restart_update: "Restart to update", "Перезапустить с обновлением";
    check_updates: "Check for updates", "Проверить обновления";
    all_releases: "All versions", "Все версии";
    whats_new: "What's new", "Что нового";
    auto_update: "Check for updates at startup", "Проверять обновления при запуске";
    agents: "AI agents", "ИИ-агенты";
    agents_text: "An AI agent (Claude Code, Codex and the like) can read your comments with their frames and screenshots, wait until you send them, add its new render as the next version (shown as B next to the old one as A), mark the comments it fixed for you to accept, and reply. It uses duo.exe, which comes with DuoPlayer, from the command line or as an MCP server (duo mcp).",
        "ИИ-агент (Claude Code, Codex и подобные) может забирать ваши комментарии с привязкой к кадрам и скриншотами, ждать, пока вы их отправите, добавлять свой новый рендер следующей версией (она встаёт в B, прежняя — в A), отмечать исправленные комментарии, чтобы вы их приняли, и отвечать. Для этого у него есть duo.exe, который идёт вместе с DuoPlayer: из командной строки или как MCP-сервер (duo mcp).";
    agents_port: "Waiting for agents at {}", "Ждёт агентов на {}";
    agents_off: "Agents cannot connect: turned off below.", "Агенты не могут подключиться: выключено ниже.";
    copy_agent: "Copy instructions for the agent", "Скопировать инструкцию для агента";
    copy_agent_tip: "Paste them into the chat with your agent", "Вставьте её в чат с агентом";
    api_setting: "Let AI agents connect (only from this computer)", "Разрешить подключение ИИ-агентов (только с этого компьютера)";
    send_agent: "Send to agent", "Отправить агенту";
    send_agent_tip: "Hand your comments to the AI agent: it gets them with duo wait --sent", "Передать комментарии ИИ-агенту: он получит их через duo wait --sent";
    sent: "Sent", "Отправлено";
    copied: "Copied", "Скопировано";
    copy: "Copy", "Копировать";
    license: "License", "Лицензия";
    license_text: "DuoPlayer is free software under the GNU General Public License, version 3 or later: you may use, study, share and change it. It comes with no warranty.",
        "DuoPlayer — свободная программа под лицензией GNU GPL версии 3 или новее: её можно использовать, изучать, распространять и изменять. Поставляется без гарантий.";
    license_name: "GNU GPL v3", "GNU GPL v3";
    source_code: "Source code", "Исходный код";
    support: "Support DuoPlayer", "Поддержать DuoPlayer";
    support_text: "DuoPlayer is free. If it saves you time at work, please consider a donation in crypto tokens: it keeps the project going.",
        "DuoPlayer бесплатен. Если он экономит вам время в работе, поддержите проект донатом в криптотокенах — это помогает ему развиваться.";
    support_addresses: "Donation addresses", "Адреса для донатов";

    // Overlay modes, onion skin
    blend_opacity_tip: "See-through: B over A (2)", "Сквозь: B поверх A (2)";
    blend_wipe_tip: "Wipe: A on the left, B on the right of a line you drag (W)", "Шторка: A слева, B справа от линии, её можно двигать (W)";
    blend_diff_tip: "Difference: black where the frames match, bright where they differ (X)", "Разница: чёрное там, где кадры совпадают, светлое — где отличаются (X)";
    wipe_tip: "Drag the line to move the wipe (↑ / ↓)", "Потяните линию, чтобы сдвинуть шторку (↑ / ↓)";
    gain: "Gain", "Усиление";
    gain_tip: "Brightens small differences (↑ / ↓)", "Делает заметнее мелкие отличия (↑ / ↓)";
    onion_tip: "Onion skin: ghosts of the frames before (red) and after (blue), while paused (O). Right click: how many", "Калька: призраки кадров до (красные) и после (синие) на паузе (O). Правый клик — сколько кадров";
    onion_overlay_tip: "Onion skin works side by side and in the single view", "Калька работает в режимах «Рядом» и «Одно»";
    onion_frames: "{} frames each side", "По {} кадра с каждой стороны";
    onion_off: "Off", "Выключить";

    // Versions
    versions_tip: "The version shown: click to compare another one ([ / ] step through pairs)", "Показанная версия: нажмите, чтобы сравнить другую ([ / ] — листать пары)";
    versions_in: "Versions — shown in {}", "Версии — показать в {}";
    comments_short: "{} comm.", "комм.: {}";
    add_version: "Add a version…", "Добавить версию…";
    as_new_version: "As a new version", "Как новую версию";
    as_new_version_tip: "Keep both: the new one is shown as B next to the one before it as A", "Сохранить обе: новая будет в B, предыдущая — в A";
    new_version: "New version {}: on the right, the one before it on the left", "Новая версия {}: справа, предыдущая — слева";
    n_open: "{} to fix", "к исправлению: {}";

    // Comment states
    state_open_tip: "To fix. Click when it is fine: accepted", "Нужно исправить. Нажмите, когда всё хорошо — принято";
    state_fixed_tip: "Fixed by {} — check it. Click to accept", "Исправлено ({}) — проверьте. Нажмите, чтобы принять";
    state_accepted_tip: "Accepted. Click to open it again", "Принято. Нажмите, чтобы вернуть в работу";
    accept: "Accept", "Принять";
    reopen: "Not fixed: open again", "Не исправлено — вернуть";
    mark_fixed: "Mark as fixed", "Отметить исправленным";
    replies: "Replies", "Ответы";
    you: "you", "вы";

    // How the picture is looked at
    flip_tip: "Mirror the picture left to right: poses and silhouettes look fresh (H)", "Отразить картинку по горизонтали: позы и силуэты видны свежим глазом (H)";
    gray_tip: "Shades of grey: light and shadow without colour (G)", "Оттенки серого: свет и тень без цвета (G)";
    sound_tip: "Sound {}% (M)", "Звук {}% (M)";
    muted_tip: "Sound off (M)", "Звук выключен (M)";
    hear_tip: "Hear this video", "Слушать это видео";
    heard_tip: "The sound you hear is this video's", "Слышен звук этого видео";
    view_mirrored: "Mirrored", "Отражено";
    view_gray: "Grey", "Ч/б";
    view_reset_tip: "Wheel: zoom; middle button (or left, zoomed in): move. Click: back to the plain picture (Z: fit)", "Колесо — масштаб, средняя кнопка (или левая при увеличении) — сдвиг. Нажмите, чтобы вернуть обычный вид (Z — вписать)";
    // Title screen
    welcome_tagline: "Compare two videos frame by frame, comment on them, and fix them together with an AI agent.",
        "Сравнивайте два видео кадр за кадром, комментируйте и правьте их вместе с ИИ-агентом.";
    welcome_text: "Side by side, one over the other, with a wipe or as the difference of the two: for animation renders, takes, encodes and edits. Comments are drawn right on the frames, each on its own range of frames.",
        "Рядом, одно поверх другого, шторкой или разницей кадров — для рендеров анимации, дублей, кодировок и монтажа. Комментарии рисуются прямо на кадрах, каждый на своём отрезке.";
    welcome_how: "How to use it", "Как пользоваться";
    welcome_open_title: "Open", "Откройте";
    welcome_open_text: "Drop one or two videos into the window, an image sequence, or a whole folder of clips.",
        "Перетащите в окно одно или два видео, секвенцию картинок или целую папку с роликами.";
    welcome_compare_title: "Compare", "Сравните";
    welcome_compare_text: "1 / 2 / 3: side by side, overlay, single. W: wipe, X: difference. Space plays, ← → step frame by frame.",
        "1 / 2 / 3 — рядом, наложение, одно видео. W — шторка, X — разница. Пробел — играть, ← → — по кадру.";
    welcome_comment_title: "Comment", "Прокомментируйте";
    welcome_comment_text: "Turn on drawing (D) and draw or write on the frame. Each comment stays on its range of frames.",
        "Включите рисование (D) и рисуйте или пишите прямо на кадре. Комментарий живёт на своём отрезке кадров.";
    welcome_agent_title: "Fix with an agent", "Правьте с агентом";
    welcome_agent_text: "In Help, copy the instructions for your agent, then press Send to agent. Its fix comes back as the next version, next to the one before.",
        "В справке скопируйте инструкцию для агента, потом нажмите «Отправить агенту». Исправление придёт следующей версией рядом с прежней.";
    welcome_help: "All keys and help: the ? button at the top right.", "Все клавиши и справка — кнопка ? справа вверху.";
    welcome_start: "Start", "Начать";
    welcome_open_video: "Open a video…", "Открыть видео…";
    welcome_open_folder: "Open a folder…", "Открыть папку…";
    tokens_label: "To the author, for tokens", "Автору на токены";
    tokens_soon: "the address is coming soon", "адрес скоро появится";

    // Beats: events of A checked on B
    beats: "Beats", "Биты";
    beat_sync: "Sync", "Синхр.";
    beat_sync_tip: "Sync by beats (Shift+S): B plays, A follows it beat by beat. Every beat found on both starts at the same moment on both sides; between beats A plays on, then waits for B on the frame before the next beat.",
        "Синхронизация по битам (Shift+S): B играет, A идёт за ним от бита к биту. Каждый бит, найденный на обоих видео, начинается на обеих сторонах одновременно; между битами A играет дальше, а потом ждёт B на кадре перед следующим битом.";
    beat_sync_none: "No beat is found on B yet: give beats their frames on B first.", "Ни один бит ещё не найден на B: сначала укажите битам их кадры на B.";
    beat_prev: "Previous beat (Shift+,)", "Предыдущий бит (Shift+,)";
    beat_next: "Next beat (Shift+.)", "Следующий бит (Shift+.)";
    check_pending: "Not checked", "Не проверен";
    check_ok: "There", "Есть";
    check_lost: "Lost", "Потерян";
    check_broken: "Broken", "Сломан";
    beat_comments: "Comments on it: {}", "Комментариев к нему: {}";
    beat_b_start: "On B it starts here", "На B начинается здесь";
    beat_b_end: "On B it ends here", "На B кончается здесь";
    beat_unlink: "Not found on B", "Не найден на B";
    beat_expected: "B: expected in {}–{}", "B: ожидается в {}–{}";
    beat_not_on_b: "not found", "не найден";
    beat_hint: "Shift+, / Shift+.: previous / next beat · Shift+S: sync by beats · C: compare · right click a beat: its state, its frames on B, diff of the beat",
        "Shift+, / Shift+. — предыдущий / следующий бит · Shift+S — синхронизация по битам · C — сравнение · правый клик по биту — состояние, кадры на B, дифф бита";
    beats_checked: "{} of {} checked", "Проверено {} из {}";
    beat_filter_pending: "Not checked", "Не проверены";
    beat_filter_problems: "Problems", "Проблемы";
    beat_filter_problems_tip: "Lost or broken", "Потерянные и сломанные";
    beat_expected_short: "expected in {}", "ожидается в {}";
    beat_pair: "Play as pair", "Играть парой";
    beat_pair_tip: "This beat on A and B together, over and over: the comparison of this beat alone. Click again: back to all beats.",
        "Этот бит на A и B вместе, по кругу: сравнение только по нему. Ещё раз — обратно ко всем битам.";
    beat_comment_on: "Comment on {}", "Комментарий на {}";
    beat_open_comment: "Comment: {}", "Комментарий: {}";
    beat_edit_note: "Note…", "Заметка…";
    beat_note_hint: "What the check found · Enter: done, Esc: cancel", "Что нашла проверка · Enter — готово, Esc — отмена";
    beat_quick_hint: "Comment… (Enter)", "Комментарий… (Enter)";
    beats_tab_tip: "The beats of this clip: what to look for and where", "Биты этого клипа: что искать и где";
    compare: "Compare", "Сравнение";
    compare_tip: "Compare beat by beat (C): every beat starts together on A and B. A, the reference, plays at its pace; B is sped up or slowed down to take as long, up to the cap. A beat not found on B is shown where it should be, outlined in red.",
        "Сравнение по битам (C): каждый бит начинается на A и B одновременно. A, эталон, идёт в своём темпе; B ускоряется или замедляется, чтобы уложиться в то же время, до потолка. Бит, не найденный на B, показан там, где он ожидался, в красной рамке.";
    compare_options: "Comparison settings", "Настройки сравнения";
    compare_none: "No beat to compare: beats need their frames on A.", "Сравнивать нечего: битам нужны кадры на A.";
    compare_gaps: "Between beats", "Между битами";
    compare_gaps_fit: "Fit B to A", "B подогнать под A";
    compare_gaps_cut: "Cut out", "Вырезать";
    compare_gaps_keep: "Keep, 1×", "Оставить, 1×";
    compare_cap: "B up to", "B до";
    compare_problems: "Only lost and broken", "Только потерянные и сломанные";
    compare_all_beats: "All beats", "Все биты";
    compare_no_problems: "no problems", "проблем нет";
    export_compare: "The comparison beat by beat, as on screen: each beat starting together, with its labels and outlines.",
        "Сравнение по битам, как на экране: каждый бит начинается одновременно, с подписями и рамками.";
    compare_no_problems_tip: "No beat is lost or broken: all of them are shown.", "Ни один бит не потерян и не сломан: показаны все.";
    compare_beat: "Diff of this beat", "Дифф этого бита";
    compare_beat_tip: "This beat on A and B, over and over, with a second around it", "Этот бит на A и B по кругу, с секундой до и после";
    compare_solo: "Beat {} on its own", "Только бит {}";
    compare_waits: "waits", "ждёт";
    compare_still: "still", "стоп-кадр";
    compare_lost: "{} — not on B, expected here ({})", "{} — нет на B, ожидался здесь ({})";
    compare_unfound: "{} — not found on B yet, expected here ({})", "{} — ещё не найден на B, ожидался здесь ({})";
    compare_broken: "{} — broken", "{} — сломан";
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fill_in_order() {
        assert_eq!(fill("{} of {}", &[&1, &"2"]), "1 of 2");
        assert_eq!(fill("no args", &[]), "no args");
        assert_eq!(fill("{} {}", &[&"a"]), "a {}");
    }
}
