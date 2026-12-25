//! The window: a status band on top, the three locations, and what to do next.

use crate::{
    App, Status,
    backup::{self, Deletions, RestoreEvent},
    last_backup, open_folder, open_folder_or_file, short_path, show_in_folder,
    theme::*,
};
use chrono::Local;
use eframe::egui::{self, Color32, CursorIcon, Layout, Pos2, Rect, RichText, Sense, Vec2};
use photoxfer_core::forget::ForgetReport;
use std::path::{Path, PathBuf};

const BAND_HEIGHT: f32 = 230.0;
const MARGIN: f32 = 44.0;

/// What the band says.
pub(crate) struct Headline {
    pub band: Color32,
    mark: Mark,
    title: String,
    detail: String,
    /// The band button's label. `None` hides the button.
    action: Option<&'static str>,
}

impl App {
    pub(crate) fn headline(&self) -> Headline {
        let new = |band, mark, title: &str, detail: &str, action| Headline {
            band,
            mark,
            title: title.into(),
            detail: detail.into(),
            action,
        };
        if self.running {
            let detail = if self.close_blocked {
                "Still running. Close the window after the backup finishes."
            } else {
                "Keep this window open until it finishes."
            };
            new(BLUE, Mark::Clock, "Backing up…", detail, None)
        } else if !self.deleted.is_empty() {
            new(
                BROWN,
                Mark::Alert,
                "Confirm deleted files",
                "Some files are gone from your local backup. Nothing was saved or deleted yet.",
                None,
            )
        } else if self.error.is_some() {
            new(
                RED,
                Mark::Alert,
                "Backup needs attention",
                if self.removed_copies() {
                    "Keep your phone and iCloud copies. Fix the problem below, then try again."
                } else {
                    "Nothing was deleted. Keep your phone and iCloud copies, then try again."
                },
                Some("Try again"),
            )
        } else if self.finished && !self.unsupported.is_empty() {
            new(
                BROWN,
                Mark::Alert,
                "Some files weren't backed up",
                "Everything else is saved and checked. See the list below.",
                Some("Back up again"),
            )
        } else if self.finished && self.on_drive() {
            new(
                GREEN,
                Mark::Check,
                "Your photos are backed up",
                "Your local backup and Google Drive match your iCloud photos and videos.",
                Some("Back up again"),
            )
        } else if self.finished {
            // The app can't see whether OneDrive finished uploading, so don't say "backed up".
            new(
                GREEN,
                Mark::Check,
                "Both local copies match",
                "They match your iCloud photos and videos. OneDrive may still be uploading.",
                Some("Back up again"),
            )
        } else if let Some(last) = &self.last_backup {
            let day = last_backup::day(last.at.date_naive(), Local::now().date_naive());
            let time = last.at.format("%-I:%M %p");
            new(
                BLUE,
                Mark::Clock,
                &format!("Last backed up {day}"),
                &format!("{time}. Photos added to iCloud since then aren't backed up yet."),
                Some("Back up now"),
            )
        } else {
            new(
                BLUE,
                Mark::Clock,
                "Ready when you are",
                if self.on_drive() {
                    "Save new photos and videos, verify them, then upload to Google Drive."
                } else {
                    "Save new photos and videos, then verify both local copies."
                },
                Some("Back up now"),
            )
        }
    }

