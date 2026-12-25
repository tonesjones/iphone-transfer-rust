//! Remembers the last backup that passed every check, so the app can show it at startup.

use std::path::{Path, PathBuf};

use chrono::{DateTime, Local, NaiveDate};

pub struct LastBackup {
    pub at: DateTime<Local>,
    /// Files in iCloud Photos, the local backup, and the second copy.
    pub files: [u64; 3],
}

/// Library scans skip names that start with a dot, so checks and uploads ignore this file.
fn path(library: &Path) -> PathBuf {
    library.join(".last-backup")
}

/// Record a backup that just passed. `second_copy` says where the second copy is.
pub fn save(library: &Path, second_copy: &str, files: [u64; 3]) -> std::io::Result<()> {
    let [source, saved, second] = files;
    std::fs::write(
        path(library),
        format!(
            "{}\n{source} {saved} {second}\n{second_copy}\n",
            Local::now().to_rfc3339()
        ),
    )
}

/// The recorded backup, unless its second copy was somewhere other than `second_copy`.
pub fn load(library: &Path, second_copy: &str) -> Option<LastBackup> {
    let text = std::fs::read_to_string(path(library)).ok()?;
    let mut lines = text.lines();
    let at = DateTime::parse_from_rfc3339(lines.next()?).ok()?;
    let counts: Vec<u64> = lines
        .next()?
        .split(' ')
        .map(|count| count.parse().ok())
        .collect::<Option<_>>()?;
    (lines.next()? == second_copy).then_some(LastBackup {
        at: at.with_timezone(&Local),
        files: counts.try_into().ok()?,
    })
}

/// The day as you'd say it: "today", "yesterday", "Tuesday", or "December 3".
pub fn day(date: NaiveDate, today: NaiveDate) -> String {
    match (today - date).num_days() {
        0 => "today".into(),
        1 => "yesterday".into(),
        2..=6 => date.format("%A").to_string(),
        7..=300 => date.format("%B %-d").to_string(),
        _ => date.format("%B %-d, %Y").to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn loads_only_what_was_saved_for_the_same_second_copy() {
        let temp = tempfile::tempdir().unwrap();
        assert!(load(temp.path(), "drive:Photos").is_none());
        save(temp.path(), "drive:Photos", [192, 193, 195]).unwrap();
        let last = load(temp.path(), "drive:Photos").unwrap();
        assert_eq!(last.files, [192, 193, 195]);
        assert!((Local::now() - last.at).num_seconds() < 60);
        assert!(load(temp.path(), "drive:Elsewhere").is_none());

        std::fs::write(path(temp.path()), "2026-12-24T10:00:00-08:00\n192 19").unwrap();
        assert!(load(temp.path(), "drive:Photos").is_none());
    }

    #[test]
    fn names_the_day() {
        let date = |text: &str| text.parse::<NaiveDate>().unwrap();
        let today = date("2026-12-24");
        for (day_of, expected) in [
            ("2026-12-24", "today"),
            ("2026-12-23", "yesterday"),
            ("2026-12-22", "Tuesday"),
            ("2026-12-17", "December 17"),
            ("2025-12-24", "December 24, 2025"),
            // A clock that was set back.
            ("2026-12-25", "December 25, 2026"),
        ] {
            assert_eq!(day(date(day_of), today), expected);
        }
    }
}
