//! Backs up the library to Google Drive through rclone.

use std::{
    ffi::OsString,
    fs,
    io::{BufRead, BufReader, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

use anyhow::{Context, bail};

use crate::{
    archive, hash,
    housekeeping::{KEEP, prune_recovery_sets},
    import::lock_library,
};

/// Names the rclone destination, such as `photoxfer:PhotoXfer`. When it is set, Drive takes the
/// place of the second copy in Photo Backups.
pub const DESTINATION_VARIABLE: &str = "PHOTOXFER_DRIVE";

#[derive(Debug)]
pub struct DriveReport {
    /// Files whose checksums on Drive match this computer, including the list and snapshot.
    pub files: usize,
    pub uploaded: usize,
    pub manifest: String,
}

/// Runs rclone. Tests replace it.
pub trait Rclone {
    /// Run with `args`, passing `input` on stdin and each log line to `line`. Returns whether
    /// rclone reported success.
    fn run(
        &self,
        args: &[OsString],
        input: &str,
        line: &mut dyn FnMut(&str),
    ) -> anyhow::Result<bool>;
}

/// Where the library keeps the recovery sets it uploads. Library scans skip dot folders.
pub fn recovery_sets(library: &Path) -> PathBuf {
    library.join(".google-drive")
}

/// Check the library, upload its files with a new recovery set, and compare Drive's checksums
/// with the local files. Never deletes or overwrites anything on Drive.
pub fn backup(
    library: &Path,
    destination: &str,
    rclone: &dyn Rclone,
    progress: &mut dyn FnMut(f32),
) -> anyhow::Result<DriveReport> {
    check_destination(destination)?;
    let shown = std::path::absolute(library)?;
    let library = fs::canonicalize(library)?;
    let _lock = lock_library(&library)?;
    let (db, records) = archive::checked_records(&library, &mut |done| progress(done * 0.15))?;
    let mut manifest = String::from(archive::MANIFEST_HEADER);
    let mut media = Vec::new();
    for (hash, relative) in &records {
        let size = fs::metadata(library.join(archive::relative_path(relative)?))?.len();
        manifest.push_str(&format!("{hash}\t{size}\t{relative}\n"));
        media.push(relative.clone());
    }

    let remote = Remote {
        rclone,
        destination,
    };
    // Media goes first, so a recovery file list on Drive never names a photo that isn't there.
    let mut uploaded = remote.copy(&shown, &media, &mut |done| progress(0.15 + 0.65 * done))?;
    progress(0.8);
    remote.check(&shown, &media)?;
    // Drive matching a file that another program changed during the upload would prove nothing.
    for (index, (expected, relative)) in records.iter().enumerate() {
        progress(0.85 + 0.1 * index as f32 / records.len() as f32);
        if hash::hash_file(&library.join(relative))? != *expected {
            bail!("library file changed during the upload: {relative}");
        }
    }

    let sets = recovery_sets(&library);
    let (snapshot, manifest) = archive::write_recovery_set(&db, &sets, manifest, records.len())?;
    let name = |path: &Path| path.file_name().unwrap_or_default().display().to_string();
    let set = [
        format!("catalog-backups/{}", name(&snapshot)),
        format!("manifests/{}", name(&manifest)),
    ];
    uploaded += remote.copy(&recovery_sets(&shown), &set, &mut |_| {})?;
    remote.check(&recovery_sets(&shown), &set)?;
    prune_recovery_sets(&sets, KEEP, &snapshot)?;
    progress(1.0);
    Ok(DriveReport {
        files: media.len() + set.len(),
        uploaded,
        manifest: name(&manifest),
    })
}

struct Remote<'a> {
    rclone: &'a dyn Rclone,
    destination: &'a str,
}

impl Remote<'_> {
    fn run(
        &self,
        verb: &str,
        source: &Path,
        files: &[String],
        options: &[&str],
        line: &mut dyn FnMut(&str),
    ) -> anyhow::Result<bool> {
        let mut args: Vec<OsString> = vec![verb.into(), source.into(), self.destination.into()];
        args.extend(["--files-from-raw", "-", "--ask-password=false"].map(OsString::from));
        args.extend(options.iter().map(OsString::from));
        self.rclone.run(&args, &(files.join("\n") + "\n"), line)
    }

    /// Upload the listed files and return how many were new.
    fn copy(
        &self,
        source: &Path,
        files: &[String],
        progress: &mut dyn FnMut(f32),
    ) -> anyhow::Result<usize> {
        if files.is_empty() {
            return Ok(0);
        }
        let options = [
            "--immutable",
            "--checksum",
            "-v",
            "--stats=1s",
            "--stats-one-line",
        ];
        let mut uploaded = 0;
        let mut problems = Vec::new();
        let mut shown = 0.0_f32;
        let copied = self.run("copy", source, files, &options, &mut |line| {
            if line.ends_with(": Copied (new)") {
                uploaded += 1;
            } else if let Some(done) = percent(line) {
                // rclone's total grows while it lists files, so its percentage can drop.
                shown = shown.max(done);
                progress(shown);
            }
            problems.extend(problem(line));
        })?;
        if !copied {
            bail!("Google Drive upload failed.\n{}", details(&problems));
        }
        Ok(uploaded)
    }

    /// Compare Drive's checksums with the listed local files.
    fn check(&self, source: &Path, files: &[String]) -> anyhow::Result<()> {
        if files.is_empty() {
            return Ok(());
        }
        let mut matching = 0;
        let mut unchecked = false;
        let mut problems = Vec::new();
        let same = self.run("check", source, files, &["--one-way"], &mut |line| {
            if let Some(count) = count_before(line, " matching files") {
                matching = count;
            }
            unchecked |= line.contains("hashes could not be checked");
            problems.extend(problem(line));
        })?;
        if !same {
            bail!(
                "Google Drive doesn't match this computer.\n{}",
                details(&problems)
            );
        }
        // rclone also succeeds when it skipped a listed file or had no checksum to compare.
        if unchecked || matching != files.len() {
            bail!(
                "Google Drive confirmed only {matching} of {} files.",
                files.len()
            );
        }
        Ok(())
    }
}

