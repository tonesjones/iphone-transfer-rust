# photoxfer plan

A Windows app in Rust that copies photos and videos off an iPhone 11 Pro over USB, skips anything
already imported, and files everything into a date-based library. The full design (connection
choice, data model, iPhone gotchas, risks) is in the
[plan doc](https://claude.ai/code/artifact/2dec4039-e092-4cc2-905f-a121e69d9655). This file tracks
progress against it.

Last updated: 2026-12-24.

## Decision 2026-10-10: import from iCloud, park USB

USB/WPD access is blocked on the phone side. The spike finds "Apple iPhone", but `Internal Storage`
stays empty, in File Explorer too, even after installing Apple Devices and tapping Trust (one run
got `GetValues(s10003)` → `0x80042008`). iCloud for Windows already mirrors the library to
`C:\Users\Owner\iCloudPhotos`, so the source is now that folder:

```powershell
photoxfer import --from C:\Users\Owner\iCloudPhotos --to "C:\Users\Owner\Pictures\iPhone Backup"
```

Done on 2026-10-10: all 110 iCloud files imported, a re-run copied 0, and a SHA-256 cross-check
found every source file in the library with nothing missing or extra. The iCloud folder is pinned
("Always keep on this device") so originals stay downloaded.

The library is outside OneDrive on purpose: syncing `library.db` mid-write risks corruption, and
OneDrive handles hard links poorly.

## Next checkpoint: needed now

Use `PhotoXfer Backup.lnk` for import, check, then archive. Keep the working library outside OneDrive; the separate archive is `C:\Users\Owner\OneDrive\Photo Backups`. A local archive result does not prove cloud upload.

- [ ] Phone completeness: user reports 33 videos, 5 selfies, 1 Live Photo, 14 screenshots, and no known edited photos. Total items remain unknown. Counts overlap. Verify both original components of the one Live Photo; use an original export if either is absent.
- [ ] Cloud recovery: confirm upload, then download every file listed in the latest manifest plus the manifest from OneDrive to a separate folder outside OneDrive. Run `photoxfer verify --from <restore> --manifest <manifest>`. Accept: every listed media file and catalog snapshot matches.
- [ ] Manual cleanup: selected items only, after phone completeness and cloud recovery checks. No app deletion, whole-library iCloud shutdown, or emptying Recently Deleted.

Phase 1 reliability and the second archive are needed now. Phase 2 recovery/dating and phase 3 GUI are nice later. No new packages: the existing SQLite backup feature is enabled.

Machine state: Rust 1.99 (MSVC) and the `x86_64-pc-windows-gnu` target (winget, 2026-10-08);
Apple Devices 1.1540 (winget, 2026-10-10). MinGW is not installed, so the GNU-target check covers
only `crates/wpd`.

## Phase 0: WPD spike

Code done in PR #1. **Parked:** the hardware run is blocked on the phone side (see the decision
above). Retry only once File Explorer shows `Internal Storage\DCIM`.

- [x] Enumerate portable devices and find "Apple iPhone".
  Accept: `wpd-spike` prints every device and picks the iPhone by friendly name or description.
- [x] List every file under `DCIM` with its size.
  Accept: prints `size<TAB>path` per file, then file count, folder count and total bytes.
- [x] Stream one file to disk.
  Accept: copies in chunks, never overwrites, exits 3 on a size mismatch.
- [ ] **Done when:** one HEIC copies off the phone, and its `Get-FileHash` matches a copy made
  through File Explorer (WINDOWS.md step 5).

## Phase 1: import CLI

- [x] `photoxfer import --from <folder> --to <library>` imports an inbox folder.
  Accept: recursive, skips symlinks, dot-files and a library nested in the inbox.
- [x] BLAKE3 hashing and the SQLite schema (assets, device_seen, live_pairs, sidecars, imports).
  Accept: `cargo test` covers schema, foreign keys and round trips.
- [x] Verify after copy.
  Accept: temp file, fsync, re-hash from disk, publish with `hard_link`; the DB row is written only
  after a match; a failed DB insert deletes the copy.
- [x] Live Photo pairing and AAE sidecars.
  Accept: HEIC, MOV and AAE share one stem and folder; `live_pairs` and `sidecars` rows exist.
