//! The title screen, shown at every start: what DuoPlayer is, how to use it, the language, and
//! the address to support the author.

use std::time::Instant;

use eframe::egui::{self, Align, Align2, Color32, CornerRadius, Frame, Layout, Margin, Rect, RichText, Sense, Stroke, Ui, vec2};

use super::about::WALLETS;
use super::{After, App};
use crate::i18n::Lang;
use crate::theme::*;
use crate::widgets;

const WIDTH: f32 = 720.0;
const PAD: i8 = 28;
const RADIUS: u8 = 16;
const STEP_BG: Color32 = Color32::from_rgb(0x1E, 0x23, 0x2C);
/// The coin and network asked for, until the address is in [`WALLETS`].
const TOKENS_COIN: &str = "USDT (ERC-20)";

enum Choice {
    Start,
    OpenVideo,
    OpenFolder,
}

impl App {
    pub(super) fn welcome_window(&mut self, ctx: &egui::Context) {
        if !self.welcome_open {
            return;
        }
        let tr = self.tr();
        let mut choice = None;
        let frame = Frame::new()
            .fill(CARD)
            .stroke(Stroke::new(1.0, BORDER))
            .corner_radius(CornerRadius::same(RADIUS))
            .inner_margin(Margin::ZERO);
        let modal = egui::Modal::new(egui::Id::unique("welcome")).frame(frame).backdrop_color(Color32::from_black_alpha(200)).show(ctx, |ui| {
            ui.set_width(WIDTH);
            ui.spacing_mut().item_spacing.y = 0.0;

            // The name, and the language at the top right.
            Frame::new().inner_margin(Margin { left: PAD, right: PAD, top: 22, bottom: 0 }).show(ui, |ui| {
                ui.horizontal(|ui| {
                    logo(ui, 1.45);
                    ui.add_space(6.0);
                    ui.label(RichText::new("DuoPlayer").font(semibold(24.0)).color(TEXT));
                    ui.add_space(2.0);
                    ui.label(RichText::new(crate::update::VERSION).font(regular(13.0)).color(TEXT_FAINT));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = 4.0;
                        for lang in Lang::ALL.into_iter().rev() {
                            let on = self.settings.lang == lang;
                            if widgets::chip(ui, lang.native_name(), on).clicked() && !on {
                                self.settings.lang = lang;
                                self.settings.save();
                                ui.ctx().request_repaint();
                            }
                        }
                        ui.add_space(6.0);
                        ui.label(RichText::new(tr.language).font(regular(12.5)).color(TEXT_FAINT));
                    });
                });
            });

            // What it is, and how to use it.
            Frame::new().inner_margin(Margin { left: PAD, right: PAD, top: 20, bottom: 24 }).show(ui, |ui| {
                ui.label(RichText::new(tr.welcome_tagline).font(semibold(17.0)).color(TEXT));
                ui.add_space(8.0);
                ui.label(RichText::new(tr.welcome_text).font(regular(13.5)).color(TEXT_DIM));
                ui.add_space(22.0);
                ui.label(RichText::new(tr.welcome_how.to_uppercase()).font(semibold(11.5)).color(TEXT_FAINT));
                ui.add_space(10.0);
                step_cards(
                    ui,
                    &[
                        (tr.welcome_open_title, tr.welcome_open_text),
                        (tr.welcome_compare_title, tr.welcome_compare_text),
                        (tr.welcome_comment_title, tr.welcome_comment_text),
                        (tr.welcome_agent_title, tr.welcome_agent_text),
                    ],
                );
                ui.add_space(20.0);
                ui.horizontal(|ui| {
                    if widgets::primary_button(ui, tr.welcome_start).clicked() {
                        choice = Some(Choice::Start);
                    }
                    ui.add_space(4.0);
                    if widgets::button(ui, None, tr.welcome_open_video).clicked() {
                        choice = Some(Choice::OpenVideo);
                    }
                    if widgets::button(ui, None, tr.welcome_open_folder).clicked() {
                        choice = Some(Choice::OpenFolder);
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.label(RichText::new(tr.welcome_help).font(regular(12.5)).color(TEXT_FAINT));
                    });
                });
            });

