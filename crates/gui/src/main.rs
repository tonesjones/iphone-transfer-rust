#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod backup;
#[cfg(test)]
mod icon;
mod last_backup;
#[cfg(windows)]
mod picker;
mod theme;
mod view;

use anyhow::Context;
use backup::{Deletions, Event, Folders, RestoreEvent};
use clap::Parser;
use eframe::egui::{self, Color32};
use last_backup::LastBackup;
use photoxfer_core::{
    drive::DESTINATION_VARIABLE,
    forget::{Deleted, ForgetReport},
};
use std::{path::PathBuf, sync::mpsc};

const TITLE: &str = "PhotoKeep · iPhone photo backup for Windows";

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
    /// The last backup that passed, from this run or an earlier one.
    last_backup: Option<LastBackup>,
    /// Whether the list of newly saved files is open.
    show_saved: bool,
    /// The title bar color last sent to Windows.
    title_bar: Option<Color32>,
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
            last_backup: folders.last_backup(),
            show_saved: false,
            title_bar: None,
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

    /// What a step is doing while it runs.
    fn working(&self, step: usize) -> &'static str {
        match step {
            0 => "Saving from iCloud",
            1 => "Checking every file",
            _ if self.on_drive() => "Uploading and comparing",
            _ => "Copying and checking",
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
        self.show_saved = false;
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
                    self.last_backup = self.folders.last_backup();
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

    /// Photo Backups copies of files you chose to forget are the only thing a backup deletes.
    fn removed_copies(&self) -> bool {
        self.forgot
            .as_ref()
            .is_some_and(|report| !report.archive_removed.is_empty())
    }
}

/// Keeps a path to one line by dropping leading folders, since the end names the folder.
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
    fn ui(&mut self, root: &mut egui::Ui, frame: &mut eframe::Frame) {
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
        let headline = self.headline();
        if self.title_bar != Some(headline.band) {
            self.title_bar = Some(headline.band);
            #[cfg(windows)]
            color_title_bar(frame, headline.band);
            #[cfg(not(windows))]
            let _ = frame;
        }
        self.window(root, &headline);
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

#[cfg(windows)]
fn window_handle(
    window: &impl raw_window_handle::HasWindowHandle,
) -> Option<windows::Win32::Foundation::HWND> {
    match window.window_handle().ok()?.as_raw() {
        raw_window_handle::RawWindowHandle::Win32(handle) => {
            Some(windows::Win32::Foundation::HWND(handle.hwnd.get() as _))
        }
        _ => None,
    }
}

/// Makes the title bar part of the status band. Windows 10 ignores the colors and keeps a dark bar.
#[cfg(windows)]
fn color_title_bar(window: &impl raw_window_handle::HasWindowHandle, color: Color32) {
    use windows::Win32::Graphics::Dwm::{
        DWMWA_CAPTION_COLOR, DWMWA_TEXT_COLOR, DWMWA_USE_IMMERSIVE_DARK_MODE, DwmSetWindowAttribute,
    };
    let Some(window) = window_handle(window) else {
        return;
    };
    let [r, g, b, _] = color.to_array();
    for (attribute, value) in [
        // Dark mode makes the minimize, maximize, and close buttons white.
        (DWMWA_USE_IMMERSIVE_DARK_MODE, 1),
        (DWMWA_CAPTION_COLOR, u32::from_le_bytes([r, g, b, 0])),
        (DWMWA_TEXT_COLOR, 0x00FF_FFFF),
    ] {
        // SAFETY: the handle is this app's live window, and each attribute takes a 4-byte value
        // that outlives the call. A failure only leaves the default color.
        unsafe {
            let _ = DwmSetWindowAttribute(
                window,
                attribute,
                std::ptr::from_ref(&value).cast(),
                size_of_val(&value) as u32,
            );
        }
    }
}

/// Gives the window the icon embedded in the .exe. eframe would shrink one large picture instead,
/// which loses the simpler artwork that the .ico has for the title bar.
#[cfg(windows)]
fn set_icon(window: &impl raw_window_handle::HasWindowHandle) {
    use windows::{
        Win32::{
            Foundation::{LPARAM, WPARAM},
            System::LibraryLoader::GetModuleHandleW,
            UI::WindowsAndMessaging::{
                GetSystemMetrics, ICON_BIG, ICON_SMALL, IMAGE_ICON, LR_DEFAULTCOLOR, LoadImageW,
                SM_CXICON, SM_CXSMICON, SendMessageW, WM_SETICON,
            },
        },
        core::PCWSTR,
    };
    let Some(window) = window_handle(window) else {
        return;
    };
    for (kind, metric) in [(ICON_BIG, SM_CXICON), (ICON_SMALL, SM_CXSMICON)] {
        // SAFETY: resource 1 is the icon that build.rs embeds. The window uses the loaded icon
        // until the app exits, so nothing frees it. A failure only leaves the default icon.
        unsafe {
            let size = GetSystemMetrics(metric);
            let Ok(module) = GetModuleHandleW(None) else {
                return;
            };
            let resource = PCWSTR(std::ptr::without_provenance(1));
            if let Ok(icon) = LoadImageW(
                Some(module.into()),
                resource,
                IMAGE_ICON,
                size,
                size,
                LR_DEFAULTCOLOR,
            ) {
                SendMessageW(
                    window,
                    WM_SETICON,
                    Some(WPARAM(kind as usize)),
                    Some(LPARAM(icon.0 as isize)),
                );
            }
        }
    }
}

fn launch() -> anyhow::Result<()> {
    let folders = default_folders(Args::try_parse()?)?;
    eframe::run_native(
        TITLE,
        eframe::NativeOptions {
            viewport: egui::ViewportBuilder::default()
                .with_inner_size([980.0, 660.0])
                .with_min_inner_size([880.0, 600.0])
                // Empty, so eframe leaves the icon to `set_icon`.
                .with_icon(egui::IconData::default()),
            centered: true,
            ..Default::default()
        },
        Box::new(move |cc| {
            #[cfg(windows)]
            set_icon(cc);
            theme::install(&cc.egui_ctx);
            Ok(Box::new(App::new(folders)))
        }),
    )
    .map_err(|error| anyhow::anyhow!("Could not open the PhotoKeep window: {error}"))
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
                &HSTRING::from("PhotoKeep could not start"),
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
