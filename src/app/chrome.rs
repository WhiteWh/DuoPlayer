//! The window frame. The window has no system title bar: the app's top bar takes its place
//! (drag to move, double-click to maximize, caption buttons on the right), and the edges of
//! the borderless window resize it.

use eframe::egui::{self, Color32, CursorIcon, Event, Id, PointerButton, Pos2, Rect, Sense, Ui, ViewportCommand, pos2, vec2};
use eframe::egui::viewport::ResizeDirection;

use crate::i18n::Tr;
use crate::theme::*;
use crate::widgets::{self, Icon};

/// Width of the resize border and of the corners.
const EDGE: f32 = 5.0;
const CORNER: f32 = 14.0;
const CAPTION_W: f32 = 46.0;
const CLOSE_RED: Color32 = Color32::from_rgb(0xC4, 0x2B, 0x1C);

#[derive(Default)]
pub struct Chrome {
    pointer: Option<Pos2>,
    resize: Option<ResizeDirection>,
}

fn maximized(ctx: &egui::Context) -> bool {
    ctx.input(|i| i.viewport().maximized.unwrap_or(false) || i.viewport().fullscreen.unwrap_or(false))
}

fn direction(screen: Rect, p: Pos2) -> Option<ResizeDirection> {
    let near = |d: f32| (0.0..EDGE).contains(&d) || d < 0.0;
    let corner = |d: f32| d < CORNER;
    let (dl, dr, dt, db) = (p.x - screen.left(), screen.right() - p.x, p.y - screen.top(), screen.bottom() - p.y);
    let (l, r, t, b) = (near(dl), near(dr), near(dt), near(db));
    use ResizeDirection::*;
    Some(match () {
        _ if (t && corner(dl)) || (l && corner(dt)) => NorthWest,
        _ if (t && corner(dr)) || (r && corner(dt)) => NorthEast,
        _ if (b && corner(dl)) || (l && corner(db)) => SouthWest,
        _ if (b && corner(dr)) || (r && corner(db)) => SouthEast,
        _ if t => North,
        _ if b => South,
        _ if l => West,
        _ if r => East,
        _ => return None,
    })
}

fn cursor(d: ResizeDirection) -> CursorIcon {
    use ResizeDirection::*;
    match d {
        North | South => CursorIcon::ResizeVertical,
        East | West => CursorIcon::ResizeHorizontal,
        NorthWest | SouthEast => CursorIcon::ResizeNwSe,
        NorthEast | SouthWest => CursorIcon::ResizeNeSw,
    }
}

impl Chrome {
    /// Takes presses on the window edge away from the widgets: they start a resize.
    pub fn input_hook(&mut self, ctx: &egui::Context, raw: &mut egui::RawInput) {
        let screen = raw.screen_rect.unwrap_or_else(|| ctx.content_rect());
        let blocked = maximized(ctx);
        let mut resize = None;
        raw.events.retain(|e| match e {
            Event::PointerMoved(p) => {
                self.pointer = Some(*p);
                true
            }
            Event::PointerGone => {
                self.pointer = None;
                true
            }
            Event::PointerButton { pos, button: PointerButton::Primary, pressed: true, .. } if !blocked => {
                match direction(screen, *pos) {
                    Some(d) => {
                        resize = Some(d);
                        false
                    }
                    None => true,
                }
            }
            _ => true,
        });
        if resize.is_some() {
            self.resize = resize;
        }
    }

    pub fn logic(&mut self, ctx: &egui::Context) {
        if let Some(d) = self.resize.take() {
            ctx.send_viewport_cmd(ViewportCommand::BeginResize(d));
        }
    }

    pub fn edge_cursor(&self, ctx: &egui::Context) {
        if maximized(ctx) {
            return;
        }
        if let Some(d) = self.pointer.and_then(|p| direction(ctx.content_rect(), p)) {
            ctx.set_cursor_icon(cursor(d));
        }
    }

