#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod backup;
mod icon;
#[cfg(windows)]
mod picker;
mod stage;
mod theme;

use anyhow::Context;
use backup::{Deletions, Event, Folders, RestoreEvent};
use clap::Parser;
use eframe::egui::{self, Align2, Color32, CursorIcon, RichText, Sense, Stroke, Vec2};
use photoxfer_core::{
    drive::DESTINATION_VARIABLE,
    forget::{Deleted, ForgetReport},
};
use std::{path::PathBuf, sync::mpsc};
use theme::*;

const SIDEBAR_WIDTH: f32 = 300.0;

struct Step {
    hint: &'static str,
    working: &'static str,
}

const STEPS: [Step; 3] = [
    Step {
        hint: "Copy new or missing photos and videos.",
        working: "Saving from iCloud",
    },
    Step {
        hint: "Verify the contents of every saved file.",
        working: "Checking library",
    },
    Step {
        hint: "Update and verify your second copy on this computer.",
        working: "Checking backups",
    },
];

/// Replaces the last step when Google Drive holds the second copy.
const DRIVE_STEP: Step = Step {
    hint: "Upload to Google Drive and compare every file.",
    working: "Uploading and comparing",
};

/// What a sidebar tile opens.
enum Place<'a> {
    Folder(&'a std::path::Path),
    Drive(&'a str),
}

#[derive(Parser)]
struct Args {
    #[arg(long)]
    from: Option<PathBuf>,
    #[arg(long)]
    to: Option<PathBuf>,
    #[arg(long)]
    archive: Option<PathBuf>,
    /// Keep the second copy on Google Drive instead of in --archive: an rclone remote and folder,
    /// such as photoxfer:PhotoXfer. Defaults to the PHOTOXFER_DRIVE environment variable.
    #[arg(long)]
    drive: Option<String>,
}

#[derive(Default)]
enum Status {
    #[default]
    Waiting,
    Working,
    Done(String, u64),
    Failed,
}

struct App {
    folders: Folders,
    steps: [Status; 3],
    receiver: Option<mpsc::Receiver<Event>>,
    running: bool,
    finished: bool,
    close_blocked: bool,
    error: Option<String>,
    folder_error: Option<String>,
    /// The worker's latest overall progress, and the eased value the progress bar shows.
    progress: f32,
    shown_progress: f32,
    /// Files the last backup saved to the library.
    saved: Vec<PathBuf>,
    /// Source files the last backup left out because the app doesn't save their type.
    unsupported: Vec<PathBuf>,
    /// Files gone from the saved library, waiting for you to forget them or put them back.
    deleted: Vec<Deleted>,
    forgot: Option<ForgetReport>,
    recovery_manifest: Option<PathBuf>,
    restore_receiver: Option<mpsc::Receiver<RestoreEvent>>,
    restore_running: bool,
    restore_cloud: bool,
    restore_progress: f32,
    restore_result: Option<RestoreEvent>,
    restore_error: Option<String>,
}

impl App {
    fn new(folders: Folders) -> Self {
        Self {
            recovery_manifest: folders.recovery_manifest(),
            folders,
            steps: Default::default(),
            receiver: None,
            running: false,
            finished: false,
            close_blocked: false,
            error: None,
            folder_error: None,
            progress: 0.0,
            shown_progress: 0.0,
            saved: Vec::new(),
            unsupported: Vec::new(),
            deleted: Vec::new(),
            forgot: None,
            restore_receiver: None,
            restore_running: false,
            restore_cloud: false,
            restore_progress: 0.0,
            restore_result: None,
            restore_error: None,
        }
    }

    /// Whether Google Drive holds the second copy, instead of Photo Backups.
    fn on_drive(&self) -> bool {
        self.folders.drive.is_some()
    }

    fn second_copy(&self) -> &'static str {
        if self.on_drive() {
            "Google Drive"
        } else {
            "Photo Backups"
        }
    }

    fn step(&self, index: usize) -> &'static Step {
        if index == 2 && self.on_drive() {
            &DRIVE_STEP
        } else {
            &STEPS[index]
        }
    }

    fn start(&mut self) {
        self.start_with(Deletions::Ask);
    }

    fn start_with(&mut self, deletions: Deletions) {
        if self.running || self.restore_running {
            return;
        }
        self.steps = Default::default();
        self.finished = false;
        self.close_blocked = false;
        self.error = None;
        self.progress = 0.0;
        self.shown_progress = 0.0;
        self.saved.clear();
        self.unsupported.clear();
        self.deleted.clear();
        self.forgot = None;
        self.running = true;
        let (sender, receiver) = mpsc::channel();
        self.receiver = Some(receiver);
        let folders = self.folders.clone();
        std::thread::spawn(move || {
            backup::run(&folders, deletions, |event| {
                let _ = sender.send(event);
            })
        });
    }

    fn fail(&mut self, message: String) {
        for step in &mut self.steps {
            if matches!(step, Status::Working) {
                *step = Status::Failed;
            }
        }
        self.error = Some(message);
        self.running = false;
    }

    fn poll(&mut self) {
        let Some(receiver) = self.receiver.take() else {
            return;
        };
        self.receiver = loop {
            match receiver.try_recv() {
                Ok(Event::Started(index)) => self.steps[index] = Status::Working,
                Ok(Event::Progress(done)) => self.progress = done,
                Ok(Event::Saved(paths)) => self.saved = paths,
                Ok(Event::Unsupported(paths)) => self.unsupported = paths,
                Ok(Event::Completed(index, text, files)) => {
                    self.steps[index] = Status::Done(text, files)
                }
                Ok(Event::Failed(message)) => self.fail(message),
                Ok(Event::Deleted(found)) => {
                    self.deleted = found;
                    self.running = false;
                }
                Ok(Event::Forgot(report)) => self.forgot = Some(report),
                Ok(Event::Finished) => {
                    self.finished = true;
                    self.running = false;
                    self.recovery_manifest = self.folders.recovery_manifest();
                }
                Err(mpsc::TryRecvError::Empty) => break Some(receiver),
                Err(mpsc::TryRecvError::Disconnected) => {
                    if self.running {
                        self.fail(
                            "The backup worker stopped unexpectedly. \
                             Keep your phone/iCloud copies and try again."
                                .into(),
                        );
                    }
                    break None;
                }
            }
        };
    }

    fn poll_restore(&mut self) {
        let Some(receiver) = self.restore_receiver.take() else {
            return;
        };
        self.restore_receiver = loop {
            match receiver.try_recv() {
                Ok(RestoreEvent::Progress(done)) => self.restore_progress = done,
                Ok(result) => {
                    self.restore_result = Some(result);
                    self.restore_running = false;
                    self.close_blocked = false;
                }
                Err(mpsc::TryRecvError::Empty) => break Some(receiver),
                Err(mpsc::TryRecvError::Disconnected) => {
                    if self.restore_running {
                        self.restore_result = Some(RestoreEvent::Failed(
                            "The restore check worker stopped unexpectedly. Keep your phone/iCloud copies and try again.".into(),
                        ));
                        self.restore_running = false;
                        self.close_blocked = false;
                    }
                    break None;
                }
            }
        };
    }

    fn start_restore(&mut self) {
        if self.running || self.restore_running {
            return;
        }
        self.restore_cloud = false;
        #[cfg(windows)]
        let chosen = picker::folder();
        #[cfg(not(windows))]
        let chosen: anyhow::Result<Option<PathBuf>> =
            Err(anyhow::anyhow!("The folder picker requires Windows."));
        let folder = match chosen {
            Ok(Some(folder)) => folder,
            Ok(None) => return,
            Err(error) => {
                self.restore_result = None;
                self.restore_error =
                    Some(format!("Could not choose a downloaded folder: {error:#}"));
                return;
            }
        };
        self.restore_result = None;
        let onedrive = std::env::var_os("OneDrive").map(PathBuf::from);
        self.restore_error =
            backup::refuse_restore_folder(&folder, &self.folders, onedrive.as_deref());
        if self.restore_error.is_some() {
            return;
        }
        let Some(manifest) = photoxfer_core::archive::latest_manifest(&folder) else {
            self.restore_error = Some("No recovery file list found. Download the manifests folder containing library-*.tsv along with the backup files.".into());
            return;
        };
        self.restore_running = true;
        self.restore_progress = 0.0;
        self.close_blocked = false;
        let (sender, receiver) = mpsc::channel();
        self.restore_receiver = Some(receiver);
        std::thread::spawn(move || {
            backup::run_restore(&folder, &manifest, |event| {
                let _ = sender.send(event);
            });
        });
    }

    fn start_cloud_test(&mut self) {
        if self.running || self.restore_running {
            return;
        }
        self.restore_cloud = true;
        self.restore_running = true;
        self.restore_progress = 0.0;
        self.restore_result = None;
        self.restore_error = None;
        self.close_blocked = false;
        let (sender, receiver) = mpsc::channel();
        self.restore_receiver = Some(receiver);
        let archive = self.folders.archive.clone();
        let onedrive = ["OneDrive", "OneDriveConsumer", "OneDriveCommercial"]
            .into_iter()
            .find_map(std::env::var_os)
            .map(PathBuf::from);
        std::thread::spawn(move || {
            backup::run_cloud_test(&archive, onedrive.as_deref(), |event| {
                let _ = sender.send(event);
            });
        });
    }

    fn restore_card(&mut self, ui: &mut egui::Ui) {
        let list = self.recovery_manifest.as_ref().map_or_else(
            || "Run a backup first".into(),
            |path| {
                format!(
                    "Recovery file list to download: {}",
                    path.file_name().unwrap_or_default().to_string_lossy()
                )
            },
        );
        ui.label(RichText::new(list).size(12.0).color(FAINT));
        // This test works through OneDrive's online-only files. Drive uploads are always compared.
        if !self.on_drive()
            && ui
                .add_enabled(
                    !self.running && !self.restore_running,
                    egui::Button::new("Test the cloud copy"),
                )
                .clicked()
        {
            self.start_cloud_test();
        }
        if ui
            .add_enabled(
                !self.running && !self.restore_running,
                egui::Button::new("Check a downloaded folder…"),
            )
            .clicked()
        {
            self.start_restore();
        }
        if self.restore_running {
            ui.add(egui::ProgressBar::new(self.restore_progress).show_percentage());
            if self.close_blocked {
                ui.label(
                    RichText::new(
                        "Still checking. Close the window after the restore check finishes.",
                    )
                    .size(12.5)
                    .color(AMBER),
                );
            }
        }
        if let Some(error) = &self.restore_error {
            ui.label(RichText::new(error).size(12.5).color(ERROR));
        }
        match &self.restore_result {
            Some(RestoreEvent::CloudPassed { files, manifest }) => {
                banner(ui, SUCCESS, |ui| {
                    ui.label(
                        RichText::new(format!(
                            "Cloud test passed: {files} files downloaded from OneDrive match {manifest}."
                        ))
                        .font(semibold(15.5))
                        .color(SUCCESS),
                    );
                });
            }
            Some(RestoreEvent::Passed { files, manifest }) => {
                banner(ui, SUCCESS, |ui| {
                    ui.label(
                        RichText::new(format!(
                            "Cloud copy verified: all {files} files match {manifest}"
                        ))
                        .font(semibold(15.5))
                        .color(SUCCESS),
                    );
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
                        .color(MUTED),
                    );
                });
            }
            Some(RestoreEvent::Failed(error)) => {
                banner(ui, ERROR, |ui| {
                    ui.label(
                        RichText::new(if self.restore_cloud {
                            "The cloud test failed"
                        } else {
                            "The downloaded copy doesn't match"
                        })
                        .font(semibold(15.5))
                        .color(ERROR),
                    );
                    egui::CollapsingHeader::new(
                        RichText::new("Technical details").size(13.5).color(TEXT),
                    )
                    .default_open(true)
                    .show(ui, |ui| {
                        egui::ScrollArea::vertical()
                            .max_height(110.0)
                            .show(ui, |ui| {
                                ui.add(
                                    egui::Label::new(RichText::new(error).monospace().color(MUTED))
                                        .selectable(true),
                                );
                            });
                    });
                });
            }
            _ => {}
        }
    }

    fn sidebar(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            let (rect, _) = ui.allocate_exact_size(Vec2::splat(36.0), Sense::hover());
            logo(ui.painter(), rect);
            ui.add_space(4.0);
            ui.vertical(|ui| {
                ui.add_space(1.0);
                ui.label(RichText::new("PhotoXfer").font(bold(18.0)));
                ui.label(RichText::new("iPhone photo backup").size(12.5).color(MUTED));
            });
        });
        ui.add_space(30.0);
        ui.label(eyebrow("YOUR FOLDERS"));
        ui.add_space(4.0);
        let folders = self.folders.clone();
        let tiles = [
            (
                "iCloud Photos",
                "found",
                Place::Folder(&folders.source),
                CYAN,
            ),
            (
                "Saved library",
                "verified",
                Place::Folder(&folders.library),
                VIOLET,
            ),
            (
                self.second_copy(),
                "verified",
                match &folders.drive {
                    Some(destination) => Place::Drive(destination),
                    None => Place::Folder(&folders.archive),
                },
                AMBER,
            ),
        ];
        for (index, (label, verb, place, color)) in tiles.into_iter().enumerate() {
            self.folder_tile(ui, index, label, verb, place, color);
            ui.add_space(4.0);
        }
        if let Some(error) = &self.folder_error {
            ui.add_space(4.0);
            ui.label(RichText::new(error).size(12.5).color(ERROR));
        }
        ui.with_layout(egui::Layout::bottom_up(egui::Align::Min), |ui| {
            ui.label(
                RichText::new("Your phone and iCloud files are never changed or deleted.")
                    .size(12.0)
                    .color(FAINT),
            );
        });
    }

    fn folder_tile(
        &mut self,
        ui: &mut egui::Ui,
        index: usize,
        label: &str,
        verb: &str,
        place: Place,
        color: Color32,
    ) {
        let (location, hover) = match &place {
            Place::Folder(path) => {
                let path: PathBuf = path.components().collect();
                (
                    short_path(&path),
                    format!("Open {} in File Explorer", path.display()),
                )
            }
            Place::Drive(destination) => (
                (*destination).to_owned(),
                "Open Google Drive in your browser".into(),
            ),
        };
        let mut tile = egui::Frame::new()
            .fill(CARD)
            .stroke(Stroke::new(1.0, LINE))
            .corner_radius(12)
            .inner_margin(egui::Margin::symmetric(14, 12))
            .begin(ui);
        {
            let ui = &mut tile.content_ui;
            ui.set_min_width(ui.available_width());
            ui.horizontal(|ui| {
                let (icon, _) = ui.allocate_exact_size(Vec2::new(18.0, 14.0), Sense::hover());
                if matches!(place, Place::Drive(_)) {
                    cloud_icon(ui.painter(), icon, color);
                } else {
                    folder_icon(ui.painter(), icon, color);
                }
                ui.label(RichText::new(label).font(semibold(14.5)));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.label(RichText::new("Open ›").size(12.5).color(MUTED));
                });
            });
            ui.add_space(2.0);
            let row = egui::Layout::left_to_right(egui::Align::Max);
            let size = Vec2::new(ui.available_width(), 30.0);
            ui.allocate_ui_with_layout(size, row, |ui| match &self.steps[index] {
                Status::Done(_, files) => {
                    ui.label(RichText::new(files.to_string()).font(bold(22.0)));
                    ui.label(
                        RichText::new(format!("files {verb}"))
                            .size(13.0)
                            .color(MUTED),
                    );
                }
                Status::Working => {
                    ui.add(egui::Spinner::new().size(16.0).color(color));
                    ui.label(RichText::new("Counting…").size(13.0).color(MUTED));
                }
                Status::Failed => {
                    ui.label(RichText::new("Needs attention").size(13.0).color(ERROR));
                }
                Status::Waiting => {
                    ui.label(RichText::new("—").font(bold(22.0)).color(FAINT));
                    ui.label(RichText::new("not checked yet").size(13.0).color(FAINT));
                }
            });
            ui.label(RichText::new(location).size(12.0).color(FAINT));
        }
        let response = tile
            .allocate_space(ui)
            .interact(Sense::click())
            .on_hover_cursor(CursorIcon::PointingHand)
            .on_hover_text(hover);
        if response.hovered() {
            tile.frame.fill = CARD_HOVER;
            tile.frame.stroke = Stroke::new(1.0, color.gamma_multiply(0.6));
        }
        tile.paint(ui);
        if response.clicked() {
            self.folder_error = match place {
                Place::Folder(path) => open_folder(&path.components().collect::<PathBuf>()),
                // Explorer hands a web address to the default browser.
                Place::Drive(_) => open_folder_or_file("https://drive.google.com/drive/".as_ref()),
            }
            .err();
        }
    }

    /// Photo Backups copies of files you chose to forget are the only thing a backup deletes.
    fn removed_copies(&self) -> bool {
        self.forgot
            .as_ref()
            .is_some_and(|report| !report.archive_removed.is_empty())
    }

    fn header(&self, ui: &mut egui::Ui) {
        let (title, detail, detail_color) = if self.running {
            if self.close_blocked {
                (
                    "Backing up…",
                    "Still running. Close the window after the backup finishes.",
                    AMBER,
                )
            } else {
                (
                    "Backing up…",
                    "Keep this window open until it finishes.",
                    MUTED,
                )
            }
        } else if !self.deleted.is_empty() {
            (
                "Confirm deleted files",
                "Some files are gone from your saved library. Nothing was saved or deleted yet.",
                MUTED,
            )
        } else if self.error.is_some() {
            (
                "Backup needs attention",
                if self.removed_copies() {
                    "Fix the problem below, then try again."
                } else {
                    "Nothing was deleted. Fix the problem below, then try again."
                },
                MUTED,
            )
        } else if self.finished {
            (
                if self.on_drive() {
                    "Backup checked"
                } else {
                    "Local backup checked"
                },
                match (self.on_drive(), self.unsupported.is_empty()) {
                    (true, true) => {
                        "Your saved library and Google Drive match your iCloud photos and videos."
                    }
                    (true, false) => {
                        "Your saved library and Google Drive match, but some iCloud files were not backed up. See below."
                    }
                    (false, true) => "Both local copies match your iCloud photos and videos.",
                    (false, false) => {
                        "Both local copies match, but some iCloud files were not backed up. See below."
                    }
                },
                MUTED,
            )
        } else {
            (
                "Ready when you are",
                if self.folders.drive.is_some() {
                    "Save new photos and videos, verify them, then upload to Google Drive."
                } else {
                    "Save new photos and videos, then verify both local copies."
                },
                MUTED,
            )
        };
        ui.label(RichText::new(title).font(bold(30.0)));
        ui.label(RichText::new(detail).size(15.0).color(detail_color));
    }

    /// Lists files gone from the saved library, with the choice of what to do about them.
    fn deleted_card(&mut self, ui: &mut egui::Ui) {
        let count = self.deleted.len();
        let mut choice = None;
        banner(ui, AMBER, |ui| {
            ui.label(
                RichText::new(format!(
                    "{count} {} removed from your saved library",
                    if count == 1 { "file was" } else { "files were" }
                ))
                .font(semibold(15.5))
                .color(AMBER),
            );
            ui.label(
                RichText::new(if self.on_drive() {
                    "If you deleted them on purpose, forget them: backups stop bringing them back. \
                     Their copies on Google Drive stay until you delete them there. Your phone and \
                     iCloud files are not touched."
                } else {
                    "If you deleted them on purpose, forget them: backups stop bringing them back, \
                     and their copies in Photo Backups are removed too. Your phone and iCloud \
                     files are not touched."
                })
                .color(MUTED),
            );
            ui.add_space(4.0);
            // Every name is listed, since forgetting deletes the Photo Backups copies.
            path_list(
                ui,
                "deleted files",
                self.deleted.iter().map(|e| e.path.clone()),
            );
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                let plural = if count == 1 { "file" } else { "files" };
                if ui
                    .button(RichText::new(format!("Forget these {count} {plural}")).font(semibold(14.0)))
                    .clicked()
                {
                    choice = Some(Deletions::Forget(self.deleted.clone()));
                }
                if ui
                    .button("Put back what's still in iCloud")
                    .on_hover_text("Back up as usual. Files no longer in iCloud stay missing, and the check will stop on them.")
                    .clicked()
                {
                    choice = Some(Deletions::PutBack);
                }
                if ui.button("Cancel").clicked() {
                    self.deleted.clear();
                }
            });
        });
        if let Some(choice) = choice {
            self.start_with(choice);
        }
    }

    fn result(&mut self, ui: &mut egui::Ui) {
        if !self.deleted.is_empty() {
            self.deleted_card(ui);
        } else if let Some(error) = &self.error {
            banner(ui, ERROR, |ui| {
                ui.label(
                    RichText::new("Keep your phone and iCloud copies")
                        .font(semibold(15.5))
                        .color(ERROR),
                );
                ui.label(
                    RichText::new(if self.removed_copies() {
                        "The backup stopped before finishing."
                    } else {
                        "The backup stopped before finishing. Nothing was deleted."
                    })
                    .color(MUTED),
                );
                ui.add_space(4.0);
                egui::CollapsingHeader::new(
                    RichText::new("Technical details").size(13.5).color(TEXT),
                )
                .default_open(true)
                .show(ui, |ui| {
                    egui::ScrollArea::vertical()
                        .max_height(110.0)
                        .show(ui, |ui| {
                            ui.add(
                                egui::Label::new(RichText::new(error).monospace().color(MUTED))
                                    .selectable(true),
                            );
                        });
                });
            });
        } else if self.finished {
            banner(ui, SUCCESS, |ui| {
                ui.label(
                    RichText::new(if self.on_drive() {
                        "Your saved library and Google Drive copy passed their checks"
                    } else {
                        "Both local copies passed their checks"
                    })
                    .font(semibold(15.5))
                    .color(SUCCESS),
                );
                ui.label(
                    RichText::new("Before deleting anything, finish the two checks below.")
                        .color(MUTED),
                );
                if let Some(report) = &self.forgot {
                    forgot_summary(ui, report);
                }
            });
        }
        if self.error.is_some()
            && let Some(report) = &self.forgot
        {
            ui.add_space(8.0);
            banner(ui, AMBER, |ui| forgot_summary(ui, report));
        }
        if !self.unsupported.is_empty() {
            ui.add_space(8.0);
            banner(ui, AMBER, |ui| {
                ui.label(
                    RichText::new(format!(
                        "Not backed up: {} in iCloud Photos",
                        match self.unsupported.len() {
                            1 => "1 file".into(),
                            count => format!("{count} files"),
                        }
                    ))
                    .font(semibold(15.5))
                    .color(AMBER),
                );
                ui.label(
                    RichText::new(
                        "PhotoXfer doesn't save these file types. Copy them yourself before \
                         deleting them from iCloud.",
                    )
                    .color(MUTED),
                );
                ui.add_space(4.0);
                path_list(
                    ui,
                    "unsupported files",
                    self.unsupported.iter().map(|path| backup::display(path)),
                );
            });
        }
    }

    /// Lists the files the last backup saved, with links to open them or find them in Explorer.
    fn new_files(&mut self, ui: &mut egui::Ui) {
        const SHOWN: usize = 8;
        ui.label(eyebrow("NEWLY SAVED · SPOT CHECK"));
        ui.add_space(2.0);
        let mut error = None;
        egui::Frame::new()
            .fill(CARD)
            .stroke(Stroke::new(1.0, LINE))
            .corner_radius(12)
            .inner_margin(egui::Margin::symmetric(14, 10))
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                for path in self.saved.iter().take(SHOWN) {
                    ui.horizontal(|ui| {
                        let name = path.file_name().unwrap_or_default().to_string_lossy();
                        ui.label(RichText::new(name).size(13.5))
                            .on_hover_text(path.display().to_string());
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui
                                .link(RichText::new("Show in folder").size(13.0))
                                .clicked()
                            {
                                error = show_in_folder(path).err();
                            }
                            if ui.link(RichText::new("Open").size(13.0)).clicked() {
                                error = open_folder_or_file(path).err();
                            }
                        });
                    });
                }
                if self.saved.len() > SHOWN {
                    ui.label(
                        RichText::new(format!(
                            "…and {} more in your saved library",
                            self.saved.len() - SHOWN
                        ))
                        .size(12.5)
                        .color(FAINT),
                    );
                }
            });
        if error.is_some() {
            self.folder_error = error;
        }
    }

    fn checklist(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.label(eyebrow("BEFORE DELETING PHOTOS"));
            ui.label(
                RichText::new("· confirm these yourself")
                    .size(12.0)
                    .color(FAINT),
            );
        });
        ui.add_space(2.0);
        let items = [
            (
                "Compare with your phone",
                "Count every item, including both parts of your Live Photo.",
            ),
            (
                "Test a fresh cloud download",
                if self.on_drive() {
                    "Download the backup folder from Google Drive, then check the folder you downloaded."
                } else {
                    "Once OneDrive uploads, test a fresh download automatically or check a folder you downloaded."
                },
            ),
        ];
        ui.columns(2, |columns| {
            for (column, (number, (title, detail))) in columns.iter_mut().zip((1..).zip(items)) {
                egui::Frame::new()
                    .fill(CARD)
                    .stroke(Stroke::new(1.0, LINE))
                    .corner_radius(12)
                    .inner_margin(14)
                    .show(column, |ui| {
                        ui.set_min_width(ui.available_width());
                        ui.horizontal(|ui| {
                            let (badge, _) =
                                ui.allocate_exact_size(Vec2::splat(22.0), Sense::hover());
                            ui.painter().circle_stroke(
                                badge.center(),
                                10.0,
                                Stroke::new(1.5, AMBER),
                            );
                            ui.painter().text(
                                badge.center(),
                                Align2::CENTER_CENTER,
                                number.to_string(),
                                semibold(12.0),
                                AMBER,
                            );
                            ui.label(RichText::new(title).font(semibold(14.5)));
                        });
                        // Columns justify text by default; keep it ragged-right.
                        ui.with_layout(egui::Layout::top_down(egui::Align::Min), |ui| {
                            ui.label(RichText::new(detail).size(13.0).color(MUTED));
                            if number == 2 {
                                self.restore_card(ui);
                            }
                        });
                    });
            }
        });
        ui.add_space(6.0);
        ui.label(
            RichText::new(if self.on_drive() {
                "Each backup compares Google's checksums with your library. A full download is the strongest test."
            } else {
                "Local checks can't confirm that OneDrive finished uploading."
            })
            .size(12.0)
            .color(FAINT),
        );
    }
}

