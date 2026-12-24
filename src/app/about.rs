//! The help menu (shortcuts, updates, AI agents, license, support) and the update button.

use std::time::{Duration, Instant};

use eframe::egui::{self, Align, Layout, RichText, Sense, Ui, ViewportCommand, vec2};

use super::App;
use crate::i18n::fill;
use crate::theme::*;
use crate::update::{self, Status};
use crate::widgets::{self, Icon};

pub const REPO_URL: &str = "https://github.com/WhiteWh/DuoPlayer";
pub const LICENSE_URL: &str = "https://www.gnu.org/licenses/gpl-3.0.html";
pub const SUPPORT_URL: &str = "https://github.com/WhiteWh/DuoPlayer#support";

/// Donation addresses: coin and network, address. Shown in the help menu; the README keeps
/// the same list.
pub const WALLETS: &[(&str, &str)] = &[];

fn section(ui: &mut Ui, title: &str) {
    ui.add_space(10.0);
    ui.separator();
    ui.add_space(4.0);
    ui.label(RichText::new(title).font(semibold(13.5)).color(TEXT));
    ui.add_space(2.0);
}

fn dim(ui: &mut Ui, text: &str) {
    ui.label(RichText::new(text).color(TEXT_DIM));
}

impl App {
    pub(super) fn help_button(&mut self, ui: &mut Ui) {
        let tr = self.tr();
        if widgets::icon_button(ui, Icon::Help, 32.0, tr.help_tip).clicked() {
            self.help_open = true;
        }
    }

