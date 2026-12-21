use std::collections::HashSet;
use std::fs;
use std::io::ErrorKind;
use std::path::Path;

use anyhow::Context;
use rusqlite::params;

use crate::{
    archive::relative_path,
    db::Db,
    hash,
    housekeeping::{KEEP, prune_snapshots},
    import::lock_library,
    renames,
};

/// A file the catalog records that is no longer in the library.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Deleted {
    pub hash: String,
    pub path: String,
}

#[derive(Debug, Default)]
pub struct ForgetReport {
    /// Library paths removed from the catalog.
    pub forgotten: Vec<String>,
    /// Archive copies removed because they match a forgotten file.
    pub archive_removed: Vec<String>,
    /// Archive copies kept because their contents differ from the forgotten file.
    pub archive_kept: Vec<String>,
    /// Archive copies that couldn't be removed this time, with the reason. The next [`forget`]
    /// with an archive tries them again.
    pub archive_failed: Vec<(String, String)>,
}

impl ForgetReport {
    pub fn is_empty(&self) -> bool {
        self.forgotten.is_empty()
            && self.archive_removed.is_empty()
            && self.archive_kept.is_empty()
            && self.archive_failed.is_empty()
    }
}

/// Read-only: recorded files that are gone from the library, leaving out renamed files.
pub fn deleted(library: &Path) -> anyhow::Result<Vec<Deleted>> {
    let library = fs::canonicalize(library)
        .with_context(|| format!("library {} not found", library.display()))?;
    let db_path = library.join("library.db");
    if !db_path.is_file() {
        return Ok(Vec::new());
    }
    let db = Db::open_read_only(&db_path)?;
    let renamed: HashSet<_> = renames::scan(&library, &db)?
        .into_iter()
        .map(|rename| rename.old)
        .collect();
    gone(&library, &db, &renamed)
}

/// Read-only: files you already forgot whose archive copy still has to be removed.
pub fn pending(library: &Path) -> anyhow::Result<Vec<Deleted>> {
    let db_path = library.join("library.db");
    if !db_path.is_file() {
        return Ok(Vec::new());
    }
    pending_in(&Db::open_read_only(&db_path)?)
}

fn pending_in(db: &Db) -> anyhow::Result<Vec<Deleted>> {
    if !db.has_pending_column()? {
        return Ok(Vec::new());
    }
    Ok(db
        .conn
        .prepare(
            "SELECT hash,library_path FROM forgotten WHERE archive_pending=1 ORDER BY library_path",
        )?
        .query_map([], |r| {
            Ok(Deleted {
                hash: r.get(0)?,
                path: r.get(1)?,
            })
        })?
        .collect::<rusqlite::Result<_>>()?)
}

fn gone(library: &Path, db: &Db, renamed: &HashSet<String>) -> anyhow::Result<Vec<Deleted>> {
    let mut found = Vec::new();
    for (hash, path) in db.recorded_files()? {
        if !renamed.contains(&path) && !library.join(&path).try_exists()? {
            found.push(Deleted { hash, path });
        }
    }
    found.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(found)
}

/// Remove the confirmed deleted files from the catalog, so imports don't copy them back, and
/// remove matching copies from `archive`, along with any an earlier call couldn't remove. An entry
/// whose file came back is kept. The catalog is snapshotted to `.catalog-backups` before entries
/// are removed. Library media is never touched.
pub fn forget(
    library: &Path,
    archive: Option<&Path>,
    confirmed: &[Deleted],
) -> anyhow::Result<ForgetReport> {
    let library = fs::canonicalize(library)?;
    let _lock = lock_library(&library)?;
    let db = Db::open_existing(&library)?;
    renames::reconcile(&library, &db)?;
    let still_gone: HashSet<_> = gone(&library, &db, &HashSet::new())?.into_iter().collect();
    let chosen: Vec<_> = confirmed
        .iter()
        .filter(|entry| still_gone.contains(*entry))
        .collect();
    let mut report = ForgetReport::default();
    if !chosen.is_empty() {
        remove_entries(&library, &db, &chosen, archive.is_some(), &mut report)?;
    }
    if let Some(archive) = archive {
        for entry in pending_in(&db)? {
            if let Err(error) = remove_archive_copy(&db, archive, &entry, &mut report) {
                report
                    .archive_failed
                    .push((entry.path, format!("{error:#}")));
            }
        }
    }
    Ok(report)
}

/// Take `chosen` out of the catalog. `archived` marks their archive copies for removal, so an
/// interrupted run can finish later.
fn remove_entries(
    library: &Path,
    db: &Db,
    chosen: &[&Deleted],
    archived: bool,
    report: &mut ForgetReport,
) -> anyhow::Result<()> {
    let snapshot = db.snapshot(&library.join(".catalog-backups"))?;
    let now = chrono::Local::now().to_rfc3339();
    let tx = db.conn.unchecked_transaction()?;
    for entry in chosen {
        tx.execute(
            "DELETE FROM sidecars WHERE sidecar_hash=?1 AND library_path=?2",
            params![entry.hash, entry.path],
        )?;
    }
    for entry in chosen {
        let is_asset: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM assets WHERE hash=?1 AND library_path=?2)",
            params![entry.hash, entry.path],
            |r| r.get(0),
        )?;
        if is_asset {
            tx.execute(
                "DELETE FROM live_pairs WHERE photo_hash=?1 OR mov_hash=?1",
                [&entry.hash],
            )?;
            // A sidecar whose file is still there stays recorded, as its own asset.
            tx.execute(
                "INSERT INTO assets(hash,kind,taken_at,date_basis,library_path,imported_at) \
                 SELECT s.sidecar_hash,'sidecar',a.taken_at,a.date_basis,s.library_path,?2 \
                 FROM sidecars s JOIN assets a ON a.hash=s.asset_hash WHERE s.asset_hash=?1",
                params![entry.hash, now],
            )?;
            tx.execute("DELETE FROM sidecars WHERE asset_hash=?1", [&entry.hash])?;
            tx.execute("DELETE FROM assets WHERE hash=?1", [&entry.hash])?;
        }
        tx.execute(
            "INSERT OR REPLACE INTO forgotten(hash,library_path,forgotten_at,archive_pending) \
             VALUES(?1,?2,?3,?4)",
            params![entry.hash, entry.path, now, archived],
        )?;
        report.forgotten.push(entry.path.clone());
    }
    tx.commit()?;
    prune_snapshots(&library.join(".catalog-backups"), KEEP, &snapshot)?;
    Ok(())
}

fn remove_archive_copy(
    db: &Db,
    archive: &Path,
    entry: &Deleted,
    report: &mut ForgetReport,
) -> anyhow::Result<()> {
    let target = archive.join(relative_path(&entry.path)?);
    match hash::hash_file(&target) {
        Ok(actual) if actual == entry.hash => {
            fs::remove_file(&target)?;
            report.archive_removed.push(entry.path.clone());
        }
        Ok(_) => report.archive_kept.push(entry.path.clone()),
        Err(error) if error.kind() == ErrorKind::NotFound => {}
        Err(error) => return Err(error.into()),
    }
    db.conn.execute(
        "UPDATE forgotten SET archive_pending=0 WHERE hash=?1",
        [&entry.hash],
    )?;
    Ok(())
}