    pub(crate) fn window(&mut self, root: &mut egui::Ui, headline: &Headline) {
        egui::Panel::top("status")
            .exact_size(BAND_HEIGHT)
            .show_separator_line(false)
            .frame(egui::Frame::new().fill(headline.band))
            .show(root, |ui| self.band(ui, headline));
        let body = palette(root.ctx()).body;
        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(body))
            .show(root, |ui| {
                egui::ScrollArea::vertical()
                    .auto_shrink(false)
                    .show(ui, |ui| {
                        egui::Frame::new()
                            .inner_margin(egui::Margin::symmetric(MARGIN as i8, 22))
                            .show(ui, |ui| {
                                ui.set_min_width(ui.available_width());
                                self.locations(ui);
                                ui.add_space(10.0);
                                ui.separator();
                                ui.add_space(8.0);
                                self.next_steps(ui);
                            });
                    });
            });
    }

    fn band(&mut self, ui: &mut egui::Ui, headline: &Headline) {
        let (rect, _) = ui.allocate_exact_size(ui.available_size(), Sense::hover());
        let painter = ui.painter().clone();
        let middle = rect.center().y;
        let mut right = rect.right() - MARGIN;

        if let Some(action) = headline.action {
            let label = if !self.restore_running {
                action
            } else if self.restore_cloud {
                "Testing cloud copy…"
            } else {
                "Checking download…"
            };
            let font = bold(17.0);
            let text = painter.layout_no_wrap(label.into(), font.clone(), INK);
            let size = Vec2::new(text.size().x + 56.0, 52.0);
            let button = Rect::from_min_size(Pos2::new(right - size.x, middle - 26.0), size);
            right = button.left() - 24.0;
            let clicked = ui
                .add_enabled_ui(!self.restore_running, |ui| {
                    ui.put(
                        button,
                        egui::Button::new(RichText::new(label).font(font).color(INK))
                            .fill(Color32::WHITE)
                            .stroke(egui::Stroke::NONE)
                            .corner_radius(8),
                    )
                    .on_hover_cursor(CursorIcon::PointingHand)
                    .clicked()
                })
                .inner;
            if clicked {
                self.start();
            }
        }

        let left = rect.left() + MARGIN;
        if self.running {
            // The band is the progress bar.
            let filled = Rect::from_min_size(
                rect.min,
                Vec2::new(rect.width() * self.shown_progress, rect.height()),
            );
            painter.rect_filled(filled, 0.0, BLUE_FILL);
            let percent = (self.shown_progress * 100.0).floor() as u32;
            painter.text(
                Pos2::new(left, middle),
                egui::Align2::LEFT_CENTER,
                format!("{percent}%"),
                light(54.0),
                Color32::WHITE,
            );
        } else {
            let radius = 50.0;
            let center = Pos2::new(left + radius, middle);
            mark(&painter, center, radius, headline.mark, headline.band);
        }

        let text_left = left + 134.0;
        let wrap = right - text_left;
        let title = painter.layout(headline.title.clone(), bold(36.0), Color32::WHITE, wrap);
        let detail = painter.layout(
            headline.detail.clone(),
            egui::FontId::proportional(16.0),
            Color32::WHITE,
            wrap,
        );
        let gap = 6.0;
        let top = middle - (title.size().y + gap + detail.size().y) / 2.0;
        let below = top + title.size().y + gap;
        painter.galley(Pos2::new(text_left, top), title, Color32::WHITE);
        painter.galley(Pos2::new(text_left, below), detail, Color32::WHITE);
    }

    fn locations(&mut self, ui: &mut egui::Ui) {
        const GAP: f32 = 44.0;
        let folders = self.folders.clone();
        let copy = match &folders.drive {
            Some(_) => ("Google Drive", Icon::CloudUpload),
            None => ("Photo Backups", Icon::Folder),
        };
        let places = [
            ("iCloud Photos", Icon::Cloud, folders.source.as_path()),
            ("Local Backup", Icon::Computer, folders.library.as_path()),
            (copy.0, copy.1, folders.archive.as_path()),
        ];
        let muted = palette(ui.ctx()).muted;
        ui.scope(|ui| {
            ui.spacing_mut().item_spacing.x = GAP;
            let top = ui.cursor().min;
            let column = (ui.available_width() - 2.0 * GAP) / 3.0;
            for gap in [1.0, 2.0] {
                let left = top.x + gap * column + (gap - 1.0) * GAP;
                let center = Pos2::new(left + GAP / 2.0 - 6.0, top.y + 12.0);
                let rect = Rect::from_center_size(center, Vec2::splat(18.0));
                icon(ui.painter(), rect, Icon::Arrow, muted);
            }
            ui.columns(3, |columns| {
                for (index, (ui, (name, symbol, path))) in
                    columns.iter_mut().zip(places).enumerate()
                {
                    ui.spacing_mut().item_spacing.x = 9.0;
                    // Columns justify text by default; keep it ragged-right.
                    ui.with_layout(Layout::top_down(egui::Align::Min), |ui| {
                        let drive = folders.drive.as_deref().filter(|_| index == 2);
                        self.location(ui, index, name, symbol, path, drive);
                    });
                }
            });
        });
        if let Some(error) = &self.folder_error {
            ui.label(RichText::new(error).color(palette(ui.ctx()).bad));
        }
    }

    /// One location. `drive` names the Google Drive destination, which replaces `path`.
    fn location(
        &mut self,
        ui: &mut egui::Ui,
        index: usize,
        name: &str,
        symbol: Icon,
        path: &Path,
        drive: Option<&str>,
    ) {
        let colors = palette(ui.ctx());
        ui.horizontal(|ui| {
            let (rect, _) = ui.allocate_exact_size(Vec2::splat(22.0), Sense::hover());
            icon(ui.painter(), rect, symbol, colors.text);
            ui.label(RichText::new(name).font(semibold(17.0)));
        });
        ui.horizontal(|ui| {
            let verb = if index == 0 { "found" } else { "verified" };
            let (symbol, text, color, hover) = match &self.steps[index] {
                Status::Done(detail, files) => (
                    Some(Icon::Check),
                    count(*files, &format!(" {verb}")),
                    colors.ok,
                    detail.as_str(),
                ),
                Status::Failed => (
                    Some(Icon::Warning),
                    "Needs attention".into(),
                    colors.bad,
                    "",
                ),
                Status::Working => {
                    ui.add(egui::Spinner::new().size(15.0).color(colors.accent));
                    (None, format!("{}…", self.working(index)), colors.text, "")
                }
                Status::Waiting if self.running => (None, "Waiting".into(), colors.muted, ""),
                Status::Waiting => match &self.last_backup {
                    Some(last) => (
                        None,
                        count(last.files[index], " at last backup"),
                        colors.muted,
                        "",
                    ),
                    None => (None, "Not checked yet".into(), colors.muted, ""),
                },
            };
            if let Some(symbol) = symbol {
                let (rect, _) = ui.allocate_exact_size(Vec2::splat(17.0), Sense::hover());
                icon(ui.painter(), rect, symbol, color);
            }
            let label = ui.label(RichText::new(text).color(color));
            if !hover.is_empty() {
                label.on_hover_text(hover);
            }
        });
        // Rebuilding the path gives it one kind of separator.
        let path: PathBuf = path.components().collect();
        let small = |text: String| RichText::new(text).size(12.5).color(colors.muted);
        match drive {
            Some(destination) => ui.label(small(destination.into())),
            None => ui
                .label(small(short_path(&path)))
                .on_hover_text(path.display().to_string()),
        };
        ui.horizontal(|ui| {
            let open = ui.link("Open").on_hover_text(match drive {
                Some(_) => "Open Google Drive in your browser".into(),
                None => format!("Open {} in File Explorer", path.display()),
            });
            if open.clicked() {
                self.folder_error = match drive {
                    // Explorer hands a web address to the default browser.
                    Some(_) => open_folder_or_file("https://drive.google.com/drive/".as_ref()),
                    None => open_folder(&path),
                }
                .err();
            }
            if index == 1 && !self.saved.is_empty() && !self.running {
                let label = match (self.show_saved, self.saved.len()) {
                    (true, _) => "Hide new files".into(),
                    (false, 1) => "See 1 new file".into(),
                    (false, new) => format!("See {new} new files"),
                };
                if ui.link(label).clicked() {
                    self.show_saved = !self.show_saved;
                }
            }
        });
    }

    fn next_steps(&mut self, ui: &mut egui::Ui) {
        if !self.deleted.is_empty() {
            self.confirm_deleted(ui);
            return;
        }
        if let Some(error) = &self.error {
            self.problem(ui, error);
        }
        if let Some(report) = &self.forgot {
            forgot_summary(ui, report);
        }
        if !self.unsupported.is_empty() {
            self.left_out(ui);
        }
        if self.show_saved && !self.saved.is_empty() && !self.running {
            self.new_files(ui);
        } else if self.error.is_none() {
            self.checks(ui);
        }
    }

    /// Lists files gone from the local backup, with the choice of what to do about them.
    fn confirm_deleted(&mut self, ui: &mut egui::Ui) {
        let colors = palette(ui.ctx());
        let files = count(self.deleted.len() as u64, "");
        let mut choice = None;
        let were = if self.deleted.len() == 1 {
            "was"
        } else {
            "were"
        };
        heading(
            ui,
            &format!("{files} {were} removed from your local backup"),
        );
        ui.label(
            RichText::new(if self.on_drive() {
                "If you deleted them on purpose, forget them: backups stop bringing them back. \
                 Their copies on Google Drive stay until you delete them there. Your phone and \
                 iCloud files are not touched."
            } else {
                "If you deleted them on purpose, forget them: backups stop bringing them back, \
                 and their copies in Photo Backups are removed too. Your phone and iCloud files \
                 are not touched."
            })
            .color(colors.muted),
        );
        // Every name is listed, since forgetting deletes the Photo Backups copies.
        path_list(
            ui,
            "deleted files",
            self.deleted.iter().map(|entry| entry.path.clone()),
        );
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            let forget = RichText::new(format!("Forget {files}")).font(semibold(14.0));
            if ui.button(forget).clicked() {
                choice = Some(Deletions::Forget(self.deleted.clone()));
            }
            if ui
                .button("Put back what's still in iCloud")
                .on_hover_text(
                    "Back up as usual. Files no longer in iCloud stay missing, and the check \
                     will stop on them.",
                )
                .clicked()
            {
                choice = Some(Deletions::PutBack);
            }
            if ui.button("Cancel").clicked() {
                self.deleted.clear();
            }
        });
        if let Some(choice) = choice {
            self.start_with(choice);
        }
    }

    fn problem(&self, ui: &mut egui::Ui, error: &str) {
        let failed = self
            .steps
            .iter()
            .position(|step| matches!(step, Status::Failed));
        heading(
            ui,
            match failed {
                Some(0) => "Saving from iCloud didn't finish",
                Some(1) => "Your local backup didn't pass its check",
                Some(_) if self.on_drive() => "The Google Drive copy didn't finish",
                Some(_) => "The Photo Backups copy didn't finish",
                None => "The backup didn't finish",
            },
        );
        if failed == Some(2) {
            ui.label("Your local backup passed its check. Only this copy needs another try.");
        }
        details(ui, error);
    }

    /// Source files the app doesn't know how to save.
    fn left_out(&self, ui: &mut egui::Ui) {
        let colors = palette(ui.ctx());
        let files = count(self.unsupported.len() as u64, "");
        ui.label(
            RichText::new(format!("Not backed up: {files} in iCloud Photos"))
                .font(semibold(16.0))
                .color(colors.warn),
        );
        ui.label(
            RichText::new(
                "PhotoKeep doesn't save these file types. Copy them yourself before deleting \
                 them from iCloud.",
            )
            .color(colors.muted),
        );
        path_list(
            ui,
            "unsupported files",
            self.unsupported.iter().map(|path| backup::display(path)),
        );
        ui.add_space(14.0);
    }

    /// Lists the files the last backup saved, with links to open them or find them in Explorer.
    fn new_files(&mut self, ui: &mut egui::Ui) {
        const SHOWN: usize = 8;
        heading(ui, "Newly saved. Open a few to check them.");
        let colors = palette(ui.ctx());
        let mut error = None;
        for path in self.saved.iter().take(SHOWN) {
            ui.horizontal(|ui| {
                let name = path.file_name().unwrap_or_default().to_string_lossy();
                ui.label(name).on_hover_text(path.display().to_string());
                ui.with_layout(Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.link("Show in folder").clicked() {
                        error = show_in_folder(path).err();
                    }
                    if ui.link("Open").clicked() {
                        error = open_folder_or_file(path).err();
                    }
                });
            });
        }
        if self.saved.len() > SHOWN {
            let more = self.saved.len() - SHOWN;
            ui.label(
                RichText::new(format!("…and {more} more in your local backup")).color(colors.muted),
            );
        }
        if error.is_some() {
            self.folder_error = error;
        }
    }

    /// What to confirm by hand before deleting anything from the phone.
    fn checks(&mut self, ui: &mut egui::Ui) {
        heading(ui, "Before you delete photos from your iPhone");
        let muted = palette(ui.ctx()).muted;
        ui.scope(|ui| {
            ui.spacing_mut().item_spacing.x = 34.0;
            ui.columns(2, |columns| {
                check(
                    &mut columns[0],
                    Icon::Phone,
                    "Compare with your phone",
                    "Count every item, including both parts of your Live Photo.",
                    |_| {},
                );
                let detail = if self.on_drive() {
                    "Download the backup folder from Google Drive, then check the folder you \
                     downloaded."
                } else {
                    "Once OneDrive uploads, test a fresh download automatically or check a folder \
                     you downloaded."
                };
                check(
                    &mut columns[1],
                    Icon::Download,
                    "Test a fresh cloud download",
                    detail,
                    |ui| self.restore(ui),
                );
            });
        });
        ui.add_space(8.0);
        ui.label(
            RichText::new("PhotoKeep never changes or deletes files on your phone or in iCloud.")
                .size(12.5)
                .color(muted),
        );
    }

    fn restore(&mut self, ui: &mut egui::Ui) {
        let colors = palette(ui.ctx());
        let list = self.recovery_manifest.as_ref().map_or_else(
            || "Run a backup first".into(),
            |path| {
                format!(
                    "Recovery file list: {}",
                    path.file_name().unwrap_or_default().to_string_lossy()
                )
            },
        );
        ui.label(RichText::new(list).size(12.5).color(colors.muted));
        ui.add_space(2.0);
        let idle = !self.running && !self.restore_running;
        // This test works through OneDrive's online-only files. Drive uploads are always compared.
        if !self.on_drive()
            && ui
                .add_enabled(idle, egui::Button::new("Test the cloud copy"))
                .clicked()
        {
            self.start_cloud_test();
        }
        if ui
            .add_enabled(idle, egui::Button::new("Check a downloaded folder…"))
            .clicked()
        {
            self.start_restore();
        }
        if self.restore_running {
            ui.add(
                egui::ProgressBar::new(self.restore_progress)
                    .fill(BLUE_FILL)
                    .show_percentage(),
            );
            if self.close_blocked {
                ui.label(
                    RichText::new(
                        "Still checking. Close the window after the restore check finishes.",
                    )
                    .color(colors.warn),
                );
            }
        }
        if let Some(error) = &self.restore_error {
            ui.label(RichText::new(error).color(colors.bad));
        }
        let passed = |text: String| RichText::new(text).font(semibold(14.0)).color(colors.ok);
        match &self.restore_result {
            Some(RestoreEvent::CloudPassed { files, manifest }) => {
                ui.label(passed(format!(
                    "Cloud test passed: {files} files downloaded from OneDrive match {manifest}."
                )));
            }
            Some(RestoreEvent::Passed { files, manifest }) => {
                ui.label(passed(format!(
                    "Downloaded copy verified: all {files} files match {manifest}."
                )));
                let source = if self.on_drive() {
                    "Google Drive"
                } else {
                    "the OneDrive website"
                };
                ui.label(
                    RichText::new(format!(
                        "This proves recovery only if you downloaded this folder from {source}."
                    ))
                    .size(12.5)
                    .color(colors.muted),
                );
            }
            Some(RestoreEvent::Failed(error)) => {
                let title = if self.restore_cloud {
                    "The cloud test failed"
                } else {
                    "The downloaded copy doesn't match"
                };
                ui.label(RichText::new(title).font(semibold(14.0)).color(colors.bad));
                details(ui, error);
            }
            _ => {}
        }
    }
}

