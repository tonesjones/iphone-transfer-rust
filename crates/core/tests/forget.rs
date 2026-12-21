#[allow(dead_code)]
mod common;
use photoxfer_core::{
    archive::{archive, verify},
    check::check,
    db::Db,
    forget::{deleted, forget, pending},
    import::import_folder,
    reindex::reindex,
};
use std::fs;
use std::path::{Path, PathBuf};

struct Setup {
    _temp: tempfile::TempDir,
    inbox: PathBuf,
    library: PathBuf,
    archive: PathBuf,
}

fn setup(files: &[(&str, Vec<u8>)]) -> Setup {
    let temp = tempfile::tempdir().unwrap();
    let inbox = temp.path().join("inbox");
    let library = temp.path().join("library");
    let archive_dir = temp.path().join("archive");
    fs::create_dir(&inbox).unwrap();
    for (name, bytes) in files {
        fs::write(inbox.join(name), bytes).unwrap();
    }
    import_folder(&inbox, &library).unwrap();
    archive(&library, &archive_dir).unwrap();
    Setup {
        _temp: temp,
        inbox,
        library,
        archive: archive_dir,
    }
}

fn saved_path(library: &Path, source_name: &str) -> String {
    let db = Db::open_read_only(&library.join("library.db")).unwrap();
    db.find(source_name).unwrap()[0].1.clone()
}

fn two_photos() -> Setup {
    setup(&[
        ("IMG_1.JPG", common::jpeg_with_date()),
        ("IMG_2.PNG", common::jpeg_without_exif()),
    ])
}

#[test]
fn forgotten_file_stays_out_of_both_copies_and_checks_pass() {
    let s = two_photos();
    let gone = saved_path(&s.library, "img_2");
    let kept = saved_path(&s.library, "img_1");
    let kept_bytes = fs::read(s.library.join(&kept)).unwrap();
    fs::remove_file(s.library.join(&gone)).unwrap();

    let found = deleted(&s.library).unwrap();
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].path, gone);

    let report = forget(&s.library, Some(&s.archive), &found).unwrap();
    assert_eq!(report.forgotten, vec![gone.clone()]);
    assert_eq!(report.archive_removed, vec![gone.clone()]);
    assert!(!s.archive.join(&gone).exists());
    assert!(deleted(&s.library).unwrap().is_empty());

    // IMG_2 is still in the source folder: two imports leave it out, and check stays clean.
    for _ in 0..2 {
        let imported = import_folder(&s.inbox, &s.library).unwrap();
        assert_eq!((imported.copied, imported.forgotten), (0, 1));
    }
    assert!(!s.library.join(&gone).exists());
    let checked = check(&s.inbox, &s.library).unwrap();
    assert!(checked.is_clean(), "{checked:?}");
    assert_eq!((checked.safe.len(), checked.forgotten.len()), (1, 1));

    let second = archive(&s.library, &s.archive).unwrap();
    assert_eq!((second.verified, second.copied), (1, 0));
    verify(&s.archive, &second.manifest).unwrap();
    assert_eq!(fs::read(s.library.join(kept)).unwrap(), kept_bytes);
}

#[test]
fn file_that_came_back_before_forget_is_kept() {
    let s = two_photos();
    let path = saved_path(&s.library, "img_2");
    let bytes = fs::read(s.library.join(&path)).unwrap();
    fs::remove_file(s.library.join(&path)).unwrap();
    let found = deleted(&s.library).unwrap();
    fs::write(s.library.join(&path), &bytes).unwrap();

    let report = forget(&s.library, Some(&s.archive), &found).unwrap();
    assert!(report.forgotten.is_empty());
    assert!(s.archive.join(&path).is_file());
    assert!(check(&s.inbox, &s.library).unwrap().is_clean());
}

#[test]
fn renamed_file_is_not_listed_as_deleted() {
    let s = two_photos();
    let old = saved_path(&s.library, "img_2");
    fs::rename(
        s.library.join(&old),
        s.library.join(&old).with_file_name("Receipt.png"),
    )
    .unwrap();
    assert!(deleted(&s.library).unwrap().is_empty());
}

