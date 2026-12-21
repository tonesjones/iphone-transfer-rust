use std::fs::{self, File, OpenOptions};
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use crate::{
    db::{AssetRow, Db},
    hash,
    housekeeping::{KEEP, prune_snapshots, remove_partials, snapshots},
    layout,
    metadata::{self, MediaKind},
    pairing, reindex,
};
use anyhow::{Context, bail};

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct ImportReport {
    pub found: u64,
    pub copied: u64,
    pub skipped: u64,
    pub failed: u64,
    pub ignored: u64,
    /// The ignored files that aren't Windows' own, such as documents: these are not backed up.
    pub unsupported: Vec<PathBuf>,
    /// Source files you deleted from the library and chose to forget; never copied again.
    pub forgotten: u64,
    pub errors: Vec<String>,
    /// Library paths of the files this import copied, including restored missing copies.
    pub saved: Vec<PathBuf>,
}

fn failed(report: &mut ImportReport, path: &Path, error: impl std::fmt::Display) {
    report.failed += 1;
    report.errors.push(format!("{}: {error}", path.display()));
}

pub(crate) fn walk(
    dir: &Path,
    library: &Path,
    files: &mut Vec<PathBuf>,
    report: &mut ImportReport,
) {
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(error) => {
            failed(report, dir, error);
            return;
        }
    };
    for entry in entries {
        let entry = match entry {
            Ok(entry) => entry,
            Err(error) => {
                failed(report, dir, error);
                continue;
            }
        };
        let path = entry.path();
        if entry.file_name().to_string_lossy().starts_with('.') || path == library {
            continue;
        }
        match entry.file_type() {
            Ok(kind) if kind.is_dir() => walk(&path, library, files, report),
            Ok(kind) if kind.is_file() && metadata::kind_for(&path) == MediaKind::Other => {
                report.ignored += 1;
                if !metadata::is_system_file(&path) {
                    report.unsupported.push(path);
                }
            }
            Ok(kind) if kind.is_file() => files.push(path),
            Ok(_) => {} // Includes symlinks; never follow them.
            Err(error) => failed(report, &path, error),
        }
    }
}

/// Import every file under `inbox` (recursive) into `library` (db at library/library.db).
pub fn import_folder(inbox: &Path, library: &Path) -> anyhow::Result<ImportReport> {
    import_folder_with_progress(inbox, library, &mut |_| {})
}