- [x] A second run of the same inbox copies 0 files.
- [x] Non-media files (`desktop.ini` and similar) are ignored and counted, not copied.
- [x] Quiet output: one summary line; `nom_exif` logging is off and other logs go to stderr.
- [x] Real run on the iCloud folder (110 files, re-run copies 0, SHA-256 cross-check clean).
- [x] `photoxfer check --from <source> --to <library>`: read-only. Re-hashes every library file
  recorded in `library.db`, then confirms each source file has a verified copy. Reports missing
  source files, damaged or deleted library copies, and untracked library files; exits 1 if any.
  Real run 2026-10-10: 110 safely in library, 0 problems, 0.6 s.
- [x] Repeat imports verify saved bytes before skipping, restore missing copies, and report damaged copies without overwriting. Accept: missing/corrupt-copy regression tests pass.
- [x] `check` opens SQLite read-only without migrations and includes library scan errors. Accept: a read-only legacy catalog is unchanged; inaccessible scans produce errors.
- [x] Source names and paths are retained, including aliases for identical bytes. `photoxfer find <text> --to <library>` searches them. Accept: IMG_3353 is searchable after import.
- [x] Consistent SQLite snapshots before migration and after successful imports. Accept: recovered snapshots pass integrity checks and retain source-name aliases.
- [x] `photoxfer archive --from <library> --to <archive>` creates independent verified copies, a SQLite snapshot, and a manifest. `verify --from <restore> --manifest <manifest>` checks recovery. Accept: repeat copies zero media; conflicts are preserved; corruption fails; working-file edits do not affect archive bytes.
- [x] Shortcut runs import, check, archive, stops on failure and waits for Enter. Accept: success/failure scenarios and spaced paths work.
- [x] Real updated run: import IMG_3353.PNG and verify all current source files. Accept: no missing/damaged/unreadable files and existing media bytes unchanged; counts measured at runtime.

Parked with phase 0 (only needed if USB comes back):

- [ ] Import straight from the phone (`photoxfer import --to <library>` with no `--from`).
  Accept: streams each DCIM file through the same verify-after-copy path; never reads a whole
  file into memory.
- [ ] Skip-if-seen with `device_seen`.
  Accept: a file whose (device, object id, size) is already recorded is skipped without reading
  its bytes.
- [ ] Resume after a lock or unplug.
  Accept: a dropped connection fails the run cleanly with the "keep the iPhone unlocked" hint, and
  the next run continues from `device_seen`.
- [ ] Show the count found on the phone next to the count imported (iCloud-optimized storage
  warning).
- [ ] **Done when:** a second run on the same phone copies 0 files in seconds.

## Phase 2: organizer

- [x] EXIF/QuickTime date extraction with `_unsorted` as the fallback (pulled into phase 1).
- [x] File into `YYYY/<Month name>` (e.g. `2026/October`, changed from `YYYY/MM` on 2026-10-10) with `capture-time_shorthash` names (pulled into phase 1).
- [x] `photoxfer reindex` rebuilds the database from the library folder.
  Accept: deleting `library.db` and running reindex restores every asset row, and adopts library
  files the DB doesn't know about (see the crash gap below).
- [ ] Dedupe report across the whole library.
- [x] Date suggestions from original filenames, then source timestamps explicitly labeled as estimates; preview moves, manually date only what remains, and keep unknown dates unknown.
- [ ] **Done when:** known dates are organized, uncertainty is visible, and the file catalog rebuilds from disk. Source names and relationships absent from media require the SQLite snapshots.

## Phase 3: GUI and phase 4: Wi-Fi sync

### Next step: desktop backup window

Build a small Windows desktop app that uses the existing verified import, check, and archive functions. Sol owns design, integration, and final review; use tokenomics only for worthwhile bounded delegation. Keep the command-line tool and its shortcut available.

