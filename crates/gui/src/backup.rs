use std::path::{Path, PathBuf};

use crate::last_backup::{self, LastBackup};
use anyhow::{Context, bail};
use photoxfer_core::{
    archive, check,
    drive::{self, InstalledRclone, Rclone},
    forget::{self, Deleted, ForgetReport},
    import,
};

#[derive(Clone)]
pub struct Folders {
    pub source: PathBuf,
    pub library: PathBuf,
    pub archive: PathBuf,
    /// An rclone destination, such as `photoxfer:PhotoXfer`. When set, Google Drive holds the
    /// second copy and `archive` isn't used.
    pub drive: Option<String>,
}

impl Folders {
    /// The second-copy folder, unless Google Drive holds the second copy.
    fn local_archive(&self) -> Option<&Path> {
        self.drive.is_none().then_some(self.archive.as_path())
    }

    /// Where the second copy is, as the last-backup record names it.
    fn second_copy(&self) -> String {
        match &self.drive {
            Some(destination) => destination.clone(),
            None => self.archive.display().to_string(),
        }
    }

    pub fn last_backup(&self) -> Option<LastBackup> {
        last_backup::load(&self.library, &self.second_copy())
    }

    /// The newest recovery file list in the second copy.
    pub fn recovery_manifest(&self) -> Option<PathBuf> {
        match self.local_archive() {
            Some(archive) => archive::latest_manifest(archive),
            None => archive::latest_manifest(&drive::recovery_sets(&self.library)),
        }
    }
}

pub enum Event {
    Started(usize),
    /// Library paths of files the save step copied, for spot checks.
    Saved(Vec<PathBuf>),
    /// Source files of a type the app doesn't save.
    Unsupported(Vec<PathBuf>),
    /// Step index, a one-line summary, and the file count shown on that step's folder.
    Completed(usize, String, u64),
    /// Fraction of the whole backup done, from 0.0 to 1.0. Never decreases.
    Progress(f32),
    Failed(String),
    /// Files gone from the saved library. The backup stopped before saving, so you can confirm.
    Deleted(Vec<Deleted>),
    Forgot(ForgetReport),
    Finished,
}

pub(crate) enum RestoreEvent {
    Progress(f32),
    Passed { files: usize, manifest: String },
    CloudPassed { files: usize, manifest: String },
    Failed(String),
}

pub(crate) fn run_cloud_test(
    archive: &Path,
    onedrive: Option<&Path>,
    mut report: impl FnMut(RestoreEvent),
) {
    #[cfg(windows)]
    let result = (|| -> anyhow::Result<photoxfer_core::cloud::CloudReport> {
        let seed = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)?
            .as_nanos() as u64;
        photoxfer_core::cloud::cloud_test(
            archive,
            onedrive,
            25,
            seed,
            &photoxfer_core::cloud::WindowsCloudFiles,
            &mut |done| report(RestoreEvent::Progress(done)),
        )
    })();
    #[cfg(not(windows))]
    let result: anyhow::Result<photoxfer_core::cloud::CloudReport> = {
        let _ = (archive, onedrive);
        Err(anyhow::anyhow!("The cloud test needs Windows."))
    };
    match result {
        Ok(result) => report(RestoreEvent::CloudPassed {
            files: result.files,
            manifest: result.manifest,
        }),
        Err(error) => report(RestoreEvent::Failed(format!("{error:#}"))),
    }
}

pub(crate) fn refuse_restore_folder(
    folder: &Path,
    folders: &Folders,
    onedrive: Option<&Path>,
) -> Option<String> {
    let folder = match std::fs::canonicalize(folder) {
        Ok(path) => path,
        Err(error) => return Some(format!("Could not open the downloaded folder: {error}")),
    };
    let blocked = [
        Some(folders.archive.as_path()),
        Some(folders.library.as_path()),
        onedrive,
    ];
    for root in blocked.into_iter().flatten() {
        match std::fs::canonicalize(root) {
            Ok(root) if folder.starts_with(&root) => {
                return Some(format!(
                    "{} is on this computer's OneDrive or backup folders, so it doesn't test the cloud copy. Download to a folder outside OneDrive, such as C:\\PhotoXfer-Restore.",
                    display(&folder)
                ));
            }
            Ok(_) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => {
                return Some(format!(
                    "Could not check the backup folder {}: {error}",
                    root.display()
                ));
            }
        }
    }
    None
}