/// "1 file" or "12 files", followed by `rest`.
fn count(files: u64, rest: &str) -> String {
    format!(
        "{files} {}{rest}",
        if files == 1 { "file" } else { "files" }
    )
}

fn heading(ui: &mut egui::Ui, text: &str) {
    ui.label(RichText::new(text).font(semibold(16.0)));
    ui.add_space(3.0);
}

/// One item of the checklist: an icon beside its text and controls.
fn check(
    ui: &mut egui::Ui,
    symbol: Icon,
    title: &str,
    detail: &str,
    controls: impl FnOnce(&mut egui::Ui),
) {
    ui.spacing_mut().item_spacing.x = 13.0;
    let colors = palette(ui.ctx());
    ui.with_layout(Layout::left_to_right(egui::Align::Min), |ui| {
        let (rect, _) = ui.allocate_exact_size(Vec2::splat(24.0), Sense::hover());
        icon(ui.painter(), rect, symbol, colors.accent);
        ui.vertical(|ui| {
            ui.label(RichText::new(title).font(semibold(14.5)));
            ui.label(RichText::new(detail).color(colors.muted));
            controls(ui);
        });
    });
}

/// Error text to read or copy. Long text scrolls.
fn details(ui: &mut egui::Ui, text: &str) {
    ui.add_space(4.0);
    egui::Frame::new()
        .fill(palette(ui.ctx()).hover)
        .corner_radius(7)
        .inner_margin(egui::Margin::symmetric(14, 11))
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            egui::ScrollArea::vertical()
                .id_salt("details")
                .max_height(170.0)
                // The page scrolls too, so without this egui squeezes the box to a few rows.
                .min_scrolled_height(170.0)
                .show(ui, |ui| {
                    ui.add(egui::Label::new(RichText::new(text).monospace()).selectable(true));
                });
        });
}

