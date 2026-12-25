use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Component, Path, PathBuf};

use crate::{
    check,
    db::Db,
    hash,
    housekeeping::{KEEP, prune_recovery_sets},
    import::{copy_verified, lock_library},
};
use anyhow::{Context, bail};

#[derive(Debug)]
pub struct ArchiveReport {
    pub copied: usize,
    pub verified: usize,
    pub manifest: PathBuf,
}

pub(crate) const MANIFEST_HEADER: &str = "photoxfer-blake3-v1\n";

/// Return the newest archive manifest in `root`, if one exists.
pub fn latest_manifest(root: &Path) -> Option<PathBuf> {
    let manifests = root.join("manifests");
    fs::read_dir(manifests)
        .ok()?
        .filter_map(Result::ok)
        .filter_map(|entry| {
            let file_type = entry.file_type().ok()?;
            if !file_type.is_file() {
                return None;
            }
            let name = entry.file_name();
            let name = name.to_str()?;
            (name.starts_with("library-") && name.ends_with(".tsv")).then(|| entry.path())
        })
        .max_by(|a, b| a.file_name().cmp(&b.file_name()))
}

pub(crate) fn relative_path(text: &str) -> anyhow::Result<&Path> {
    let path = Path::new(text);
    if text.contains(['\t', '\n', '\r'])
        || path.as_os_str().is_empty()
        || path
            .components()
            .any(|c| !matches!(c, Component::Normal(_)))
    {
        bail!("invalid relative archive path: {text:?}");
    }
    Ok(path)
}

/// Ordinary independent copies; never mirror deletions or overwrite a conflict.
pub fn archive(library: &Path, destination: &Path) -> anyhow::Result<ArchiveReport> {
    archive_with_progress(library, destination, &mut |_| {})
}

/// [`archive`], calling `progress` with the fraction of work done. Weights follow how often each
/// phase reads every file: the library check twice, copying twice, and the final verify once.
pub fn archive_with_progress(
    library: &Path,
    destination: &Path,
    progress: &mut dyn FnMut(f32),
) -> anyhow::Result<ArchiveReport> {
    let library = fs::canonicalize(library)?;
    fs::create_dir_all(destination)?;
    let destination = fs::canonicalize(destination)?;
    if destination.starts_with(&library) || library.starts_with(&destination) {
        bail!("archive and working library must be separate, non-nested folders");
    }
    let _lock = lock_library(&library)?;
    let (db, records) = checked_records(&library, &mut |done| progress(done * 0.4))?;
    let mut copied = 0;
    let mut manifest = String::from(MANIFEST_HEADER);
    for (index, (expected, relative)) in records.iter().enumerate() {
        progress(0.4 + 0.4 * index as f32 / records.len() as f32);
        let path = relative_path(relative)?;
        let source = library.join(path);
        // Recheck against the catalog, including changes by programs outside photoxfer.
        if hash::hash_file(&source)? != *expected {
            bail!("library file changed during archive: {relative}");
        }
        let target = destination.join(path);
        if !target.try_exists()? {
            follow_rename(&db, &destination, &target, expected)?;
        }
        if target.try_exists()? {
            if hash::hash_file(&target)? != *expected {
                bail!(
                    "archive conflict preserved at {}; resolve it before retrying",
                    target.display()
                );
            }
        } else {
            copy_verified(&source, &target, expected)?;
            copied += 1;
        }
        let size = fs::metadata(&source)?.len();
        manifest.push_str(&format!("{expected}\t{size}\t{relative}\n"));
    }
    let (snapshot, manifest_path) = write_recovery_set(&db, &destination, manifest, records.len())?;
    verify_with_progress(&destination, &manifest_path, &mut |done| {
        progress(0.8 + 0.2 * done)
    })?;
    prune_recovery_sets(&destination, KEEP, &snapshot)?;
    Ok(ArchiveReport {
        copied,
        verified: records.len(),
        manifest: manifest_path,
    })
}

/// Record renames, check the whole library, and return its files as (hash, path), sorted by path.
/// `library` must be canonical, and the caller holds its lock.
pub(crate) fn checked_records(
    library: &Path,
    progress: &mut dyn FnMut(f32),
) -> anyhow::Result<(Db, Vec<(String, String)>)> {
    let db = Db::open_existing(library)?;
    crate::renames::reconcile(library, &db)?;
    drop(db);
    if !check::check_with_progress(library, library, progress)?.is_clean() {
        bail!(
            "library verification failed; run check and resolve its reported problems before archiving"
        );
    }
    let db = Db::open_read_only(&library.join("library.db"))?;
    let mut records = db.recorded_files()?;
    records.sort_by(|a, b| a.1.cmp(&b.1));
    Ok((db, records))
}

