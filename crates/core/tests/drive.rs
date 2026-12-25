#[allow(dead_code)]
mod common;
use photoxfer_core::{
    archive::{archive, latest_manifest, verify},
    check::check,
    db::Db,
    drive::{DriveReport, Rclone, backup, recovery_sets},
    import::import_folder,
};
use std::{
    cell::RefCell,
    ffi::OsString,
    fs,
    path::{Path, PathBuf},
};

/// Stands in for rclone and Google Drive, using a local folder and rclone's log lines.
struct FakeDrive {
    root: PathBuf,
    commands: RefCell<Vec<Vec<String>>>,
    fail_copy: bool,
    /// Pretend rclone skipped this many listed files without failing.
    skipped: usize,
    no_checksums: bool,
}

impl FakeDrive {
    fn new(root: PathBuf) -> Self {
        Self {
            root,
            commands: RefCell::default(),
            fail_copy: false,
            skipped: 0,
            no_checksums: false,
        }
    }
}

impl Rclone for FakeDrive {
    fn run(
        &self,
        args: &[OsString],
        input: &str,
        line: &mut dyn FnMut(&str),
    ) -> anyhow::Result<bool> {
        let args: Vec<_> = args
            .iter()
            .map(|arg| arg.to_string_lossy().into_owned())
            .collect();
        self.commands.borrow_mut().push(args.clone());
        let source = Path::new(&args[1]);
        assert_eq!(args[2], "photoxfer:PhotoXfer");
        let mut success = true;
        let mut matching = 0;
        for relative in input.lines() {
            let (from, to) = (source.join(relative), self.root.join(relative));
            if args[0] == "copy" {
                if self.fail_copy {
                    line("2026/12/24 16:00:00 ERROR : quota: storage is full");
                    return Ok(false);
                }
                if !to.exists() {
                    fs::create_dir_all(to.parent().unwrap())?;
                    fs::copy(&from, &to)?;
                    line(&format!(
                        "2026/12/24 16:00:00 INFO  : {relative}: Copied (new)"
                    ));
                    line("2026/12/24 16:00:00 INFO  : 1 MiB / 2 MiB, 50%, 1 MiB/s, ETA 1s");
                }
            } else if fs::read(&from)? == fs::read(&to)? {
                matching += 1;
            } else {
                line(&format!(
                    "2026/12/24 16:00:00 ERROR : {relative}: md5 differ"
                ));
                success = false;
            }
        }
        if args[0] == "check" {
            let matching = matching - self.skipped;
            line(&format!(
                "NOTICE: Google drive root 'PhotoXfer': {matching} matching files"
            ));
            if self.no_checksums {
                line("NOTICE: Google drive root 'PhotoXfer': 1 hashes could not be checked");
            }
        }
        Ok(success)
    }
}

struct Fixture {
    _temp: tempfile::TempDir,
    library: PathBuf,
    drive: FakeDrive,
}

fn fixture() -> Fixture {
    let temp = tempfile::tempdir().unwrap();
    let inbox = temp.path().join("inbox");
    let library = temp.path().join("library");
    fs::create_dir(&inbox).unwrap();
    fs::write(inbox.join("a.jpg"), common::jpeg_without_exif()).unwrap();
    fs::write(inbox.join("b.png"), b"second photo").unwrap();
    import_folder(&inbox, &library).unwrap();
    fs::write(library.join("notes.txt"), b"private").unwrap();
    Fixture {
        drive: FakeDrive::new(temp.path().join("drive")),
        library,
        _temp: temp,
    }
}

fn run(f: &Fixture) -> anyhow::Result<DriveReport> {
    backup(&f.library, "photoxfer:PhotoXfer", &f.drive, &mut |_| {})
}

fn a_photo(f: &Fixture) -> String {
    let db = Db::open_read_only(&f.library.join("library.db")).unwrap();
    db.recorded_files().unwrap().remove(0).1
}