/// Every path, in a box that scrolls once it gets long.
fn path_list(ui: &mut egui::Ui, id: &str, paths: impl Iterator<Item = String>) {
    egui::ScrollArea::vertical()
        .id_salt(id)
        .max_height(160.0)
        // The page scrolls too, so without this egui squeezes the box to a few rows.
        .min_scrolled_height(160.0)
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            for path in paths {
                ui.label(RichText::new(path).monospace().size(12.5).color(TEXT));
            }
        });
}

fn forgot_summary(ui: &mut egui::Ui, report: &ForgetReport) {
    let removed = report.archive_removed.len();
    let copies = if removed == 1 { "copy" } else { "copies" };
    let summary = if removed == 0 {
        format!("Forgot {} deleted files", report.forgotten.len())
    } else if report.forgotten.is_empty() {
        format!("Removed {removed} {copies} from Photo Backups that an earlier backup couldn't")
    } else {
        format!(
            "Forgot {} deleted files · removed {removed} {copies} from Photo Backups",
            report.forgotten.len()
        )
    };
    if removed > 0 || !report.forgotten.is_empty() {
        ui.label(RichText::new(summary).size(13.0).color(MUTED));
    }
    for path in &report.archive_kept {
        ui.label(
            RichText::new(format!(
                "Kept in Photo Backups because it differs from the deleted file: {path}"
            ))
            .size(12.5)
            .color(AMBER),
        );
    }
    for (path, error) in &report.archive_failed {
        ui.label(
            RichText::new(format!(
                "Couldn't remove from Photo Backups, so the next backup tries again: {path} ({error})"
            ))
            .size(12.5)
            .color(AMBER),
        );
    }
}