- Use a Rust desktop window with one GUI dependency, `eframe`/`egui`, using only the Windows renderer, fonts, and windowing features needed here. Review the added dependency tree before relying on it. No web server, login integration, or new backup engine.
- Show a prominent **Back Up Now** button, three progress steps, and separate counts for current source files, saved library files, and files in **Photo Backups**.
- Run the existing stages sequentially on a background thread so the window stays responsive. Disable repeat starts while a run is active; stop after any failed stage and show an actionable error with expandable technical details.
- Show green completion only when import, library verification, and local archive verification all succeed. Keep OneDrive cloud recovery and phone completeness as separate, unverified checks before deletion.
- Provide **Open saved library** and **Open Photo Backups** buttons, readable folder paths, and a separate **Before deleting photos** checklist. Do not add deletion actions.
- Use the current source/library/archive defaults and support launch-time path overrides for testing. Provide a separate desktop-app shortcut; retain the console shortcut for troubleshooting.
- Acceptance: a real run reports the correct source/library/archive counts; repeat starts are blocked during work; a missing or damaged file produces a failure rather than a green result; folder buttons open the configured locations; the window remains usable while backing up.
- Validate pipeline success/failure on disposable libraries, run the existing tests and compiler checks, and inspect the rendered Windows window. Build the release executable and create its shortcut after verification.

Wi-Fi sync remains deferred. Further gallery, tagging, scheduling, and cancellation features are nice later only if needed.

Desktop implementation checkpoint (2026-10-10):

- First version is implemented on `codex/desktop-backup-ui`, separate from the published main branch. The existing console shortcut remains available.
- Added `eframe` 0.36.2 with default features disabled; enabled fonts and the OpenGL renderer. Reviewed the Windows dependency tree: windowing, rendering, clipboard, and image/font support; no application login or cloud client. This is a substantial transitive dependency addition, so a dedicated dependency security review remains a follow-up before broader distribution.
- All 58 tests pass, including the desktop pipeline's repeat/missing-copy recovery and damaged-copy failure cases. Formatting and Clippy pass.
- Inspected the real Windows window and increased text and button sizes. A real button-triggered run verified 35 current source files, 111 saved files, and 111 archive files with zero new media copies. The button is disabled during work; green completion is scoped to local checks.
- Release executable and separate `PhotoXfer Desktop.lnk` are available in the repository folder. Phone completeness and cloud recovery are still unverified.
- Styling refinement: Windows Segoe UI and Semibold fonts with fallback, light background, consistent bordered progress cards, distinct success/error panels, and expandable folder paths. Inspected the rebuilt Windows window; no added dependencies or redistributed system fonts.
- Saved library renamed to `Pictures\iPhone Backup`; app and console defaults updated together. All 111 files verified before and after the rename, and the catalog hash was unchanged. The full console workflow verified 35 source files and both 111-file local copies with no new media copies.

PR 5 review fixes (2026-10-10), all on `codex/desktop-backup-ui`:

- R1 Startup failure is visible. Done when: a `run_native` or default-folder error shows a Windows message box in release builds; no new crates in Cargo.lock.
- R2 Folder-button errors are separate from backup errors. Done when: a folder error shows under the folders section and never replaces the green success panel or shows "Backup needs attention".
- R3 Worker crash marks the running step failed. Done when: `Event::Failed` and a disconnected channel both go through one function that turns every `Working` step into `Failed`.
- R4 A blocked close gives feedback. Done when: closing during a run shows "still running" text in the status area instead of doing nothing.
- R5 One set of default folders. Done when: backup.ps1 and the desktop app both derive defaults from `USERPROFILE` and `OneDrive`, and a missing `USERPROFILE` is an error, not a relative path.
- R6 Import failure always explains itself. Done when: the message includes the failed count.
- R7 `CheckReport::is_clean()` replaces the four-field check in cli, archive, gui, and tests.
- R8/R9 Styling cleanup. Done when: colors are named consts, the background is set once, each section is its own method, and `cargo fmt --check` covers the whole file (no line over 100 chars).
- R10 Dependency audit. Done when: `cargo audit` reports on Cargo.lock. Needs `cargo-audit` installed (RustSec project); waiting on your OK.
- All: `cargo test --workspace`, `cargo clippy --workspace`, `cargo fmt --check`, and a release build pass.
- Status (end of session): R1-R9 done in bfe7780. 58 tests, clippy, and fmt pass. A release build launched with `--bogus` showed the "PhotoXfer could not start" dialog. `cargo fmt` leaves no line over 100 characters. R2-R4 are verified by code reading, not by clicking through the window. Next: R10, and rebuild `target\release` after closing the running desktop app (the exe was locked).