/// Without a remote name, rclone would copy to a local folder and report success.
fn check_destination(destination: &str) -> anyhow::Result<()> {
    let valid = destination.split_once(':').is_some_and(|(remote, path)| {
        remote.len() > 1
            && remote
                .chars()
                .all(|c| c.is_alphanumeric() || "_-. ".contains(c))
            && !remote.starts_with(['-', ' '])
            && !path.trim_matches('/').is_empty()
    });
    if !valid {
        bail!(
            "{destination:?} isn't a Google Drive destination. Use an rclone remote and a folder, \
             such as photoxfer:PhotoXfer."
        );
    }
    Ok(())
}

/// The fraction in a one-line stats entry, such as `16 MiB / 38 MiB, 42%, 15 MiB/s, ETA 1s`.
fn percent(line: &str) -> Option<f32> {
    if !line.contains(", ETA ") {
        return None;
    }
    let (before, _) = line.split_once("%, ")?;
    let done: f32 = before.rsplit(", ").next()?.trim().parse().ok()?;
    Some((done / 100.0).clamp(0.0, 1.0))
}

fn count_before(line: &str, label: &str) -> Option<usize> {
    let before = line.strip_suffix(label)?;
    before.rsplit(' ').next()?.parse().ok()
}

/// The message in an rclone error entry, without its timestamp.
fn problem(line: &str) -> Option<String> {
    ["ERROR :", "CRITICAL:"]
        .into_iter()
        .find_map(|level| line.split_once(level))
        .map(|(_, message)| message.trim().to_owned())
}

fn details(problems: &[String]) -> String {
    const SHOWN: usize = 20;
    if problems.is_empty() {
        return "rclone gave no reason.".into();
    }
    let mut text = problems
        .iter()
        .take(SHOWN)
        .cloned()
        .collect::<Vec<_>>()
        .join("\n");
    if problems.len() > SHOWN {
        text.push_str(&format!("\n…and {} more", problems.len() - SHOWN));
    }
    text
}

/// The installed rclone program.
pub struct InstalledRclone(PathBuf);

impl InstalledRclone {
    /// Prefer winget's link, because an app opened before the install doesn't have it on PATH.
    pub fn find() -> Self {
        let link = std::env::var_os("LOCALAPPDATA")
            .map(|local| PathBuf::from(local).join(r"Microsoft\WinGet\Links\rclone.exe"))
            .filter(|path| path.is_file());
        Self(link.unwrap_or_else(|| "rclone".into()))
    }
}

impl Rclone for InstalledRclone {
    fn run(
        &self,
        args: &[OsString],
        input: &str,
        line: &mut dyn FnMut(&str),
    ) -> anyhow::Result<bool> {
        let mut command = Command::new(&self.0);
        command
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::piped());
        // Keep a console window from opening over the desktop app.
        #[cfg(windows)]
        std::os::windows::process::CommandExt::creation_flags(&mut command, 0x0800_0000);
        let mut child = command.spawn().with_context(|| {
            format!(
                "Could not start rclone ({}). Install it, then try again",
                self.0.display()
            )
        })?;
        let mut stdin = child.stdin.take().context("rclone has no input")?;
        let stderr = child.stderr.take().context("rclone has no log output")?;
        std::thread::scope(|scope| -> std::io::Result<()> {
            // Write from another thread, so a long list and a long log can't block each other.
            // A failed write means rclone already stopped, and its log says why.
            scope.spawn(move || {
                let _ = stdin.write_all(input.as_bytes());
            });
            for entry in BufReader::new(stderr).split(b'\n') {
                line(String::from_utf8_lossy(&entry?).trim_end());
            }
            Ok(())
        })?;
        Ok(child.wait()?.success())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_rclone_log_lines() {
        let stats =
            "2026/12/24 16:27:12 INFO  :    15.996 MiB / 38.147 MiB, 42%, 15.996 MiB/s, ETA 1s";
        assert_eq!(percent(stats), Some(0.42));
        assert_eq!(
            percent("2026/12/24 16:27:14 INFO  :           0 B / 0 B, -, 0 B/s, ETA -"),
            None
        );
        assert_eq!(percent("INFO  : 50%, off.jpg: Copied (new)"), None);
        assert_eq!(
            count_before(
                "NOTICE: Google drive root 'x': 12 matching files",
                " matching files"
            ),
            Some(12)
        );
        assert_eq!(
            problem("2026/12/24 16:27:14 ERROR : a/s.txt: file not in Google drive").as_deref(),
            Some("a/s.txt: file not in Google drive")
        );
        assert_eq!(problem(stats), None);
    }

    #[test]
    fn destination_needs_a_remote_and_a_folder() {
        for good in ["photoxfer:PhotoXfer", "my-drive:Backups/Photos"] {
            assert!(check_destination(good).is_ok(), "{good}");
        }
        for bad in [
            "",
            "PhotoXfer",
            "photoxfer:",
            "photoxfer:/",
            r"C:\Photos",
            ":local:x",
            "--config:x",
        ] {
            assert!(check_destination(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn missing_rclone_is_named() {
        let missing = InstalledRclone("no-such-rclone-program".into());
        let error = missing.run(&[], "", &mut |_| {}).unwrap_err();
        assert!(format!("{error:#}").contains("Could not start rclone (no-such-rclone-program)"));
    }
}