fn eyebrow(text: &str) -> RichText {
    RichText::new(text)
        .font(semibold(11.5))
        .color(FAINT)
        .extra_letter_spacing(1.2)
}

/// A card with a colored stripe down its left edge.
fn banner(ui: &mut egui::Ui, accent: Color32, add: impl FnOnce(&mut egui::Ui)) {
    let response = egui::Frame::new()
        .fill(accent.gamma_multiply(0.08))
        .stroke(Stroke::new(1.0, accent.gamma_multiply(0.35)))
        .corner_radius(12)
        .inner_margin(egui::Margin {
            left: 20,
            right: 16,
            top: 14,
            bottom: 14,
        })
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            add(ui);
        })
        .response;
    let rect = response.rect;
    let stripe = egui::Rect::from_min_max(
        rect.left_top() + Vec2::new(6.0, 12.0),
        rect.left_bottom() + Vec2::new(9.0, -12.0),
    );
    ui.painter().rect_filled(stripe, 2.0, accent);
}

/// Keeps a path to one sidebar line by dropping leading folders, since the end names the folder.
fn short_path(path: &std::path::Path) -> String {
    const MAX_CHARS: usize = 36;
    let full = path.display().to_string();
    if full.chars().count() <= MAX_CHARS {
        return full;
    }
    let mut tail = String::new();
    for part in path.iter().rev() {
        let part = part.to_string_lossy();
        if !tail.is_empty() && tail.chars().count() + part.chars().count() + 3 > MAX_CHARS {
            break;
        }
        tail = if tail.is_empty() {
            part.into_owned()
        } else {
            format!("{part}\\{tail}")
        };
    }
    format!("…\\{tail}")
}