#[test]
fn uploads_the_library_once_and_can_restore_it() {
    let f = fixture();
    let mut progress = Vec::new();
    let first = backup(&f.library, "photoxfer:PhotoXfer", &f.drive, &mut |done| {
        progress.push(done)
    })
    .unwrap();
    // Two photos, the catalog snapshot, and the recovery file list.
    assert_eq!((first.files, first.uploaded), (4, 4));
    assert!(progress.windows(2).all(|pair| pair[0] <= pair[1]));
    assert_eq!(progress.last(), Some(&1.0));
    for private in ["notes.txt", "library.db", ".google-drive"] {
        assert!(!f.drive.root.join(private).exists(), "{private}");
    }
    let manifest = latest_manifest(&f.drive.root).unwrap();
    assert!(manifest.ends_with(&first.manifest));
    assert_eq!(verify(&f.drive.root, &manifest).unwrap(), 3);

    let second = run(&f).unwrap();
    assert_eq!((second.files, second.uploaded), (4, 2));
    assert!(check(&f.library, &f.library).unwrap().is_clean());
}

#[test]
fn continues_a_copy_that_was_uploaded_from_photo_backups() {
    let f = fixture();
    archive(&f.library, &f.drive.root).unwrap();
    // Only the new recovery set is missing from Drive.
    assert_eq!(run(&f).unwrap().uploaded, 2);
}

#[test]
fn never_asks_rclone_to_delete_or_overwrite_and_sends_the_list_last() {
    let f = fixture();
    run(&f).unwrap();
    let commands = f.drive.commands.borrow();
    let verbs: Vec<_> = commands.iter().map(|args| args[0].as_str()).collect();
    assert_eq!(verbs, ["copy", "check", "copy", "check"]);
    for copy in commands.iter().filter(|args| args[0] == "copy") {
        assert!(copy.iter().any(|arg| arg == "--immutable"));
    }
    assert!(!commands[0][1].contains(".google-drive"));
    assert!(commands[2][1].ends_with(".google-drive"));
}

#[test]
fn failed_upload_gives_rclones_reason_and_sends_no_list() {
    let mut f = fixture();
    f.drive.fail_copy = true;
    let error = format!("{:#}", run(&f).unwrap_err());
    assert!(error.contains("upload failed"), "{error}");
    assert!(error.contains("storage is full"), "{error}");
    assert_eq!(f.drive.commands.borrow().len(), 1);
    assert_eq!(latest_manifest(&recovery_sets(&f.library)), None);
}

#[test]
fn changed_drive_copy_is_named() {
    let f = fixture();
    run(&f).unwrap();
    let photo = a_photo(&f);
    fs::write(f.drive.root.join(&photo), b"changed").unwrap();
    let error = format!("{:#}", run(&f).unwrap_err());
    assert!(error.contains("doesn't match"), "{error}");
    assert!(error.contains(&photo), "{error}");
}

#[test]
fn success_needs_every_file_confirmed_by_checksum() {
    let mut f = fixture();
    f.drive.skipped = 1;
    let error = run(&f).unwrap_err().to_string();
    assert!(error.contains("only 1 of 2"), "{error}");
    f.drive.skipped = 0;
    f.drive.no_checksums = true;
    assert!(run(&f).is_err());
}

#[test]
fn damaged_library_or_bad_destination_uploads_nothing() {
    let f = fixture();
    assert!(backup(&f.library, "PhotoXfer", &f.drive, &mut |_| {}).is_err());
    fs::write(f.library.join(a_photo(&f)), b"damaged").unwrap();
    assert!(run(&f).is_err());
    assert!(f.drive.commands.borrow().is_empty());
}

#[test]
fn keeps_the_newest_ten_recovery_sets_on_this_computer() {
    let f = fixture();
    for _ in 0..12 {
        run(&f).unwrap();
    }
    for folder in ["manifests", "catalog-backups"] {
        let local = recovery_sets(&f.library).join(folder);
        assert_eq!(fs::read_dir(local).unwrap().count(), 10);
        assert_eq!(fs::read_dir(f.drive.root.join(folder)).unwrap().count(), 12);
    }
}