    /// The help window: shortcuts on the left; updates, agents, license and support on the right.
    pub(super) fn help_window(&mut self, ctx: &egui::Context) {
        if !self.help_open {
            return;
        }
        let tr = self.tr();
        let mut close = false;
        let modal = egui::Modal::new(egui::Id::unique("help")).frame(super::modal_frame()).show(ctx, |ui| {
            ui.set_width(800.0);
            ui.horizontal(|ui| {
                ui.label(RichText::new("DuoPlayer").font(semibold(18.0)).color(TEXT));
                ui.label(RichText::new(update::VERSION).font(regular(13.5)).color(TEXT_FAINT));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    close = widgets::icon_button(ui, Icon::Close, 28.0, tr.close).clicked();
                });
            });
            ui.add_space(8.0);
            {
                ui.horizontal_top(|ui| {
                    ui.vertical(|ui| {
                        ui.set_width(330.0);
                        ui.label(RichText::new(tr.help).font(semibold(13.5)).color(TEXT));
                        ui.add_space(4.0);
                        egui::Grid::new("keys").num_columns(2).spacing([14.0, 5.0]).min_row_height(16.0).show(ui, |ui| {
                            for line in tr.shortcuts.lines() {
                                let (k, d) = line.split_once('\t').unwrap_or((line, ""));
                                ui.label(RichText::new(k).font(semibold(13.0)).color(TEXT));
                                ui.label(RichText::new(d).color(TEXT_DIM));
                                ui.end_row();
                            }
                        });
                        ui.add_space(10.0);
                        dim(ui, tr.drop_help);
                    });
                    ui.add_space(24.0);
                    ui.vertical(|ui| {
                        ui.set_width(440.0);
                        self.help_contents(ui);
                    });
                });
            }
        });
        if close || modal.should_close() {
            self.help_open = false;
        }
    }

    fn help_contents(&mut self, ui: &mut Ui) {
        let tr = self.tr();
        // Updates.
        ui.label(RichText::new(tr.updates).font(semibold(13.5)).color(TEXT));
        ui.add_space(2.0);
        let status = self.updater.status();
        let line = match &status {
            Status::Idle => fill(tr.current_version, &[&update::VERSION]),
            Status::Checking => tr.checking.to_owned(),
            Status::UpToDate => tr.up_to_date.to_owned(),
            Status::Available(r) => fill(tr.update_available, &[&r.version()]),
            Status::Downloading { got, total } => fill(tr.downloading, &[&percent(*got, *total)]),
            Status::Installed(r) => fill(tr.update_installed, &[&r.version()]),
            Status::Failed(e) => fill(tr.update_failed, &[e]),
        };
        dim(ui, &line);
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            match &status {
                Status::Available(r) => {
                    if widgets::primary_button(ui, tr.install_update).clicked() {
                        self.updater.install(r.clone(), ui.ctx());
                    }
                }
                Status::Installed(_) => {
                    if widgets::primary_button(ui, tr.restart_update).clicked() {
                        self.restart_now(ui.ctx());
                    }
                }
                _ => {
                    ui.add_enabled_ui(!self.updater.busy(), |ui| {
                        if widgets::button(ui, None, tr.check_updates).clicked() {
                            self.updater.check(ui.ctx(), false);
                        }
                    });
                }
            }
            if widgets::button(ui, None, tr.all_releases).clicked() {
                ui.ctx().open_url(egui::OpenUrl::new_tab(update::releases_page()));
            }
        });
        let mut auto = !self.settings.no_update_check;
        if ui.checkbox(&mut auto, RichText::new(tr.auto_update).color(TEXT_DIM)).changed() {
            self.settings.no_update_check = !auto;
            self.settings.save();
        }

        // AI agents.
        section(ui, tr.agents);
        dim(ui, tr.agents_text);
        ui.add_space(4.0);
        let api = self.agent.api.as_ref().map(|a| a.port);
        match api {
            Some(port) => dim(ui, &fill(tr.agents_port, &[&format!("127.0.0.1:{port}")])),
            None => dim(ui, tr.agents_off),
        }
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            ui.add_enabled_ui(api.is_some(), |ui| {
                let label = if self.just_copied("agent") { tr.copied } else { tr.copy_agent };
                if widgets::button(ui, None, label).on_hover_text(tr.copy_agent_tip).clicked() {
                    ui.ctx().copy_text(self.agent_instructions());
                    self.copied = Some(("agent", Instant::now()));
                }
            });
        });
        let mut on = !self.settings.api_off;
        if ui.checkbox(&mut on, RichText::new(tr.api_setting).color(TEXT_DIM)).changed() {
            self.settings.api_off = !on;
            self.settings.save();
            self.agent.api = if on { crate::api::Api::start(ui.ctx()) } else { None };
        }

        // License.
        section(ui, tr.license);
        dim(ui, tr.license_text);
        ui.horizontal(|ui| {
            ui.hyperlink_to(RichText::new(tr.license_name).color(ACCENT_TEXT), LICENSE_URL);
            ui.label(RichText::new("·").color(TEXT_FAINT));
            ui.hyperlink_to(RichText::new(tr.source_code).color(ACCENT_TEXT), REPO_URL);
        });

        // Support.
        section(ui, tr.support);
        dim(ui, tr.support_text);
        ui.add_space(4.0);
        if WALLETS.is_empty() {
            ui.hyperlink_to(RichText::new(tr.support_addresses).color(ACCENT_TEXT), SUPPORT_URL);
        }
        for (i, (coin, address)) in WALLETS.iter().enumerate() {
            ui.horizontal(|ui| {
                ui.label(RichText::new(*coin).font(semibold(12.5)).color(TEXT));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let key: &'static str = WALLETS[i].1;
                    let label = if self.just_copied(key) { tr.copied } else { tr.copy };
                    if widgets::button(ui, None, label).clicked() {
                        ui.ctx().copy_text((*address).to_owned());
                        self.copied = Some((key, Instant::now()));
                    }
                });
            });
            ui.label(RichText::new(*address).font(egui::FontId::monospace(11.5)).color(TEXT_DIM));
            ui.add_space(4.0);
        }
    }

    pub(super) fn just_copied(&self, key: &str) -> bool {
        self.copied.is_some_and(|(k, t)| k == key && t.elapsed() < Duration::from_secs(2))
    }

    /// The title bar button that offers an update, once there is one.
    pub(super) fn update_button(&mut self, ui: &mut Ui) {
        let tr = self.tr();
        let status = self.updater.status();
        let text = match &status {
            Status::Available(r) => fill(tr.update_button, &[&r.version()]),
            Status::Downloading { got, total } => fill(tr.downloading, &[&percent(*got, *total)]),
            Status::Installed(_) => tr.restart_update.to_owned(),
            Status::Failed(_) if !self.updater.quiet => tr.update_error.to_owned(),
            _ => return,
        };
        let galley = ui.painter().layout_no_wrap(text, semibold(12.5), ACCENT_TEXT);
        let (r, resp) = ui.allocate_exact_size(vec2(galley.size().x + 34.0, 28.0), Sense::click());
        let p = ui.painter();
        let fill_c = if resp.hovered() { ACCENT.gamma_multiply(0.32) } else { ACCENT.gamma_multiply(0.2) };
        p.rect_filled(r, 7.0, fill_c);
        widgets::paint_icon(p, egui::pos2(r.left() + 14.0, r.center().y), 6.0, Icon::Export, ACCENT_TEXT);
        p.galley(egui::pos2(r.left() + 26.0, r.center().y - galley.size().y / 2.0), galley, ACCENT_TEXT);
        let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
        if let Status::Installed(_) = status {
            if resp.clicked() {
                self.restart_now(ui.ctx());
            }
            return;
        }
        egui::Popup::menu(&resp).width(340.0).show(|ui| {
            ui.set_width(328.0);
            match &status {
                Status::Available(r) => {
                    ui.label(RichText::new(fill(tr.update_available, &[&r.version()])).font(semibold(14.0)).color(TEXT));
                    ui.add_space(4.0);
                    let notes = plain(r.body.as_deref().unwrap_or(""));
                    if !notes.is_empty() {
                        egui::ScrollArea::vertical().max_height(220.0).show(ui, |ui| {
                            dim(ui, &notes);
                        });
                        ui.add_space(6.0);
                    }
                    ui.horizontal(|ui| {
                        if widgets::primary_button(ui, tr.install_update).clicked() {
                            self.updater.install(r.clone(), ui.ctx());
                        }
                        if widgets::button(ui, None, tr.whats_new).clicked() {
                            ui.ctx().open_url(egui::OpenUrl::new_tab(r.html_url.clone()));
                        }
                    });
                }
                Status::Downloading { got, total } => dim(ui, &fill(tr.downloading, &[&percent(*got, *total)])),
                Status::Failed(e) => {
                    dim(ui, &fill(tr.update_failed, &[e]));
                    ui.add_space(4.0);
                    if widgets::button(ui, None, tr.all_releases).clicked() {
                        ui.ctx().open_url(egui::OpenUrl::new_tab(update::releases_page()));
                    }
                }
                _ => {}
            }
        });
    }

    /// Closes (asking to save first, as usual) and starts the new version.
    fn restart_now(&mut self, ctx: &egui::Context) {
        self.restart = true;
        ctx.send_viewport_cmd(ViewportCommand::Close);
    }

    /// What to paste to an AI agent so that it can work with the app.
    fn agent_instructions(&self) -> String {
        let duo = std::env::current_exe()
            .ok()
            .and_then(|e| e.parent().map(|d| d.join(update::CLI_ASSET)))
            .map_or_else(|| update::CLI_ASSET.to_owned(), |p| p.display().to_string());
        let folder = match &self.library.ws {
            Some(w) => format!(
                "\nI'm reviewing a folder of clips: {}. Put new renders there and they show up in my list by themselves; \
a file named like an earlier one plus `_v2`, `_v3`... (walk.mp4 -> walk_v2.mp4) becomes that clip's next version, no \
`duo version` needed. Add pairs to compare with `duo add before.mp4 after.mp4 --name \"...\"`. `duo items --text` lists \
the clips and which ones I marked done; `duo comments --all --text` and `duo shots --all --out <folder>` cover every clip \
at once, `--item ID` one clip. `duo assign --folder --to \"<your name>\"` puts your name on the button I send clips to \
fixes with; `duo take ID` shows me that you are at work on a clip.\n",
                w.folder.display()
            ),
            None => String::new(),
        };
        let beats = if self.beats.list.is_empty() {
            String::new()
        } else {
            "\nThis clip has beats: the events video A (the reference) shows, to be checked on B, a recording with timing of \
its own. `duo beats --text` lists them with where each one is or should be on B; `duo shot --beat <id> --out f.png` \
shows it on A and B side by side; `duo beat <id> --time M:SS-M:SS --state ok|lost|broken --note \"...\"` records what \
you found (`--not-found` when it is not on B); `duo beats --report md --out <folder>/REPORT.md` writes the report.\n"
                .to_owned()
        };
        let zerus = if self.library.ws.is_some() {
            " If you run in a Zerus session, `duo assign --folder --to \"<your name>\" --session self` instead: the clips I \
send for fixes then come to you as messages."
        } else {
            ""
        };
        format!(
            "DuoPlayer is open on my computer with the animation I'm reviewing and my comments on it \
(drawings and text notes, each tied to a range of frames of video A or B).\n\
Use its command line tool to work with it: \"{duo}\" (run `\"{duo}\" help` for everything it can do).\n\
\n\
- `duo wait --sent` waits until I press \"Send to agent\" in DuoPlayer, then you can read the comments.{zerus}\n\
- `duo comments --open` prints the videos and the comments still to fix as JSON: frame ranges, text, shapes \
(coordinates are 0..1 of the frame), status, replies.\n\
- `duo shots --open --out <folder>` saves comments.json and a PNG of each commented frame with the comment drawn on it. Look at them.\n\
- Render the fix as a new file next to the old one (walk_v2.mp4, walk_v3.mp4...), then `duo version <file>`: \
it is shown as B next to the previous version as A, so I can compare them. Comments stay on the version they were made on.\n\
- `duo fixed <id>... --note \"what you changed\"` marks comments fixed; I accept them or open them again.\n\
- `duo reply <id> \"...\"` answers a comment; `duo comment --video B --frames 10-20 --text \"...\"` adds your own.\n\
\n\
Go through my open comments, fix the animation, add the new render as a version, mark what you fixed, \
then wait for my next round.\n\
(For an MCP client instead: `claude mcp add duoplayer -- \"{duo}\" mcp` gives the same as tools.)\n{folder}{beats}"
        )
    }
}

/// Release notes without Markdown marks: headings, emphasis, code, bullets.
fn plain(md: &str) -> String {
    md.lines()
        .map(|l| {
            let l = l.trim_end();
            let l = l.trim_start_matches('#').trim_start();
            let l = match l.strip_prefix("- ").or_else(|| l.strip_prefix("* ")) {
                Some(rest) => format!("•  {rest}"),
                None => l.to_owned(),
            };
            l.replace("**", "").replace('`', "")
        })
        .collect::<Vec<_>>()
        .join("\n")
        .trim()
        .to_owned()
}

fn percent(got: u64, total: u64) -> String {
    if total == 0 { "0".into() } else { format!("{}", (got * 100 / total).min(100)) }
}