fn open_folder(path: &std::path::Path) -> Result<(), String> {
    if !path.is_dir() {
        return Err(format!(
            "{} doesn't exist yet. Run a backup first.",
            path.display()
        ));
    }
    open_folder_or_file(path)
}

/// Explorer opens a folder in a window and a file in its default app.
fn open_folder_or_file(path: &std::path::Path) -> Result<(), String> {
    std::process::Command::new("explorer.exe")
        .arg(path)
        .spawn()
        .map(drop)
        .map_err(|error| format!("Could not open {}: {error}", path.display()))
}

/// Opens the file's folder in Explorer with the file selected.
fn show_in_folder(path: &std::path::Path) -> Result<(), String> {
    let mut command = std::process::Command::new("explorer.exe");
    // Explorer parses `/select,"path"` itself and rejects the quoting Rust adds to one argument.
    #[cfg(windows)]
    std::os::windows::process::CommandExt::raw_arg(
        &mut command,
        format!("/select,\"{}\"", path.display()),
    );
    command
        .spawn()
        .map(drop)
        .map_err(|error| format!("Could not show {}: {error}", path.display()))
}

impl eframe::App for App {
    fn ui(&mut self, root: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.poll();
        self.poll_restore();
        let ctx = root.ctx().clone();
        if self.running || self.restore_running {
            let dt = ctx.input(|i| i.stable_dt).min(0.1);
            self.shown_progress +=
                (self.progress - self.shown_progress) * (1.0 - (-dt * 6.0).exp());
            ctx.request_repaint();
            if ctx.input(|i| i.viewport().close_requested()) {
                ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
                self.close_blocked = true;
            }
        }
        egui::Panel::left("folders")
            .exact_size(SIDEBAR_WIDTH)
            .resizable(false)
            .show_separator_line(false)
            .frame(egui::Frame::new().fill(SIDEBAR).inner_margin(egui::Margin {
                left: 22,
                right: 22,
                top: 26,
                bottom: 20,
            }))
            .show(root, |ui| self.sidebar(ui));
        egui::CentralPanel::default()
            .frame(
                egui::Frame::new()
                    .fill(BACKGROUND)
                    .inner_margin(egui::Margin::symmetric(36, 28)),
            )
            .show(root, |ui| {
                egui::ScrollArea::vertical().show(ui, |ui| {
                    self.header(ui);
                    ui.add_space(14.0);
                    self.stage(ui);
                    ui.add_space(14.0);
                    self.result(ui);
                    if !self.saved.is_empty() {
                        ui.add_space(18.0);
                        self.new_files(ui);
                    }
                    ui.add_space(18.0);
                    self.checklist(ui);
                });
            });
    }
}