/// Every path, in a box that scrolls once it gets long.
fn path_list(ui: &mut egui::Ui, id: &str, paths: impl Iterator<Item = String>) {
    egui::ScrollArea::vertical()
        .id_salt(id)
        .max_height(150.0)
        // The page scrolls too, so without this egui squeezes the box to a few rows.
        .min_scrolled_height(150.0)
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            for path in paths {
                ui.label(RichText::new(path).monospace());
            }
        });
}

fn forgot_summary(ui: &mut egui::Ui, report: &ForgetReport) {
    let colors = palette(ui.ctx());
    let forgotten = report.forgotten.len();
    let removed = report.archive_removed.len();
    let copies = if removed == 1 { "copy" } else { "copies" };
    let summary = if removed == 0 {
        format!("Forgot {forgotten} deleted files.")
    } else if forgotten == 0 {
        format!("Removed {removed} {copies} from Photo Backups that an earlier backup couldn't.")
    } else {
        format!(
            "Forgot {forgotten} deleted files and removed {removed} {copies} from Photo Backups."
        )
    };
    if removed > 0 || forgotten > 0 {
        ui.label(RichText::new(summary).color(colors.muted));
    }
    for path in &report.archive_kept {
        ui.label(
            RichText::new(format!(
                "Kept in Photo Backups because it differs from the deleted file: {path}"
            ))
            .color(colors.warn),
        );
    }
    for (path, error) in &report.archive_failed {
        ui.label(
            RichText::new(format!(
                "Couldn't remove from Photo Backups, so the next backup tries again: {path} ({error})"
            ))
            .color(colors.warn),
        );
    }
    ui.add_space(10.0);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backup::Folders;

    fn app(root: &Path, drive: Option<&str>) -> App {
        App::new(Folders {
            source: root.join("iCloud"),
            library: root.join("library"),
            archive: root.join("archive"),
            drive: drive.map(Into::into),
        })
    }

    #[test]
    fn says_backed_up_only_when_every_file_reached_google_drive() {
        let temp = tempfile::tempdir().unwrap();
        let backed_up = "Your photos are backed up";

        let mut on_drive = app(temp.path(), Some("drive:Photos"));
        assert_eq!(on_drive.headline().title, "Ready when you are");
        on_drive.finished = true;
        assert_eq!(on_drive.headline().title, backed_up);
        on_drive.unsupported.push("notes.txt".into());
        assert_ne!(on_drive.headline().title, backed_up);
        on_drive.unsupported.clear();
        on_drive.error = Some("no connection".into());
        assert_ne!(on_drive.headline().title, backed_up);

        let mut on_onedrive = app(temp.path(), None);
        on_onedrive.finished = true;
        assert_ne!(on_onedrive.headline().title, backed_up);
    }

    #[test]
    fn shows_the_last_backup_at_startup() {
        let temp = tempfile::tempdir().unwrap();
        std::fs::create_dir(temp.path().join("library")).unwrap();
        last_backup::save(&temp.path().join("library"), "drive:Photos", [3, 3, 5]).unwrap();
        let title = |drive| app(temp.path(), Some(drive)).headline().title;
        assert_eq!(title("drive:Photos"), "Last backed up today");
        assert_eq!(title("drive:Elsewhere"), "Ready when you are");
    }
}