Desktop redesign (2026-10-10, `claude/desktop-redesign`):

- [x] Folders always visible. Done when: at the default 980x660 size, all three folders show in a
  left sidebar with their path and last-run file count, and a click opens File Explorer. No
  expanding or scrolling needed.
- [x] Custom dark theme. Done when: dark title bar (DWM), gradient Back Up button with hover glow,
  a spinning ring while running, and green-check and red-retry states; step timeline beside it.
- [x] No new crates. `raw-window-handle` was already in Cargo.lock through eframe; it's now named
  directly to read the window handle. The `windows` crate gained the `Win32_Graphics_Dwm` feature.
- [x] Idle, running, success, and damaged-copy failure states inspected in the release build on
  throwaway folders (36 files). 58 tests, clippy, and fmt pass.
- [x] Animated backup scene replaces the round button. Done when: iCloud Photos, Saved library,
  and Photo Backups are three nodes; photos fly along the path of the step that copies (import,
  archive), a scan line sweeps the library during its check, and the button becomes a 0-100%
  bar fed by real progress.
- [x] Real progress from core. Done when: `import_folder_with_progress`, `check_with_progress`, and
  `archive_with_progress` report per-file fractions, the old functions are unchanged wrappers, and
  a test shows the overall value only rises and ends at 1.0. Step weights 25/25/50 follow how
  often each step reads every file.
- [ ] Real run from the desktop shortcut on the real folders (not done by Claude).

## Forget deleted files (2026-12-18, `claude/forget`)

You delete photos you don't want from `Pictures\iPhone Backup`, using the Windows Photos app or File Explorer. Today the backup treats every deletion as damage. If the source file is still in iCloud, the import quietly puts the photo back. If it isn't, the check stops with "The system cannot find the file specified". This happened on 2026-12-16 (3 files) and 2026-12-18 (8 files).

Decisions (2026-12-18): a deletion counts only after you confirm a list in the app, and forgetting also removes the Photo Backups copy.

- [x] F1 Catalog: `forget::deleted(library)` lists recorded files that are gone, leaving out renames. It is read-only. `forget::forget(library, archive, confirmed)` snapshots the catalog, then removes the confirmed entries that are still gone. It records their hashes in a new `forgotten` table, and drops their live-pair links. A surviving sidecar of a forgotten photo becomes its own asset. Accept: after forget, `check` is clean; an entry that reappeared before forget is kept; a rename is never listed as deleted.
- [x] F2 Import and check skip forgotten files: a source file whose hash is forgotten isn't copied back, and `check` counts it as forgotten instead of "not backed up". Reindex that adopts the file again clears it from `forgotten`. Accept: a forgotten file still in the source stays out of the library after two imports, and `check` stays clean.
- [x] F3 Photo Backups: forget removes the archive copy at the same path when its hash matches, and keeps any copy that doesn't match and reports it. Accept: the matching copy is gone, a mismatched copy is kept, and the next archive run verifies its new manifest. Older recovery lists still name the files, so restore from the newest list.
- [x] F4 Desktop app: the backup looks for deleted files before it imports. If it finds any, it stops without an error and lists them, with **Forget these N files** and **Cancel**. Forget runs F1 and F3, then the full backup. Accept: a backup run with a deleted file shows the list and never reports a failure; after Forget the run finishes and Photo Backups no longer has the file.
- [x] F5 Console: `photoxfer forget --to <library> --archive <archive>` lists deleted files; with `--yes` it forgets them. Accept: without `--yes` nothing changes.
- [x] F6 Real run: forget the 8 `_unsorted` files deleted on 2026-12-18. Accept: the desktop backup finishes, and the files are gone from both copies.

Status 2026-12-18: F1–F6 done. 124 tests pass. After the real run, `check` is clean (175 library files), `forget` reports no deleted files, the newest manifest (`library-20261218T175613.784221600Z.tsv`) verifies all 176 files, and the 8 files are gone from both copies. Open: 11 photos you deleted only from Photo Backups this morning were copied back by the archive run, because they are still in the library. To drop them, delete them from `Pictures\iPhone Backup` and confirm the list.

