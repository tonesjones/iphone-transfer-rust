<img src="docs/icon.png" width="96" alt="PhotoKeep icon">

# PhotoKeep: iPhone photo backup for Windows

PhotoKeep copies the photos and videos in your iCloud for Windows folder to your computer, checks every saved file, and keeps a second copy on Google Drive or in OneDrive. It never changes or deletes anything on your phone or in iCloud.

![The PhotoKeep window after a backup. A green band says "Your photos are backed up", above the file counts for iCloud Photos, Local Backup, and Google Drive.](docs/screenshots/finished.png)

[Google Drive](#keep-the-second-copy-on-google-drive) is the better place for the second copy, because PhotoKeep uploads the files itself and compares Google's checksums. It needs a one-time setup. Until you set it up, PhotoKeep uses OneDrive, and it can't tell whether OneDrive finished uploading.

PhotoKeep was called PhotoXfer. The commands, the `PHOTOXFER_DRIVE` setting, and the Google Drive folder still use the old name.

## Back up your photos

If you haven't built the app, follow [Set up the app](#set-up-the-app) first.

1. Let iCloud for Windows finish downloading the files you want to save.
2. Open **PhotoKeep.lnk** in the repository folder.
3. Select **Back up now**.
4. Keep the window open until the backup finishes.

PhotoKeep saves new or missing files, checks every file in your local backup, and then updates and checks the second copy. The band at the top fills from left to right as it works.

![A backup in progress. The band is 57% full, and Google Drive shows "Uploading and comparing".](docs/screenshots/running.png)

### Read the result

The band tells you how the backup went:

| Band | Message | Meaning |
| --- | --- | --- |
| Green | **Your photos are backed up** | Your local backup and Google Drive match your iCloud photos and videos. |
| Green | **Both local copies match** | Your local backup and the OneDrive folder on this computer match. OneDrive might still be uploading. |
| Brown | **Some files weren't backed up** | Your iCloud folder has file types that PhotoKeep doesn't save. The window lists them. |
| Brown | **Confirm deleted files** | Files are gone from your local backup. See [Handle missing or damaged copies](#handle-missing-or-damaged-copies). |
| Red | **Backup needs attention** | A step failed, and the backup stopped. |

If the band is red, read the error in the window and keep your phone and iCloud copies until you fix the problem. Then select **Try again**.

![A failed backup. The band is red, and the window says that the Google Drive copy didn't finish and shows the error.](docs/screenshots/failed.png)

A green band doesn't mean that you can delete photos from your phone. Do [both checks](#check-your-backups-before-deleting-photos) first.

To look over the files from the latest backup, select **See new files** under **Local Backup**. The link includes the number of files.

### See when you last backed up

When you open PhotoKeep, the band shows the date and time of the last backup that passed every check. A failed backup doesn't change it, and neither does a backup from the [console shortcut](#use-the-console-shortcut). If you move the second copy, the date returns after the next backup.

![PhotoKeep at startup. A blue band says "Last backed up today" next to the "Back up now" button.](docs/screenshots/ready.png)

### Find your files

Select **Open** under a location to view it. These are the default locations:

| Location | Default |
| --- | --- |
| iCloud Photos | `%USERPROFILE%\iCloudPhotos` |
| Local Backup | `%USERPROFILE%\Pictures\iPhone Backup` |
| Second copy | Your Google Drive folder if you set one up, or `Photo Backups` in your OneDrive folder |

Files with a capture date go into year and month folders. Files without one go into `_unsorted`.

The iCloud count can be lower than the Local Backup count, because removing a file from iCloud doesn't remove its saved copy.

### Supported file types

- **Images:** HEIC, HEIF, JPEG, PNG, DNG, GIF, WebP, TIFF, BMP, and AVIF
- **Videos:** MOV, MP4, M4V, and 3GP
- **Edits:** AAE

If the iCloud folder has any other file type, the backup still finishes, and the window lists those files under **Not backed up**. Copy them yourself before you delete them from iCloud.

## Check your backups before deleting photos

A successful backup doesn't prove that iCloud downloaded every photo from your phone, or that you can recover the cloud copy. Complete both checks below before you delete anything from Apple Photos.

### Compare with your phone

Compare the photos and videos on your phone with your local backup. The counts can differ, because a Live Photo is one item on your phone and two files on your computer: a still photo and a video. Include any edited versions that you want to keep.

For each Live Photo, confirm that both files are saved. If either file is missing from the iCloud folder, export the original from Apple Photos and back it up before you delete the phone copy.

### Verify a fresh cloud download

If the second copy is on Google Drive, follow [Restore from Google Drive](#restore-from-google-drive). The steps below are for OneDrive.

The second copy holds your media files, database snapshots in `catalog-backups`, and recovery file lists in `manifests`. Each `.tsv` recovery file list records the contents of every file in that backup.

1. Wait for OneDrive to report that the upload is complete.
2. Open the `Photo Backups` folder on the OneDrive website.
3. Download the latest recovery file list, every media file it lists, and its database snapshot into a new folder outside OneDrive. PhotoKeep shows the name of the latest list under **Test a fresh cloud download**.
4. Keep the downloaded files at the same relative paths.
5. In PhotoKeep, select **Check a downloaded folder…**.
6. Open your download folder in the folder picker, and then select **Select Folder**. Don't select a subfolder first, or PhotoKeep checks that subfolder instead.

The check passes only if every listed media file and the database snapshot match. PhotoKeep refuses folders inside OneDrive, your local backup, or the second copy, because a copy of a local folder doesn't test cloud recovery. If the check fails, keep your phone and iCloud copies and fix the reported problem.

To verify from PowerShell instead, replace the example folder and file name with your own:

```powershell
$restore = 'C:\PhotoXfer-Restore'
$manifest = Join-Path $restore 'manifests\library-TIMESTAMP.tsv'
.\target\release\photoxfer.exe verify --from $restore --manifest $manifest
```

When you delete photos, don't turn off iCloud Photos or empty **Recently Deleted** as part of the process.

### Test a sample of the OneDrive copy

This test works only when the second copy is in OneDrive. Select **Test the cloud copy**, or run this command:

```powershell
.\target\release\photoxfer.exe cloud-test --archive "$env:OneDrive\Photo Backups" --sample 25
```

The test picks files from the newest recovery file list, 25 unless you change `--sample`, and always includes the database snapshot. For each file, it does the following:

1. Makes the file online-only, and waits until Windows reports that the local contents are gone.
2. Reads the file, which downloads it from OneDrive.
3. Compares the size and contents with the list.
4. Restores the file's original pin state.

The test never deletes, moves, or changes the contents of a file. It fails and names the file if the contents changed, or if the file doesn't become online-only in time because OneDrive hasn't uploaded it yet. The folder must be inside OneDrive, and the test can't run during a backup or a downloaded-folder check.

A sample can't prove that every file is recoverable, so verify a fresh download too.

## Set up the app

You need Windows with Rust, Cargo, and the Windows build tools. Set up iCloud for Windows before your first backup, and OneDrive too if it holds the second copy.

1. Close any open PhotoKeep windows. An open window blocks the build.
2. In PowerShell, open the repository folder and build both programs:

   ```powershell
   cargo build --release -p photoxfer-gui -p photoxfer-cli
   ```

3. Create the shortcut:

   ```powershell
   powershell -NoProfile -ExecutionPolicy Bypass -File .\scripts\install-desktop-shortcut.ps1
   ```

The script creates **PhotoKeep.lnk** in the repository folder. You can copy it to your desktop. It opens the program in this repository, so create it again if you move the repository.

PhotoKeep follows the Windows light or dark setting.

### Use different folders

To use other folders for one session, start the program with their paths:

```powershell
.\target\release\photoxfer-desktop.exe --from 'C:\Photo Inbox' --to 'C:\Saved Photos' --archive 'D:\Photo Backups'
```

The `--to` and `--archive` folders must be separate, and neither can be inside the other.

## Keep the second copy on Google Drive

PhotoKeep can upload your local backup to Google Drive instead of copying it to `Photo Backups` in OneDrive. It uses [rclone](https://rclone.org/), a separate program that signs in to your Google account.

### Connect your Google account

1. Install rclone:

   ```powershell
   winget install --id Rclone.Rclone --exact --version 1.76.1 --source winget
   ```

2. Follow [Making your own client_id](https://rclone.org/drive/#making-your-own-client-id) in the rclone documentation, with two changes:
   - Add only the `https://www.googleapis.com/auth/drive.file` scope. It limits rclone to the files that it creates.
   - Publish the app. While the app is in Testing, your sign-in expires after 7 days.
3. Run `rclone config` and create a remote named `photoxfer` with the storage type `drive`, your client ID and secret, and the scope `drive.file`. Your browser opens so that you can sign in.
4. Check the connection. If the command prints no error, the connection works:

   ```powershell
   rclone lsd photoxfer:
   ```

rclone saves the client secret and your sign-in in `%APPDATA%\rclone\rclone.conf`. Don't share that file. Keep the same client ID, because a new one can't see the files that the old one uploaded.

### Turn on the upload

Set the destination, and then close and reopen PhotoKeep and any PowerShell windows:

```powershell
[Environment]::SetEnvironmentVariable('PHOTOXFER_DRIVE', 'photoxfer:PhotoXfer', 'User')
```

PhotoKeep and the console shortcut both read this setting. `photoxfer` is the rclone remote, and `PhotoXfer` is the folder on Google Drive. To use a different destination for one run, pass `--drive` to `photoxfer-desktop.exe` or `-Drive` to `scripts\backup.ps1`. To go back to OneDrive, set the variable to `$null`.

While this setting is on, PhotoKeep doesn't read, update, or delete anything in `Photo Backups`.

The first upload sends your whole local backup, so it can take a while. Later uploads send only new files. If an upload fails, your local backup is still good, and the next backup sends whatever is missing.

After each upload, PhotoKeep compares Google's checksums with your local backup. It stops with an error if any file differs.

PhotoKeep never deletes or overwrites files on Google Drive, so older files stay there:

- If you forget a photo, its Google Drive copy stays. Delete it on the Google Drive website.
- If you rename or date a photo, the next backup uploads it under the new name, and the old copy stays.
- Old recovery file lists and database snapshots stay.

### Restore from Google Drive

1. Download the backup to a new folder:

   ```powershell
   rclone copy photoxfer:PhotoXfer C:\PhotoXfer-Restore
   ```

2. In PhotoKeep, select **Check a downloaded folder…** and choose that folder.

## Use the console shortcut

For a text summary or to troubleshoot, create the console shortcut:

```powershell
powershell -NoProfile -ExecutionPolicy Bypass -File .\scripts\install-shortcut.ps1
```

Open **PhotoKeep Console.lnk**. It runs the same steps in the same order, stops if one fails, and waits for Enter before it closes. **Backup finished successfully** means that both copies passed their checks. You still need to do the phone and cloud checks above.

You can also run `scripts\backup.ps1` directly with these options:

| Option | Purpose |
| --- | --- |
| `-Source`, `-Library`, `-Archive` | Use different folders |
| `-Drive` | Use a different Google Drive destination. The script then ignores `-Archive`. |
| `-Executable` | Use a different command-line program |
| `-NoPause` | Exit without waiting for Enter |

## Find a photo by its original file name

From the repository folder, run:

```powershell
.\target\release\photoxfer.exe find IMG_3353 --to "$env:USERPROFILE\Pictures\iPhone Backup"
```

The catalog, `library.db`, keeps the original name of each file that you back up. Nine files from the first backup have no original name, because they left the iCloud folder before PhotoKeep recorded names. Browse their date folders to find them. If you back up a matching original later, PhotoKeep adds the missing name.

## Handle missing or damaged copies

If files are gone from your local backup, PhotoKeep lists them before it saves anything. Choose one of these options:

- **Forget** stops backing up files that you deleted on purpose. The button includes the number of files. If the second copy is in `Photo Backups`, PhotoKeep also deletes their copies there. If a copy is in use, PhotoKeep names it and tries again in the next backup.
- **Put back what's still in iCloud** restores the files that iCloud still has.

The console shortcut doesn't ask. It restores every missing file that is still in iCloud.

If a saved file is damaged, PhotoKeep leaves it in place and stops. There is no automatic repair, so move the damaged file somewhere safe, restore a good copy from the second copy or another verified source, and back up again.

### What PhotoKeep cleans up

Each backup saves a database snapshot in the `.catalog-backups` folder of your local backup. The second copy also gets a snapshot and a recovery file list.

After a successful save, PhotoKeep keeps the newest 10 snapshots and deletes older ones, along with leftover `.partial` files. After it updates `Photo Backups`, it keeps the newest 10 pairs of snapshots and recovery file lists there. This cleanup never deletes photos or videos, and it doesn't run after a failure.

## Date photos that have no date

1. List the photos in `_unsorted`:

   ```powershell
   .\target\release\photoxfer.exe dates --to "$env:USERPROFILE\Pictures\iPhone Backup"
   ```

   The command writes `undated.tsv` and changes nothing else. Each row has the original names, the source file's created and modified times, and a suggested date.

2. Fill in the `use` column for each photo that you want to date. Copy the suggested date, or type your own, such as `2022-03-04`. Rows that you leave blank stay undated.
3. Apply the dates:

   ```powershell
   .\target\release\photoxfer.exe dates --to "$env:USERPROFILE\Pictures\iPhone Backup" --apply undated.tsv
   ```

The dated files move to `YYYY/<Month>/YYYY-MM-DD_estimated_<id>.ext`, and the catalog records whether each date is an estimate or your own. Their contents don't change. If the second copy is in `Photo Backups`, the next backup moves those copies to match.

Saved copies keep the source file's times, so you still get a suggestion after you delete a photo from iCloud. Copies saved before December 21, 2026 don't have those times.

## Rebuild the catalog

If `library.db` is missing, the backup stops and shows the `reindex` command to run. Without the catalog, a backup would copy every photo again. If `library.db` is damaged, move it out of the folder first. Then run:

```powershell
.\target\release\photoxfer.exe reindex --to "$env:USERPROFILE\Pictures\iPhone Backup"
```

The command restores the catalog from the newest snapshot that passes an integrity check. It then records renamed files, adds files that the catalog doesn't know about, and reports duplicates. It never changes or deletes photos, and a second run changes nothing.

## Rename saved files

You can rename a saved photo to something you'll recognize later, such as `Sofi Crypto Receipt.png`. Keep the file extension, and don't edit the contents.

PhotoKeep recognizes a renamed file by its contents. The next backup records the new name, so `find` can search for it. If the second copy is in `Photo Backups`, PhotoKeep renames that copy instead of keeping two. Older recovery file lists still use the old name, so restore from the newest list.

## Keep OneDrive from downloading files again

Each backup reads every file in `Photo Backups`, so OneDrive downloads any that are online-only. To avoid repeated downloads, right-click `Photo Backups` in File Explorer and select **Always keep on this device**. The files then use space on your computer.