/// Drops the `\\?\` prefix that `canonicalize` adds on Windows.
pub(crate) fn display(path: &Path) -> String {
    let text = path.display().to_string();
    text.strip_prefix(r"\\?\")
        .map(str::to_owned)
        .unwrap_or(text)
}

pub(crate) fn run_restore(folder: &Path, manifest: &Path, mut report: impl FnMut(RestoreEvent)) {
    match archive::verify_with_progress(folder, manifest, &mut |done| {
        report(RestoreEvent::Progress(done));
    }) {
        Ok(files) => report(RestoreEvent::Passed {
            files,
            manifest: manifest
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned(),
        }),
        Err(error) => report(RestoreEvent::Failed(format!("{error:#}"))),
    }
}

/// Each step's share of the progress bar. The archive step reads every file about twice as
/// often as the others (see `archive::archive_with_progress`).
const WEIGHTS: [f32; 3] = [0.25, 0.25, 0.5];

fn overall(step: usize, done: f32) -> Event {
    let before: f32 = WEIGHTS[..step].iter().sum();
    Event::Progress(before + WEIGHTS[step] * done.clamp(0.0, 1.0))
}

/// What a backup does with files gone from the saved library.
pub enum Deletions {
    /// Stop with [`Event::Deleted`] before the import can put any of them back.
    Ask,
    /// Forget these first, in the catalog and in Photo Backups if it holds the second copy.
    Forget(Vec<Deleted>),
    /// Back up as usual: the import restores those still in the source folder.
    PutBack,
}

pub fn run(folders: &Folders, deletions: Deletions, report: impl FnMut(Event)) {
    run_with(folders, deletions, &InstalledRclone::find(), report);
}

fn run_with(
    folders: &Folders,
    deletions: Deletions,
    rclone: &dyn Rclone,
    mut report: impl FnMut(Event),
) {
    let result = (|| -> anyhow::Result<bool> {
        match deletions {
            Deletions::Forget(confirmed) => report(Event::Forgot(forget::forget(
                &folders.library,
                folders.local_archive(),
                &confirmed,
            )?)),
            Deletions::Ask if folders.library.join("library.db").is_file() => {
                let found = forget::deleted(&folders.library)?;
                if !found.is_empty() {
                    report(Event::Deleted(found));
                    return Ok(false);
                }
                // Archive copies you already agreed to remove, left by an interrupted run.
                if let Some(archive) = folders.local_archive()
                    && !forget::pending(&folders.library)?.is_empty()
                {
                    let retried = forget::forget(&folders.library, Some(archive), &[])?;
                    if !retried.is_empty() {
                        report(Event::Forgot(retried));
                    }
                }
            }
            _ => {}
        }
        report(Event::Started(0));
        let saved =
            import::import_folder_with_progress(&folders.source, &folders.library, &mut |done| {
                report(overall(0, done))
            })?;
        if saved.failed != 0 || !saved.errors.is_empty() {
            bail!(
                "Could not save {} source files or folders.\n{}",
                saved.failed.max(saved.errors.len() as u64),
                saved.errors.join("\n")
            );
        }
        report(Event::Saved(saved.saved));
        report(Event::Unsupported(saved.unsupported));
        report(Event::Completed(
            0,
            format!(
                "{} newly saved · {} already saved{}",
                saved.copied,
                saved.skipped,
                removed_by_you(saved.forgotten as usize)
            ),
            saved.found,
        ));
        report(Event::Started(1));
        let checked = check::check_with_progress(&folders.source, &folders.library, &mut |done| {
            report(overall(1, done))
        })?;
        if !checked.is_clean() {
            let mut problems = checked.library_problems;
            problems.extend(checked.errors);
            problems.extend(
                checked
                    .missing
                    .iter()
                    .map(|p| format!("Not backed up: {}", p.display())),
            );
            problems.extend(
                checked
                    .untracked
                    .iter()
                    .map(|p| format!("Not in catalog: {}", p.display())),
            );
            if !checked.untracked.is_empty() {
                problems.push(format!(
                    "Repair the catalog in PowerShell: {}",
                    photoxfer_core::reindex::command(&folders.library)
                ));
            }
            bail!(
                "Your local backup needs attention.\n{}",
                problems.join("\n")
            );
        }
        report(Event::Completed(
            1,
            format!(
                "{} files verified · covers all {} source files{}",
                checked.verified_library_files,
                checked.safe.len(),
                removed_by_you(checked.forgotten.len())
            ),
            checked.verified_library_files as u64,
        ));
        // The backup already passed, so a record that can't be saved isn't a failure. The next start
        // shows the backup before this one.
        let remember = |second: usize| {
            let files = [
                saved.found,
                checked.verified_library_files as u64,
                second as u64,
            ];
            let _ = last_backup::save(&folders.library, &folders.second_copy(), files);
        };
        report(Event::Started(2));
        if let Some(destination) = &folders.drive {
            let copy = drive::backup(&folders.library, destination, rclone, &mut |done| {
                report(overall(2, done))
            })
            .context(
                "Your local backup passed its check, but the Google Drive copy didn't finish",
            )?;
            report(Event::Completed(
                2,
                format!(
                    "{} files match your local backup · {} newly uploaded",
                    copy.files, copy.uploaded
                ),
                copy.files as u64,
            ));
            remember(copy.files);
            return Ok(true);
        }
        let second =
            archive::archive_with_progress(&folders.library, &folders.archive, &mut |done| {
                report(overall(2, done))
            })?;
        report(Event::Completed(
            2,
            format!(
                "{} files verified · {} newly copied",
                second.verified, second.copied
            ),
            second.verified as u64,
        ));
        remember(second.verified);
        Ok(true)
    })();
    match result {
        Ok(true) => report(Event::Finished),
        Ok(false) => {}
        Err(error) => report(Event::Failed(format!("{error:#}"))),
    }
}

fn removed_by_you(count: usize) -> String {
    if count == 0 {
        String::new()
    } else {
        format!(" · {count} you removed")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folders(root: &std::path::Path) -> Folders {
        Folders {
            source: root.join("source"),
            library: root.join("library"),
            archive: root.join("archive"),
            drive: None,
        }
    }

    #[test]
    fn restore_folder_refusals() {
        let local = tempfile::tempdir().unwrap();
        let unrelated = tempfile::tempdir().unwrap();
        let mut f = folders(local.path());
        f.archive = local.path().join("backups").join("archive");
        let inside_archive = f.archive.join("download");
        let onedrive = local.path().join("OneDrive");
        let inside_onedrive = onedrive.join("download");
        for path in [&inside_archive, &f.library, &inside_onedrive] {
            std::fs::create_dir_all(path).unwrap();
        }
        for path in [&inside_archive, &f.library, &inside_onedrive] {
            assert!(refuse_restore_folder(path, &f, Some(&onedrive)).is_some());
        }
        assert!(refuse_restore_folder(unrelated.path(), &f, Some(&onedrive)).is_none());
    }

    fn copy_folder(from: &Path, to: &Path) {
        std::fs::create_dir_all(to).unwrap();
        for entry in std::fs::read_dir(from).unwrap() {
            let entry = entry.unwrap();
            let target = to.join(entry.file_name());
            if entry.file_type().unwrap().is_dir() {
                copy_folder(&entry.path(), &target);
            } else {
                std::fs::copy(entry.path(), target).unwrap();
            }
        }
    }

    #[test]
    fn restored_download_passes_then_names_missing_media() {
        let local = tempfile::tempdir().unwrap();
        let restored = tempfile::tempdir().unwrap();
        let f = folders(local.path());
        std::fs::create_dir(&f.source).unwrap();
        std::fs::write(f.source.join("IMG_1234.PNG"), b"photo fixture").unwrap();
        import::import_folder(&f.source, &f.library).unwrap();
        let archived = archive::archive(&f.library, &f.archive).unwrap();
        copy_folder(&f.archive, restored.path());
        let manifest = archive::latest_manifest(restored.path()).unwrap();
        let mut events = Vec::new();
        run_restore(restored.path(), &manifest, |event| events.push(event));
        assert!(
            matches!(events.last(), Some(RestoreEvent::Passed { files: 2, manifest: name }) if name == &archived.manifest.file_name().unwrap().to_string_lossy())
        );
        assert!(
            matches!(events.iter().rev().nth(1), Some(RestoreEvent::Progress(done)) if *done == 1.0)
        );
        let db = photoxfer_core::db::Db::open_read_only(&f.library.join("library.db")).unwrap();
        let (_, media) = db.recorded_files().unwrap().remove(0);
        drop(db);
        std::fs::remove_file(restored.path().join(&media)).unwrap();
        events.clear();
        run_restore(restored.path(), &manifest, |event| events.push(event));
        assert!(
            matches!(events.last(), Some(RestoreEvent::Failed(error)) if error.contains(&media))
        );
        assert!(
            !events
                .iter()
                .any(|event| matches!(event, RestoreEvent::Passed { .. }))
        );
    }

    #[test]
    fn repeats_and_restores_missing_library_copy() {
        let temp = tempfile::tempdir().unwrap();
        let f = folders(temp.path());
        std::fs::create_dir(&f.source).unwrap();
        std::fs::write(f.source.join("IMG_1234.PNG"), b"photo fixture").unwrap();
        for _ in 0..2 {
            let mut events = Vec::new();
            run(&f, Deletions::Ask, |event| events.push(event));
            assert!(matches!(events.last(), Some(Event::Finished)));
        }
        let db = photoxfer_core::db::Db::open_read_only(&f.library.join("library.db")).unwrap();
        let (_, path) = db.recorded_files().unwrap().remove(0);
        drop(db);
        std::fs::remove_file(f.library.join(&path)).unwrap();
        let mut events = Vec::new();
        run(&f, Deletions::Ask, |event| events.push(event));
        assert!(matches!(events.as_slice(), [Event::Deleted(found)] if found[0].path == path));
        assert!(!f.library.join(&path).exists());
        events.clear();
        run(&f, Deletions::PutBack, |event| events.push(event));
        assert!(matches!(events.last(), Some(Event::Finished)));
        assert_eq!(
            std::fs::read(f.library.join(path)).unwrap(),
            b"photo fixture"
        );
    }

    #[test]
    fn forgetting_a_deleted_file_finishes_and_clears_photo_backups() {
        let temp = tempfile::tempdir().unwrap();
        let f = folders(temp.path());
        std::fs::create_dir(&f.source).unwrap();
        std::fs::write(f.source.join("IMG_1234.PNG"), b"photo fixture").unwrap();
        run(&f, Deletions::Ask, |_| {});
        let db = photoxfer_core::db::Db::open_read_only(&f.library.join("library.db")).unwrap();
        let (_, path) = db.recorded_files().unwrap().remove(0);
        drop(db);
        assert!(f.archive.join(&path).is_file());
        std::fs::remove_file(f.library.join(&path)).unwrap();
        let mut found = Vec::new();
        run(&f, Deletions::Ask, |event| {
            if let Event::Deleted(list) = event {
                found = list;
            }
        });
        let mut events = Vec::new();
        run(&f, Deletions::Forget(found), |event| events.push(event));
        assert!(
            matches!(events.first(), Some(Event::Forgot(r)) if r.archive_removed == [path.clone()])
        );
        assert!(matches!(events.last(), Some(Event::Finished)));
        assert!(!events.iter().any(|event| matches!(event, Event::Failed(_))));
        assert!(!f.library.join(&path).exists());
        assert!(!f.archive.join(&path).exists());
    }

    #[test]
    fn locked_archive_copy_is_reported_then_removed_by_the_next_backup() {
        let temp = tempfile::tempdir().unwrap();
        let f = folders(temp.path());
        std::fs::create_dir(&f.source).unwrap();
        std::fs::write(f.source.join("IMG_1234.PNG"), b"photo fixture").unwrap();
        run(&f, Deletions::Ask, |_| {});
        let db = photoxfer_core::db::Db::open_read_only(&f.library.join("library.db")).unwrap();
        let (hash, path) = db.recorded_files().unwrap().remove(0);
        drop(db);
        std::fs::remove_file(f.library.join(&path)).unwrap();
        // A folder in the copy's place can't be read as a file, on any platform.
        let copy = f.archive.join(&path);
        std::fs::remove_file(&copy).unwrap();
        std::fs::create_dir(&copy).unwrap();
        let confirmed = vec![Deleted {
            hash,
            path: path.clone(),
        }];
        let mut events = Vec::new();
        run(&f, Deletions::Forget(confirmed), |event| events.push(event));
        assert!(matches!(events.first(), Some(Event::Forgot(r)) if r.archive_failed[0].0 == path));
        assert!(matches!(events.last(), Some(Event::Finished)));

        std::fs::remove_dir(&copy).unwrap();
        std::fs::write(&copy, b"photo fixture").unwrap();
        events.clear();
        run(&f, Deletions::Ask, |event| events.push(event));
        assert!(
            matches!(events.first(), Some(Event::Forgot(r)) if r.archive_removed == [path.clone()])
        );
        assert!(!copy.exists());
    }

    /// Confirms every listed file, or fails with a reason.
    struct FakeRclone(bool);

    impl Rclone for FakeRclone {
        fn run(
            &self,
            _: &[std::ffi::OsString],
            input: &str,
            line: &mut dyn FnMut(&str),
        ) -> anyhow::Result<bool> {
            line(&format!(
                "NOTICE: Google drive root 'x': {} matching files",
                input.lines().count()
            ));
            if !self.0 {
                line("ERROR : no connection");
            }
            Ok(self.0)
        }
    }

    #[test]
    fn google_drive_replaces_photo_backups() {
        let temp = tempfile::tempdir().unwrap();
        let mut f = folders(temp.path());
        f.drive = Some("photoxfer:PhotoXfer".into());
        std::fs::create_dir(&f.source).unwrap();
        std::fs::write(f.source.join("IMG_1234.PNG"), b"photo fixture").unwrap();
        let events = |works| {
            let mut events = Vec::new();
            run_with(&f, Deletions::Ask, &FakeRclone(works), |event| {
                events.push(event)
            });
            events
        };

        let good = events(true);
        assert!(matches!(good.last(), Some(Event::Finished)));
        // The photo, the catalog snapshot, and the recovery file list.
        assert!(
            good.iter()
                .any(|event| matches!(event, Event::Completed(2, _, 3)))
        );
        assert!(!f.archive.exists());
        assert!(f.recovery_manifest().is_some());
        assert_eq!(f.last_backup().unwrap().files, [1, 1, 3]);

        std::fs::write(f.source.join("IMG_1235.PNG"), b"second photo").unwrap();
        let bad = events(false);
        assert!(matches!(
            bad.last(),
            Some(Event::Failed(e)) if e.contains("local backup passed") && e.contains("no connection")
        ));
        assert!(
            bad.iter()
                .any(|event| matches!(event, Event::Completed(1, ..)))
        );
        // Still the backup that passed, not the one that failed.
        assert_eq!(f.last_backup().unwrap().files, [1, 1, 3]);
        f.drive = None;
        assert!(f.last_backup().is_none());
    }

    #[test]
    fn forgetting_with_google_drive_leaves_photo_backups_alone() {
        let temp = tempfile::tempdir().unwrap();
        let mut f = folders(temp.path());
        std::fs::create_dir(&f.source).unwrap();
        std::fs::write(f.source.join("IMG_1234.PNG"), b"photo fixture").unwrap();
        run(&f, Deletions::Ask, |_| {});
        let db = photoxfer_core::db::Db::open_read_only(&f.library.join("library.db")).unwrap();
        let (hash, path) = db.recorded_files().unwrap().remove(0);
        drop(db);
        std::fs::remove_file(f.library.join(&path)).unwrap();
        f.drive = Some("photoxfer:PhotoXfer".into());
        let confirmed = vec![Deleted {
            hash,
            path: path.clone(),
        }];
        let mut events = Vec::new();
        run_with(
            &f,
            Deletions::Forget(confirmed),
            &FakeRclone(true),
            |event| events.push(event),
        );
        assert!(matches!(events.last(), Some(Event::Finished)));
        assert!(f.archive.join(&path).is_file());
    }

    #[test]
    fn progress_rises_to_complete() {
        let temp = tempfile::tempdir().unwrap();
        let f = folders(temp.path());
        std::fs::create_dir(&f.source).unwrap();
        for name in ["IMG_0001.PNG", "IMG_0002.PNG", "IMG_0003.MOV"] {
            std::fs::write(f.source.join(name), name).unwrap();
        }
        let mut progress = Vec::new();
        run(&f, Deletions::Ask, |event| {
            if let Event::Progress(done) = event {
                progress.push(done);
            }
        });
        assert!(progress.len() > 9);
        assert!(progress.windows(2).all(|pair| pair[0] <= pair[1]));
        assert_eq!(progress.last(), Some(&1.0));
    }

    #[test]
    fn damaged_copy_stops_before_archive_and_never_reports_success() {
        let temp = tempfile::tempdir().unwrap();
        let f = folders(temp.path());
        std::fs::create_dir(&f.source).unwrap();
        std::fs::write(f.source.join("IMG_1234.PNG"), b"photo fixture").unwrap();
        run(&f, Deletions::Ask, |_| {});
        let db = photoxfer_core::db::Db::open_read_only(&f.library.join("library.db")).unwrap();
        let (_, path) = db.recorded_files().unwrap().remove(0);
        drop(db);
        std::fs::write(f.library.join(&path), b"damaged").unwrap();
        let mut events = Vec::new();
        run(&f, Deletions::Ask, |event| events.push(event));
        assert!(matches!(events.last(), Some(Event::Failed(_))));
        assert!(
            !events
                .iter()
                .any(|event| matches!(event, Event::Started(2) | Event::Finished))
        );
        assert_eq!(std::fs::read(f.library.join(path)).unwrap(), b"damaged");
    }
}