#[test]
fn mismatched_archive_copy_is_kept_and_reported() {
    let s = two_photos();
    let path = saved_path(&s.library, "img_2");
    fs::remove_file(s.library.join(&path)).unwrap();
    fs::write(s.archive.join(&path), b"something else").unwrap();
    let report = forget(&s.library, Some(&s.archive), &deleted(&s.library).unwrap()).unwrap();
    assert_eq!(report.forgotten, vec![path.clone()]);
    assert_eq!(report.archive_kept, vec![path.clone()]);
    assert_eq!(fs::read(s.archive.join(&path)).unwrap(), b"something else");
}

#[test]
fn forgetting_a_live_photo_keeps_its_video_and_sidecar() {
    let s = setup(&[
        ("IMG_7.HEIC", common::jpeg_with_date()),
        ("IMG_7.MOV", common::mov_with_creation_time(3_000_000_000)),
        ("IMG_7.AAE", b"<plist/>".to_vec()),
    ]);
    let db = Db::open_read_only(&s.library.join("library.db")).unwrap();
    let paths: Vec<_> = db.recorded_files().unwrap();
    drop(db);
    assert_eq!(paths.len(), 3);
    let photo = paths
        .iter()
        .find(|(_, p)| p.ends_with(".HEIC") || p.ends_with(".heic"))
        .unwrap()
        .1
        .clone();
    fs::remove_file(s.library.join(&photo)).unwrap();
    let report = forget(&s.library, Some(&s.archive), &deleted(&s.library).unwrap()).unwrap();
    assert_eq!(report.forgotten, vec![photo]);

    let db = Db::open_read_only(&s.library.join("library.db")).unwrap();
    assert_eq!(db.recorded_files().unwrap().len(), 2);
    let pairs: i64 = db
        .conn
        .query_row("SELECT count(*) FROM live_pairs", [], |r| r.get(0))
        .unwrap();
    assert_eq!(pairs, 0);
    drop(db);
    let checked = check(&s.inbox, &s.library).unwrap();
    assert!(checked.is_clean(), "{checked:?}");
    assert_eq!(checked.forgotten.len(), 1);
    verify(
        &s.archive,
        &archive(&s.library, &s.archive).unwrap().manifest,
    )
    .unwrap();
}

#[test]
fn reindex_of_a_restored_file_clears_forgotten() {
    let s = two_photos();
    let path = saved_path(&s.library, "img_2");
    let bytes = fs::read(s.library.join(&path)).unwrap();
    fs::remove_file(s.library.join(&path)).unwrap();
    forget(&s.library, None, &deleted(&s.library).unwrap()).unwrap();
    fs::write(s.library.join(&path), &bytes).unwrap();
    assert_eq!(reindex(&s.library).unwrap().adopted, vec![path]);
    let checked = check(&s.inbox, &s.library).unwrap();
    assert!(checked.is_clean(), "{checked:?}");
    assert_eq!((checked.safe.len(), checked.forgotten.len()), (2, 0));
}

#[test]
fn archive_copy_that_cannot_be_removed_is_retried() {
    let s = two_photos();
    let (first, second) = (
        saved_path(&s.library, "img_1"),
        saved_path(&s.library, "img_2"),
    );
    for path in [&first, &second] {
        fs::remove_file(s.library.join(path)).unwrap();
    }
    // A folder in the copy's place can't be read as a file, on any platform.
    let blocked = s.archive.join(&first);
    let bytes = fs::read(&blocked).unwrap();
    fs::remove_file(&blocked).unwrap();
    fs::create_dir(&blocked).unwrap();

    let report = forget(&s.library, Some(&s.archive), &deleted(&s.library).unwrap()).unwrap();
    assert_eq!(report.forgotten.len(), 2);
    assert_eq!(report.archive_removed, vec![second]);
    assert_eq!(report.archive_failed.len(), 1);
    assert_eq!(pending(&s.library).unwrap()[0].path, first);

    fs::remove_dir(&blocked).unwrap();
    fs::write(&blocked, bytes).unwrap();
    let report = forget(&s.library, Some(&s.archive), &[]).unwrap();
    assert_eq!(report.archive_removed, vec![first]);
    assert!(!blocked.exists());
    assert!(pending(&s.library).unwrap().is_empty());
}

#[test]
fn forgetting_without_an_archive_leaves_nothing_to_retry() {
    let s = two_photos();
    let path = saved_path(&s.library, "img_2");
    fs::remove_file(s.library.join(&path)).unwrap();
    forget(&s.library, None, &deleted(&s.library).unwrap()).unwrap();
    assert!(pending(&s.library).unwrap().is_empty());
    assert!(s.archive.join(path).is_file());
}