fn default_folders(args: Args) -> anyhow::Result<Folders> {
    let home = PathBuf::from(
        std::env::var_os("USERPROFILE")
            .context("USERPROFILE is not set; pass --from, --to, and --archive")?,
    );
    let onedrive = std::env::var_os("OneDrive")
        .map(PathBuf::from)
        .unwrap_or_else(|| home.join("OneDrive"));
    Ok(Folders {
        source: args.from.unwrap_or_else(|| home.join("iCloudPhotos")),
        library: args
            .to
            .unwrap_or_else(|| home.join("Pictures").join("iPhone Backup")),
        archive: args
            .archive
            .unwrap_or_else(|| onedrive.join("Photo Backups")),
        drive: args
            .drive
            .or_else(|| std::env::var(DESTINATION_VARIABLE).ok())
            .filter(|destination| !destination.trim().is_empty()),
    })
}

/// Asks Windows for a dark title bar so the frame matches the app.
#[cfg(windows)]
fn dark_title_bar(cc: &eframe::CreationContext) {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use windows::Win32::{Foundation::HWND, Graphics::Dwm};
    let Ok(handle) = cc.window_handle() else {
        return;
    };
    if let RawWindowHandle::Win32(handle) = handle.as_raw() {
        let enabled: i32 = 1;
        // SAFETY: the handle is the live window eframe just created, and the attribute value is
        // a BOOL that outlives the call. Failure (older Windows) just keeps the default frame.
        unsafe {
            let _ = Dwm::DwmSetWindowAttribute(
                HWND(handle.hwnd.get() as _),
                Dwm::DWMWA_USE_IMMERSIVE_DARK_MODE,
                std::ptr::from_ref(&enabled).cast(),
                size_of::<i32>() as u32,
            );
        }
    }
}