/// Save a catalog snapshot in `destination`, then finish `manifest`, which lists `files` media
/// files, and save it. Returns the snapshot and manifest paths.
pub(crate) fn write_recovery_set(
    db: &Db,
    destination: &Path,
    mut manifest: String,
    files: usize,
) -> anyhow::Result<(PathBuf, PathBuf)> {
    let snapshot = db.snapshot(&destination.join("catalog-backups"))?;
    let snapshot_db = Db::open_read_only(&snapshot)?;
    let integrity: String = snapshot_db
        .conn
        .query_row("PRAGMA integrity_check", [], |r| r.get(0))?;
    if integrity != "ok" {
        bail!("database snapshot failed integrity check: {integrity}");
    }
    drop(snapshot_db);
    let relative = snapshot
        .strip_prefix(destination)?
        .to_string_lossy()
        .replace('\\', "/");
    let snapshot_hash = hash::hash_file(&snapshot)?;
    manifest.push_str(&format!(
        "{snapshot_hash}\t{}\t{relative}\n",
        fs::metadata(&snapshot)?.len()
    ));
    manifest.push_str(&format!("complete\t{}\n", files + 1));
    let manifests = destination.join("manifests");
    fs::create_dir_all(&manifests)?;
    let manifest_path = manifests.join(format!(
        "{}.tsv",
        snapshot.file_stem().unwrap().to_string_lossy()
    ));
    let mut file = OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(&manifest_path)?;
    file.write_all(manifest.as_bytes())?;
    file.sync_all()?;
    Ok((snapshot, manifest_path))
}

/// Move the archive's own copy of a renamed library file to its new name. Only an exact
/// content match moves, and nothing is overwritten.
fn follow_rename(db: &Db, destination: &Path, target: &Path, expected: &str) -> anyhow::Result<()> {
    for old in db.rename_sources(expected)? {
        let Ok(old) = relative_path(&old) else {
            continue;
        };
        let old = destination.join(old);
        if old.is_file() && hash::hash_file(&old)? == expected {
            if let Some(parent) = target.parent() {
                fs::create_dir_all(parent)?;
            }
            fs::rename(&old, target)?;
            return Ok(());
        }
    }
    Ok(())
}

/// Verify a cloud-restored batch without writing to it. Manifest paths are relative to root.
pub fn verify(root: &Path, manifest: &Path) -> anyhow::Result<usize> {
    verify_with_progress(root, manifest, &mut |_| {})
}

/// Verify a manifest while reporting progress from zero to one.
pub fn verify_with_progress(
    root: &Path,
    manifest: &Path,
    progress: &mut dyn FnMut(f32),
) -> anyhow::Result<usize> {
    let root = fs::canonicalize(root)?;
    let records = manifest_lines(manifest)?;
    let mut count = 0;
    for line in &records {
        progress(count as f32 / records.len() as f32);
        let record = manifest_record(&root, line)?;
        if fs::metadata(&record.path)?.len() != record.size
            || hash::hash_file(&record.path)? != record.hash
        {
            bail!("archive verification failed: {}", record.relative);
        }
        count += 1;
    }
    if count == 0 {
        bail!("manifest contains no files");
    }
    progress(1.0);
    Ok(count)
}

pub(crate) struct ManifestRecord {
    pub hash: String,
    pub size: u64,
    pub relative: String,
    pub path: PathBuf,
}

pub(crate) fn manifest_lines(manifest: &Path) -> anyhow::Result<Vec<String>> {
    let text = fs::read_to_string(manifest)?;
    let mut lines = text.lines();
    if lines.next() != Some(MANIFEST_HEADER.trim_end()) {
        bail!("unsupported archive manifest");
    }
    let mut records: Vec<_> = lines.collect();
    let expected_count: usize = records
        .pop()
        .and_then(|line| line.strip_prefix("complete\t"))
        .context("manifest is incomplete: missing completion record")?
        .parse()?;
    if records.len() != expected_count {
        bail!("manifest is incomplete: file count differs");
    }
    Ok(records.into_iter().map(str::to_owned).collect())
}

pub(crate) fn manifest_record(root: &Path, line: &str) -> anyhow::Result<ManifestRecord> {
    let fields: Vec<_> = line.splitn(3, '\t').collect();
    if fields.len() != 3 {
        bail!("invalid manifest record");
    }
    let expected_size: u64 = fields[1].parse()?;
    let relative = relative_path(fields[2])?;
    let path = fs::canonicalize(root.join(relative))
        .with_context(|| format!("missing archive file: {}", fields[2]))?;
    if !path.starts_with(root) {
        bail!("archive path leaves restore folder");
    }
    Ok(ManifestRecord {
        hash: fields[0].into(),
        size: expected_size,
        relative: fields[2].into(),
        path,
    })
}