            // The bar at the bottom: the address to support the author.
            self.tokens_bar(ui);
        });
        if modal.should_close() && choice.is_none() {
            choice = Some(Choice::Start);
        }
        let Some(choice) = choice else { return };
        self.welcome_open = false;
        match choice {
            Choice::Start => {}
            Choice::OpenVideo => {
                let idx = self.slots.iter().position(|s| s.video.is_none()).unwrap_or(0);
                self.open_dialog(idx, ctx);
            }
            Choice::OpenFolder => self.request(After::OpenFolderDialog, ctx),
        }
    }

    fn tokens_bar(&mut self, ui: &mut Ui) {
        let tr = self.tr();
        let (coin, address) = WALLETS.first().copied().unwrap_or((TOKENS_COIN, ""));
        let bar = Frame::new()
            .fill(PANEL)
            .corner_radius(CornerRadius { nw: 0, ne: 0, sw: RADIUS, se: RADIUS })
            .inner_margin(Margin { left: PAD, right: PAD, top: 14, bottom: 14 })
            .show(ui, |ui| {
                ui.set_width(WIDTH - 2.0 * PAD as f32);
                ui.horizontal(|ui| {
                    ui.label(RichText::new(tr.tokens_label).font(semibold(13.5)).color(TEXT));
                    ui.add_space(4.0);
                    coin_chip(ui, coin);
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if address.is_empty() {
                            ui.label(RichText::new(tr.tokens_soon).font(regular(12.5)).italics().color(TEXT_FAINT));
                            return;
                        }
                        let label = if self.just_copied("tokens") { tr.copied } else { tr.copy };
                        if widgets::button(ui, None, label).clicked() {
                            ui.ctx().copy_text(address.to_owned());
                            self.copied = Some(("tokens", Instant::now()));
                        }
                        ui.add_space(4.0);
                        ui.add(egui::Label::new(RichText::new(address).font(egui::FontId::monospace(12.5)).color(TEXT_DIM)).selectable(true));
                    });
                });
            });
        let top = bar.response.rect.top();
        ui.painter().hline(bar.response.rect.x_range(), top, Stroke::new(1.0, BORDER));
    }
}

/// The two overlapping frames of the title bar, `scale` times as large.
fn logo(ui: &mut Ui, scale: f32) {
    let (r, _) = ui.allocate_exact_size(vec2(26.0, 26.0) * scale, Sense::hover());
    let p = ui.painter();
    let a = Rect::from_min_size(r.min + vec2(0.0, 3.0) * scale, vec2(17.0, 12.0) * scale);
    p.rect_filled(a, 3.0 * scale, SLOT_COLORS[0]);
    p.rect_filled(a.translate(vec2(9.0, 8.0) * scale), 3.0 * scale, SLOT_COLORS[1].gamma_multiply(0.9));
}

fn coin_chip(ui: &mut Ui, text: &str) {
    let galley = ui.painter().layout_no_wrap(text.to_owned(), semibold(12.0), ACCENT_TEXT);
    let (r, _) = ui.allocate_exact_size(galley.size() + vec2(16.0, 8.0), Sense::hover());
    ui.painter().rect_filled(r, 6.0, ACCENT.gamma_multiply(0.16));
    ui.painter().galley(r.center() - galley.size() / 2.0, galley, ACCENT_TEXT);
}

/// Numbered steps, two to a row, each row as tall as its longest text.
fn step_cards(ui: &mut Ui, steps: &[(&str, &str)]) {
    let gap = 12.0;
    let pad = 14.0;
    let badge = 12.0;
    let text_x = pad + 2.0 * badge + 10.0;
    let width = ui.available_width();
    let w = (width - gap) / 2.0;
    let wrap = w - text_x - pad;
    let rows = steps.len().div_ceil(2);
    for (r, row) in steps.chunks(2).enumerate() {
        let galleys: Vec<_> = row
            .iter()
            .map(|(title, text)| {
                let t = ui.painter().layout((*title).to_owned(), semibold(14.0), TEXT, wrap);
                let d = ui.painter().layout((*text).to_owned(), regular(13.0), TEXT_DIM, wrap);
                (t, d)
            })
            .collect();
        let h = galleys.iter().map(|(t, d)| t.size().y + 5.0 + d.size().y).fold(0.0, f32::max) + 2.0 * pad;
        let (rect, _) = ui.allocate_exact_size(vec2(width, h), Sense::hover());
        let p = ui.painter();
        for (k, (t, d)) in galleys.into_iter().enumerate() {
            let card = Rect::from_min_size(rect.min + vec2(k as f32 * (w + gap), 0.0), vec2(w, h));
            p.rect_filled(card, 10.0, STEP_BG);
            let c = card.min + vec2(pad + badge, pad + badge - 2.0);
            p.circle_filled(c, badge, ACCENT.gamma_multiply(0.18));
            p.text(c, Align2::CENTER_CENTER, (r * 2 + k + 1).to_string(), semibold(13.0), ACCENT_TEXT);
            let at = card.min + vec2(text_x, pad);
            let th = t.size().y;
            p.galley(at, t, TEXT);
            p.galley(at + vec2(0.0, th + 5.0), d, TEXT_DIM);
        }
        if r + 1 < rows {
            ui.add_space(gap);
        }
    }
}
