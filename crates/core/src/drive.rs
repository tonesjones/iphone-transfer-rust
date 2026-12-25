//! Uploads the archive's newest recovery set to Google Drive through rclone.

use std::{
    ffi::{OsStr, OsString},
    io::{BufRead, BufReader, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

use anyhow::{Context, bail};

use crate::archive;

/// Names the rclone destination, such as `photoxfer:PhotoXfer`. Unset means no Drive copy.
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

/// Upload the files in the newest manifest, then compare Drive's checksums with the local copies.
/// Never deletes or overwrites anything on Drive.
pub fn upload(
    archive: &Path,
    destination: &str,
    rclone: &dyn Rclone,
    progress: &mut dyn FnMut(f32),
) -> anyhow::Result<DriveReport> {
    check_destination(destination)?;
    let manifest = archive::latest_manifest(archive)
        .context("No recovery file list found. Run a backup first.")?;
    // Uploading a damaged local file would give Drive a matching checksum for the damage.
    archive::verify_with_progress(archive, &manifest, &mut |done| progress(done * 0.1))
        .context("The second copy on this computer failed its check, so nothing was uploaded")?;
    let name = manifest
        .file_name()
        .and_then(OsStr::to_str)
        .context("recovery file list has an unreadable name")?
        .to_owned();
    let mut list = String::new();
    let mut expected = 1;
    for line in archive::manifest_lines(&manifest)? {
        let relative = line
            .splitn(3, '\t')
            .nth(2)
            .context("invalid manifest record")?;
        list.push_str(relative);
        list.push('\n');
        expected += 1;
    }
    list.push_str(&format!("manifests/{name}\n"));

    let archive = std::path::absolute(archive)?;
    let command = |verb: &str, options: &[&str]| -> Vec<OsString> {
        let mut args = vec![verb.into(), archive.clone().into(), destination.into()];
        args.extend(["--files-from-raw", "-", "--ask-password=false"].map(OsString::from));
        args.extend(options.iter().map(OsString::from));
        args
    };

    let mut uploaded = 0;
    let mut problems = Vec::new();
    let options = [
        "--immutable",
        "--checksum",
        "-v",
        "--stats=1s",
        "--stats-one-line",
    ];
    let mut shown = 0.1_f32;
    let copied = rclone.run(&command("copy", &options), &list, &mut |line| {
        if line.ends_with(": Copied (new)") {
            uploaded += 1;
        } else if let Some(done) = percent(line) {
            // rclone's total grows while it is still listing files, so its percentage can drop.
            shown = shown.max(0.1 + 0.8 * done);
            progress(shown);
        }
        problems.extend(problem(line));
    })?;
    if !copied {
        bail!("Google Drive upload failed.\n{}", details(&problems));
    }
    progress(0.9);

    let mut matching = 0;
    let mut unchecked = false;
    problems.clear();
    let options = ["--one-way"];
    let same = rclone.run(&command("check", &options), &list, &mut |line| {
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
    if unchecked || matching != expected {
        bail!("Google Drive confirmed only {matching} of {expected} files.");
    }
    progress(1.0);
    Ok(DriveReport {
        files: matching,
        uploaded,
        manifest: name,
    })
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