fn launch() -> anyhow::Result<()> {
    let folders = default_folders(Args::try_parse()?)?;
    eframe::run_native(
        "PhotoXfer",
        eframe::NativeOptions {
            viewport: egui::ViewportBuilder::default()
                .with_inner_size([980.0, 660.0])
                .with_min_inner_size([880.0, 600.0])
                .with_icon(icon::logo()),
            centered: true,
            ..Default::default()
        },
        Box::new(move |cc| {
            #[cfg(windows)]
            dark_title_bar(cc);
            theme::install(&cc.egui_ctx);
            Ok(Box::new(App::new(folders)))
        }),
    )
    .map_err(|error| anyhow::anyhow!("Could not open the PhotoXfer window: {error}"))
}

/// Release builds have no console, so startup errors need a dialog to be seen.
fn show_startup_error(message: &str) {
    eprintln!("{message}");
    #[cfg(windows)]
    {
        use windows::Win32::UI::WindowsAndMessaging::{MB_ICONERROR, MB_OK, MessageBoxW};
        use windows::core::HSTRING;
        // SAFETY: both strings outlive the call, and no owner window is needed.
        unsafe {
            MessageBoxW(
                None,
                &HSTRING::from(message),
                &HSTRING::from("PhotoXfer could not start"),
                MB_OK | MB_ICONERROR,
            );
        }
    }
}

fn main() {
    if let Err(error) = launch() {
        show_startup_error(&format!("{error:#}"));
        std::process::exit(1);
    }
}