/// [`import_folder`], calling `progress` with the fraction of found files handled so far.
pub fn import_folder_with_progress(
    inbox: &Path,
    library: &Path,
    progress: &mut dyn FnMut(f32),
) -> anyhow::Result<ImportReport> {
    fs::create_dir_all(library)?;
    let shown = library;
    let library = fs::canonicalize(library)?;
    let _lock = lock_library(&library)?;
    let db_path = library.join("library.db");
    if !db_path.try_exists()? && has_saved_files(&library)? {
        bail!(
            "the catalog library.db is missing from {}, which already holds saved files. \
             Nothing was copied. Rebuild the catalog, then back up again:\n{}",
            shown.display(),
            reindex::command(shown)
        );
    }
    let db = Db::open(&db_path)?;
    crate::renames::reconcile(&library, &db)?;
    let forgotten = db.forgotten_hashes()?;
    let id = db.begin_import(&inbox.display().to_string())?;
    let mut report = ImportReport::default();
    let mut files = Vec::new();
    match fs::canonicalize(inbox) {
        Ok(inbox) if inbox != library => walk(&inbox, &library, &mut files, &mut report),
        Ok(_) => {}
        Err(error) => failed(&mut report, inbox, error),
    }
    report.found = files.len() as u64;
    let mut handled = 0;
    for group in pairing::group_files(&files) {
        progress(handled as f32 / files.len() as f32);
        handled += 1 + group.live_mov.iter().count() + group.sidecar.iter().count();
        let taken = metadata::capture_time(&group.primary);
        let primary_hash = hash::hash_file(&group.primary);
        let stem = primary_hash
            .as_ref()
            .ok()
            .map(|h| layout::file_stem(taken, h));
        let mut photo = None;
        let mut mov = None;
        for (index, src) in std::iter::once(&group.primary)
            .chain(group.live_mov.iter())
            .chain(group.sidecar.iter())
            .enumerate()
        {
            let file_hash = if index == 0 {
                match &primary_hash {
                    Ok(h) => h.clone(),
                    Err(error) => {
                        failed(&mut report, src, error);
                        continue;
                    }
                }
            } else {
                match hash::hash_file(src) {
                    Ok(h) => h,
                    Err(error) => {
                        failed(&mut report, src, error);
                        continue;
                    }
                }
            };
            if forgotten.contains(&file_hash) {
                report.forgotten += 1;
                continue;
            }
            let kind = metadata::kind_for(src);
            let sidecar = kind == MediaKind::Sidecar;
            // A sidecar with no primary in the library is stored as its own asset, since
            // sidecars.asset_hash must reference an asset.
            if let Some(relative) = db.stored_path(&file_hash)? {
                let saved = library.join(relative);
                match hash::hash_file(&saved) {
                    Ok(actual) if actual == file_hash => report.skipped += 1,
                    Err(error) if error.kind() == ErrorKind::NotFound => {
                        if let Err(error) = copy_verified(src, &saved, &file_hash) {
                            failed(&mut report, src, format!("{error:#}"));
                            continue;
                        }
                        report.copied += 1;
                        report.saved.push(saved);
                    }
                    Ok(_) => {
                        failed(
                            &mut report,
                            src,
                            format!("saved copy is damaged; preserved at {}", saved.display()),
                        );
                        continue;
                    }
                    Err(error) => {
                        failed(&mut report, src, error);
                        continue;
                    }
                }
            } else {
                // Pair files share the primary's date and stem; without a primary hash they
                // fall back to their own.
                let file_taken = if stem.is_some() {
                    taken
                } else {
                    metadata::capture_time(src)
                };
                let own_stem = layout::file_stem(file_taken, &file_hash);
                let file_stem = stem.as_deref().unwrap_or(&own_stem);
                let ext = src
                    .extension()
                    .map(|e| e.to_string_lossy())
                    .unwrap_or_default();
                let dest =
                    layout::unique_path(&library, &layout::dest_dir(file_taken), file_stem, &ext);
                if let Err(error) = copy_verified(src, &dest, &file_hash) {
                    failed(&mut report, src, format!("{error:#}"));
                    continue;
                }
                let relative = dest
                    .strip_prefix(&library)?
                    .to_string_lossy()
                    .replace('\\', "/");
                let inserted = if let (true, Some(photo)) = (sidecar, photo.as_deref()) {
                    db.link_sidecar(photo, &file_hash, &relative)
                } else {
                    let kind = match kind {
                        MediaKind::Video => "video",
                        MediaKind::Sidecar => "sidecar",
                        MediaKind::Photo if index == 0 && group.live_mov.is_some() => "live",
                        _ => "photo",
                    };
                    db.insert_asset(&AssetRow {
                        hash: file_hash.clone(),
                        kind: kind.into(),
                        taken_at: file_taken.map(|t| t.format("%Y-%m-%dT%H:%M:%S").to_string()),
                        library_path: relative,
                    })
                };
                if let Err(error) = inserted {
                    fs::remove_file(&dest).with_context(|| {
                        format!(
                            "DB insert failed ({error}); removing {} also failed",
                            dest.display()
                        )
                    })?;
                    return Err(error.into());
                }
                report.copied += 1;
                report.saved.push(dest);
            }
            db.record_source(&file_hash, src)?;
            if !sidecar {
                if index == 0 && kind == MediaKind::Photo {
                    photo = Some(file_hash);
                } else if group.live_mov.as_ref() == Some(src) {
                    mov = Some(file_hash);
                }
            }
        }
        if let (Some(photo), Some(mov)) = (photo, mov) {
            db.link_live_pair(&photo, &mov)?;
        }
    }
    progress(1.0);
    db.finish_import(
        id,
        report.copied,
        report.skipped,
        report.failed,
        &report.errors.join("\n"),
    )?;
    if report.failed == 0 {
        let snapshot = db.snapshot(&library.join(".catalog-backups"))?;
        remove_partials(&library)?;
        prune_snapshots(&library.join(".catalog-backups"), KEEP, &snapshot)?;
    }
    Ok(report)
}