    /// The empty part of the title bar: moves the window, double-click maximizes.
    pub fn caption_area(&mut self, ui: &mut Ui, bar: Rect) {
        let resp = ui.interact(bar, Id::unique("caption"), Sense::click_and_drag());
        if resp.double_clicked() {
            let max = maximized(ui.ctx());
            ui.ctx().send_viewport_cmd(ViewportCommand::Maximized(!max));
        } else if resp.drag_started_by(PointerButton::Primary) {
            ui.ctx().send_viewport_cmd(ViewportCommand::StartDrag);
        }
    }

    /// Minimize / maximize / close at the right end of the bar. Returns their width.
    pub fn caption_buttons(&mut self, ui: &mut Ui, bar: Rect, tr: &Tr) -> f32 {
        let max = maximized(ui.ctx());
        let buttons = [
            (Icon::Minimize, tr.minimize),
            (if max { Icon::Restore } else { Icon::Maximize }, if max { tr.restore } else { tr.maximize }),
            (Icon::Close, tr.close),
        ];
        let width = CAPTION_W * buttons.len() as f32;
        for (i, (icon, tip)) in buttons.into_iter().enumerate() {
            let r = Rect::from_min_size(pos2(bar.right() - width + i as f32 * CAPTION_W, bar.top()), vec2(CAPTION_W, bar.height()));
            let resp = ui.interact(r, Id::unique(("caption-button", i)), Sense::click());
            let close = icon == Icon::Close;
            let p = ui.painter();
            let (fill, color) = match (close, resp.hovered(), resp.is_pointer_button_down_on()) {
                (true, true, down) => (if down { CLOSE_RED.gamma_multiply(0.8) } else { CLOSE_RED }, Color32::WHITE),
                (false, true, down) => (if down { FIELD_ACTIVE } else { FIELD_HOVER }, TEXT),
                _ => (Color32::TRANSPARENT, TEXT_DIM),
            };
            p.rect_filled(r, 0.0, fill);
            let s = if close { 5.5 } else { 5.0 };
            if close {
                // A hairline cross, like the system button.
                let c = r.center();
                let hair = egui::Stroke::new(1.0, color);
                p.line_segment([c + vec2(-s, -s), c + vec2(s, s)], hair);
                p.line_segment([c + vec2(s, -s), c + vec2(-s, s)], hair);
            } else {
                widgets::paint_icon(p, r.center(), s * 1.6, icon, color);
            }
            let resp = resp.on_hover_text(tip);
            if resp.clicked() {
                let cmd = match i {
                    0 => ViewportCommand::Minimized(true),
                    1 => ViewportCommand::Maximized(!max),
                    _ => ViewportCommand::Close,
                };
                ui.ctx().send_viewport_cmd(cmd);
            }
        }
        width
    }
}

/// Windows 11: rounded corners and a border in the app's colours for the borderless window.
pub fn round_corners(cc: &eframe::CreationContext<'_>) {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use windows::Win32::Foundation::HWND;
    use windows::Win32::Graphics::Dwm::{DWMWA_BORDER_COLOR, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND, DwmSetWindowAttribute};
    let Ok(handle) = cc.window_handle() else { return };
    let RawWindowHandle::Win32(w) = handle.as_raw() else { return };
    let hwnd = HWND(w.hwnd.get() as *mut _);
    unsafe {
        let pref = DWMWCP_ROUND;
        let _ = DwmSetWindowAttribute(hwnd, DWMWA_WINDOW_CORNER_PREFERENCE, &pref as *const _ as *const _, size_of_val(&pref) as u32);
        // COLORREF is 0x00BBGGRR.
        let border = u32::from_le_bytes([BORDER.r(), BORDER.g(), BORDER.b(), 0]);
        let _ = DwmSetWindowAttribute(hwnd, DWMWA_BORDER_COLOR, &border as *const _ as *const _, 4);
    }
}