Not included: un-forget a file (restore it from the Recycle Bin, then run reindex), and moving archive copies to the Windows Recycle Bin (OneDrive's own recycle bin keeps them about 30 days).

## Review fixes (2026-12-21, `claude/review-fixes`)

From a full code review. Each bug was reproduced on throwaway folders before it was fixed.

- [x] V1 Capitalisation-only renames. `reindex` also records renames first, so it never calls a renamed file a duplicate of itself. Accept: after a rename that changes only letter case, `check` is clean and lists the rename; `reindex` reports no duplicates after either kind of rename.
- [x] V2 File types. GIF, WebP, TIFF, BMP, AVIF and 3GP are saved like other media. Anything else in the source, except `desktop.ini` and `Thumbs.db`, is listed as not backed up in the console and the desktop app. It is a warning, not a failure. Accept: a GIF is copied and archived; a `.txt` is listed by `import` and `check`, and `check` stays clean.
- [x] V3 Forget finishes the job. An archive copy that can't be removed is reported and stays marked in the catalog, the other copies are still removed, and the next backup or `forget --archive <archive> --yes` tries again. The app says "Nothing was deleted" only when that is true, and the confirmation lists every file. Accept: with one copy locked, the others go; after unlocking, a retry removes it.
- [x] V4 Missing catalog. `import` refuses a library that holds media or snapshots but no `library.db`, and prints the `reindex` command. `archive` and `forget` no longer create an empty catalog. Accept: no `-1` copies appear, no `library.db` is created, and `import` works after `reindex`.
- [x] V5 File dates. Copies keep the source's modified and created times, and `dates` falls back to the saved copy's times when the source is gone. Times close to the import are ignored, because copies made before this fix carry the import time. Accept: a 2020 file still gets a 2020 suggestion after its source is deleted.
- [x] V6 `rusqlite` 0.41 for RUSTSEC-2026-0459. Accept: `cargo audit` reports no vulnerabilities.

Status 2026-12-21: V1-V6 done. 132 tests pass, clippy and fmt are clean, and `cargo audit` reports no vulnerabilities. The confirmation list, a locked copy, its retry, and the unsupported-file warning were checked in the desktop window on throwaway folders. The new build's `check` is clean on the real library (175 files), and a copy of the real catalog upgraded without problems. Next: after the merge, rebuild `target\release` with the desktop app closed, then run one real backup.

Nice later, not in this branch: the console shortcut puts back deleted photos that are still in iCloud without asking; leftover `.partial` files in Photo Backups are never cleaned; `chrono` is unmaintained (RUSTSEC-2026-0543, no known vulnerability).

## Google Drive copy (2026-12-24, `claude/google-drive`)

An optional third copy, uploaded by rclone straight to Google Drive after the local archive passes.
OneDrive stays as it is. rclone was chosen over our own Google API code because it already handles
sign-in, retries, large files, and checksums. No new crates.

- [x] D1 rclone 1.76.1 installed with winget. Accept: the SHA-256 of the installer matches the
  GitHub release, and `rclone version` prints v1.76.1.
- [x] D2 Google sign-in with your own client ID, the `drive.file` scope, and a published (not
  Testing) app, saved as the rclone remote `photoxfer`. Accept: `rclone lsd photoxfer:` works, and
  the client secret and token are never in the repo or in chat.
- [x] D3 Throwaway trial before any app code. Accept: files upload to a test folder on Drive,
  `rclone check` passes, a fresh download matches byte for byte, and a changed file is reported.
- [x] D4 Upload step in core and the CLI: `photoxfer drive --archive <dir> --remote <remote:path>`.
  It uploads the files in the newest manifest, the manifest, and its catalog snapshot, then compares
  Google's checksums with the local copies. It never deletes or overwrites anything on Drive.
  Accept: a missing rclone, a failed upload, and a checksum mismatch each fail with a clear message;
  a second run uploads nothing new.
- [x] D5 The desktop app and `backup.ps1` run the upload after the archive step when a Google Drive
  destination is set. Accept: with none set, a backup behaves exactly as before; a Drive failure
  says that both local copies are fine; the window stays responsive.
- [x] D6 README covers setup, and says that forgetting or renaming a photo leaves the old copy on
  Drive.

Status 2026-12-24: D1-D6 done. 142 tests pass, and clippy and fmt are clean. The throwaway trial ran
against the real Google Drive with `backup.ps1` and the desktop window: a first backup, a repeat, an
unknown remote, and no destination all behaved as planned, and a fresh download from Drive passed
`verify`. The upload reads its destination from `PHOTOXFER_DRIVE`, so it stays off until you set it.

First real run 2026-12-24: the desktop app uploaded the real library, and `rclone check` matched all
186 files (1.38 GB). A full download from Drive to an empty folder then passed `verify`: all 185
files in the recovery file list matched, including the catalog snapshot.

### Drive replaces OneDrive (`claude/drive-replaces-onedrive`)

With Drive proven, three copies of the same files are more than needed. When `PHOTOXFER_DRIVE` is
set, the second copy goes from the library straight to Drive and `Photo Backups` isn't used. OneDrive
stays the default for anyone who hasn't set up Drive.

- [x] D7 `photoxfer drive --from <library>` checks the library, uploads it, and rechecks it. It then
  uploads a new recovery set, which it keeps in the library's `.google-drive` folder (newest 10).
  Accept: photos already uploaded from `Photo Backups` are not sent again; the recovery file list is
  uploaded only after every photo matches; a damaged library uploads nothing; a download passes
  `verify`.
- [x] D8 The desktop app and `backup.ps1` show Google Drive as the second copy. Accept: `Photo
  Backups` is not created, changed, or deleted; a failed upload fails the backup and says that the
  saved library passed; with no destination set, OneDrive backups work as before.

Done 2026-12-24: the first real backup with this build matched on Drive (184 media files, the catalog
snapshot, and the recovery file list). Every photo in the old `Photo Backups` folder was also in the
library, so the folder went to the Recycle Bin. The desktop app now calls the library **Local
Backup** (PR #21).

Next: compare the backup with the phone (see the checkpoint at the top).

Nice later: remove forgotten photos from Drive, and prune old recovery sets there.

## PhotoKeep redesign (2026-12-24, `claude/photokeep`)

The desktop app gets a new name, PhotoKeep, a new icon, and a layout that puts the backup status first. Tony chose all three from mockups.

- [x] K1 Status first. Accept: a color band answers "am I backed up?" when the app is ready, running, finished, and failed. "Your photos are backed up" appears only when Google Drive matches and no iCloud file was left out. Nothing is cut off at 980x660.
- [x] K2 Last backup at startup. Accept: the app records a backup only after every check passes, stores the record in the library, and ignores it after the second copy moves. A failed run keeps the earlier record.
- [x] K3 Three layers icon. Accept: the window, taskbar, and .exe show it, and sizes up to 24 pixels use simpler artwork.
- [x] K4 New name. Accept: the window, shortcuts, messages, and README say PhotoKeep. The .exe names, the `PHOTOXFER_DRIVE` setting, the rclone remote, and the Google Drive folder don't change.
- [x] K5 The deleted-files, unsupported-files, restore-check, and OneDrive screens still work. Accept: each one inspected in the release build on throwaway folders.

Done 2026-12-24: 149 tests pass, and clippy and fmt are clean. Every screen was inspected in the release build on throwaway folders, at 980x660 and 880x600. Uploads ran through the real rclone into a local folder, not Google Drive. The light theme was inspected in a debug build, because Windows is set to dark. **Test the cloud copy** was not run, because it needs files that OneDrive has uploaded.

Next: run one real backup in PhotoKeep. It writes the first last-backup record, so the app shows "Ready when you are" until then.

Nice later: record backups from the console shortcut too, and rename the app in Google's sign-in settings and `PRIVACY.md` together.

## Improvements (2026-10-13)

Picked from a review of open gaps. One branch and PR each. Code is delegated through
`/codex-delegate` (Luna for bounded work, Sol for anything that deletes, moves, or uses `unsafe`);
Claude reviews every diff, runs the tests, and owns this file and the README. No new crates
(I6 adds the workspace's existing `windows` crate to core for Windows builds).

- [x] I1 Restore check in the app (`claude/restore-check`). Card 2 gets **Check a downloaded
  folder…**: a Windows folder picker, then `verify` against the newest `manifests/*.tsv` in that
  folder, on a worker thread. Accept: a copied archive passes; a deleted or corrupted file fails
  and is named; the archive, library, or any OneDrive folder is refused; backup and restore check
  never run at once; the window stays responsive.
  Done 2026-10-13: you confirmed in the window that a good copy passes and a damaged one fails
  and names the file. The archive was refused too, but by accident: the picker returned `archive`
  after the path was pasted, so the message now names the refused folder.
- [x] I2 Retention and `.partial` cleanup (`claude/housekeeping`, PR #9). Real run 2026-10-14: 16 archive snapshots became 10. Keep the newest 10 library
  snapshots and the newest 10 archive recovery sets (snapshot and manifest deleted together).
  Remove leftover `.partial` temp files under the library lock. Accept: 12 snapshots become 10;
  unpaired files, media, `library.db`, and other dot-files survive; a failed run prunes nothing.
- [x] I3 `photoxfer reindex --to <library>` (`claude/reindex`, PR #11). Real run 2026-10-14: 0 files added. Restores a missing `library.db`
  from the newest snapshot that passes `integrity_check`, then adopts unrecorded library files and
  reports duplicates without touching them. Accept: deleting `library.db` and reindexing restores
  every asset and `find` name; a planted file is adopted and `check` is clean; a planted duplicate
  is reported and unchanged; a second run changes nothing.
- [x] I4 Dates for undated files (`claude/undated`, PR #12). Applied moves are also recorded as renames, so the archive follows them. `photoxfer dates` writes a preview TSV with
  source timestamps as labelled estimates; `--apply` moves only rows you filled in, to
  `YYYY/<Month>/YYYY-MM-DD_estimated_<short6>.ext`, recording `date_basis`. Accept: preview
  writes nothing; 2 of 3 filled rows move exactly 2; `check` is clean and hashes are unchanged.
- [x] I5 = R10 dependency audit. `cargo-audit` 0.22.2 installed 2026-10-14. `cargo audit` on `Cargo.lock` (337 crates) reports no vulnerabilities. Rerun it after any dependency change.
- [x] I6 Automatic cloud test (`claude/cloud-test`, PR #13). Real run 2026-10-14: 26 files passed and all 133 archive files kept their attributes. Card 2 gets **Test the cloud copy**, and the
  CLI gets `photoxfer cloud-test --archive <dir> [--sample N]`. It samples N files (default 25)
  from the newest manifest, always including the catalog snapshot, and makes them online-only. It
  waits until Windows reports their local bytes gone, then reads them back, which downloads them
  from OneDrive, and compares size and BLAKE3. Afterwards it restores each file's original pin
  state. It never deletes, moves, or writes file contents. Accept: a file that doesn't go
  online-only within the timeout fails and is named as not uploaded yet; a changed file fails and
  is named; pin states match before and after; an archive outside OneDrive is refused; it never
  runs alongside a backup or the downloaded-folder check. Unit tests cover sampling, and the
  eviction and pin calls sit behind a small interface that the tests replace.
  Trial 2026-10-13 on one real archive file (`2017/August/2017-08-10_222227_8a4ff5.jpeg`):
  `attrib +U` evicted it in 1 s (0 bytes on disk, recall-on-access set). `verify` downloaded it
  in 0.6 s, the hash matched, and the file returned to its original unpinned state on its own.
  The manual downloaded-folder check stays as the deeper test.
- [x] I7 Renamed library files (`claude/rename-follow`, PR #10). Real run 2026-10-14: the renamed `Sofi Crypto Receipt.png` was recognised, and the archive moved its copy. Renaming a file in the library (for
  example `2026-10-07_235230_e2360c.png` to `Sofi Crypto Receipt.png`) is recognised by its
  BLAKE3 hash instead of being reported as damage. `import` and `archive` record the new path in
  the catalog and keep both names searchable with `find`; `archive` moves its own copy to the new
  name when the hash matches. `check` stays read-only and reports the rename without failing.
  Accept: after a rename, `check` is clean and lists the rename; `import` updates the catalog and
  `find` finds the new name; `archive` leaves one copy under the new name (no second copy) and
  `verify` passes on the new manifest; a missing file with no matching unrecorded file is still
  damage; an unrecorded copy of a file whose original still exists is still reported untracked;
  media bytes never change.

### Status at end of session (2026-10-14)

I1 to I7 are done and merged (PRs #8 to #13). Tests, clippy, and fmt pass, and `cargo audit` is clean. The working library has 113 files, `check` is clean, and `Photo Backups` holds 10 recovery sets.

Two files needed repair on 2026-10-14. You renamed `2026-10-11_174424_493c8c.png` to `Sofi Crypto Receipt.png`, and the next import restored the original name as a duplicate. `2026-10-07_235230_e2360c.png` was also missing from the library. I restored `e2360c` from the archive after checking its hash, and moved the duplicate to the session scratchpad. I7 now recognises renames, so the duplicate does not repeat.

Next, in order:

1. Phone completeness (see the checkpoint at the top). Only you can do this one.
2. A full downloaded-folder check. Download the latest manifest and every file it lists to a folder outside OneDrive, then select **Check a downloaded folder…**. The automatic cloud test samples 25 files, so this is the deeper test.
3. Manual cleanup of selected photos, only after steps 1 and 2 pass.
4. Remove the old worktrees (`../wt-codex-*`) with `git worktree remove`, and delete the old `codex/*` branches.

Needed later, only if the need appears:

- A command to forget a library file that you deleted on purpose. Being built: see "Forget deleted files (2026-12-18)".
- Repair for a damaged library copy (see Known gaps).
- Phase 0 USB import, still parked.

Open decision: `--ephemeral` hides the model in `codex-delegate` receipts (`"model": null`). Confirm the tier from the log, or skip `--ephemeral` when that check matters. Review this as a Gotchas edit to the skill.

## Updated run evidence (2026-10-10)

- Imported IMG_3353.PNG: copied 1, verified/skipped 101. Current library has 111 assets; 31 are undated.
- Check: 102 current source files verified, zero missing, damaged, untracked, or unreadable.
- All 110 pre-existing media files retain their SHA-256 hashes.
- OneDrive local archive: 111 media files verified; snapshot integrity and full manifest verification passed.
- Latest manifest: `manifests/library-20261010T203720.564827500Z.tsv`.
- Validation: 56 tests passed, compiler checks clean; truncated manifests fail verification.
- Cloud upload/restore remains unverified: in-app browser requires OneDrive sign-in. Phone total and both original components of the one Live Photo remain to be confirmed.
- Sol owned implementation and final review; the launcher was delegated to a runtime-verified Luna session using tokenomics. Savings are unknown.

## Open decisions

- **Orphan AAE files.** An AAE with no imported photo is currently stored as an asset of kind
  `sidecar`, because `sidecars.asset_hash` must reference an asset. Keep that, or change the
  schema?
- **Where device import lives.** Proposed: `crates/cli` depends on both `photoxfer-core` and
  `photoxfer-wpd`, and core gets a source-agnostic import entry point that takes a reader per file.
  This keeps core free of Windows code.
- **Default library location.** Decided 2026-10-10: `C:\Users\Owner\Pictures\iPhone Backup`. `--to`
  is still required on the command line.
- **Deleting from the phone or iCloud after import.** Wanted eventually, once the library has
  been validated over time. Not automated: the iCloud folder is a two-way sync, so deleting there
  deletes from the phone too. Revisit with a backup in place.

## Known gaps

- Nine of the initial 111 assets have no original-name record because their source files were already absent when source-name tracking began. `find` cannot locate these by their old names; they remain accessible through their library paths. A matching original source or older export could recover those names.
- A damaged working copy is preserved and reported, but has no automatic repair command. Follow-up: restore from a verified source or archive, preserve the damaged file separately, and verify the replacement before resuming backup.
- Archive verification reads every saved file. OneDrive may download online-only files during these checks. Keep full hash verification; keeping the archive available locally avoids repeated downloads at the cost of disk space.
- Source paths currently retain Windows' extended-path prefix. This affects presentation only; a later display cleanup can omit it without changing stored paths.
- A crash between publishing a library file and its DB insert leaves an unrecorded file. A rerun
  copies it again under a `-1` name. `reindex` now adopts such files.
- Directory entries aren't fsynced after publishing.
- Two photos with byte-identical AAE files: the AAE links to the first photo only.