/// True when the library holds media or catalog snapshots, so a new catalog would be wrong.
fn has_saved_files(library: &Path) -> anyhow::Result<bool> {
    let mut files = Vec::new();
    walk(
        library,
        &library.join("library.db"),
        &mut files,
        &mut ImportReport::default(),
    );
    Ok(!files.is_empty() || !snapshots(&library.join(".catalog-backups"))?.is_empty())
}

struct TempGuard(PathBuf);

pub(crate) fn lock_library(library: &Path) -> anyhow::Result<File> {
    let file = OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(false)
        .open(library.join(".photoxfer.lock"))?;
    file.try_lock()
        .context("another import or archive is using this library")?;
    Ok(file)
}
impl Drop for TempGuard {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

/// Give the copy the source's file dates: undated photos have no other clue to when they were taken.
/// Best effort, since some drives can't store them and the contents matter more.
fn keep_times(source: &File, copy: &File) {
    let Ok(metadata) = source.metadata() else {
        return;
    };
    let mut times = fs::FileTimes::new();
    if let Ok(modified) = metadata.modified() {
        times = times.set_modified(modified);
    }
    #[cfg(windows)]
    if let Ok(created) = metadata.created() {
        times = std::os::windows::fs::FileTimesExt::set_created(times, created);
    }
    let _ = copy.set_times(times);
}

/// Stream, sync, and independently re-hash a same-directory temporary copy before publishing.
pub fn copy_verified(src: &Path, dest: &Path, expected_hash: &str) -> anyhow::Result<()> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let parent = dest
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    fs::create_dir_all(parent)?;
    let name = dest.file_name().context("destination has no file name")?;
    let (temp, mut output) = loop {
        let mut temp_name = std::ffi::OsString::from(".");
        temp_name.push(name);
        temp_name.push(format!(
            ".{}.{}.partial",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let path = parent.join(temp_name);
        match OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(file) => break (TempGuard(path), file),
            Err(error) if error.kind() == ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(error.into()),
        }
    };
    // Close both handles before the guard runs, including on errors (important on Windows).
    let copied = (|| -> std::io::Result<()> {
        let mut input = File::open(src)?;
        std::io::copy(&mut input, &mut output)?;
        keep_times(&input, &output);
        output.sync_all()
    })();
    drop(output);
    copied?;
    let actual = hash::hash_file(&temp.0)?;
    if actual != expected_hash {
        bail!("hash mismatch: expected {expected_hash}, copied {actual}");
    }
    match fs::hard_link(&temp.0, dest) {
        Ok(()) => {
            if let Err(error) = fs::remove_file(&temp.0) {
                fs::remove_file(dest)
                    .context("failed to roll back destination after temporary cleanup failed")?;
                return Err(error.into());
            }
        }
        Err(error) if error.kind() == ErrorKind::AlreadyExists => return Err(error.into()),
        Err(_) => {
            // Tiny check-to-rename race on filesystems without hard links: another writer
            // can create dest here; platforms whose rename overwrites may replace it.
            if dest.try_exists()? {
                bail!("destination already exists: {}", dest.display());
            }
            fs::rename(&temp.0, dest)?;
        }
    }
    Ok(())
}
