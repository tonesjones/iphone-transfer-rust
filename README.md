# PhotoXfer

PhotoXfer saves photos and videos from your iCloud for Windows folder to your computer. It checks the saved files and keeps a second copy either on Google Drive or in your local OneDrive folder. The app never deletes photos from your phone or iCloud.

[Google Drive](#keep-the-second-copy-on-google-drive) is the better choice, because the app uploads the files itself and compares Google's checksums. It needs a one-time setup. Until you set it up, the app uses OneDrive, and a backup does not verify that OneDrive has uploaded the second copy.

## Back up your photos

If you have not built the app, follow [Set up the app](#set-up-the-app) first.

1. Let iCloud for Windows finish downloading the files you want to save.
2. Open **PhotoXfer Desktop.lnk** in the repository folder.
3. Select **Back Up Now**.
4. Keep the window open until the backup finishes.

The app saves new or missing files, checks the full saved library, and updates and checks the second copy. It stops if a step fails. Open **Problem details** to read the error, and keep your phone and iCloud copies until you resolve it.

**Your local backup and Google Drive copy passed their checks** means that the files in both places match their recorded contents. With OneDrive, the message is **Both local copies passed their checks**, and it covers only the files on this computer. Complete [the phone and cloud checks](#check-your-backups-before-deleting-photos) before deleting photos.

Expand **Your backup folders** to view the locations or open a folder. The defaults are:

| Folder | Location |
| --- | --- |
| Read from iCloud | `%USERPROFILE%\iCloudPhotos` |
| Local Backup (your saved library) | `%USERPROFILE%\Pictures\iPhone Backup` |
| Second copy | Your Google Drive folder if you set one up, or `Photo Backups` in your OneDrive folder |

The app saves HEIC, HEIF, JPEG, PNG, DNG, GIF, WebP, TIFF, BMP, and AVIF images, MOV, MP4, M4V, and 3GP videos, and AAE edit files. If the iCloud folder holds any other file type, the backup still finishes, and the app lists those files under **Not backed up**. Copy them yourself before you delete them from iCloud.

The source count can be lower than the saved count. Removing files from iCloud does not remove their saved copies. Files with capture dates go into year and month folders. Files without known dates stay in `_unsorted`.

## Check your backups before deleting photos

A successful local backup does not prove that every phone item was downloaded or that the cloud copy can be recovered. Complete both checks below before deleting any selected items from Apple Photos.

### Compare with your phone

Compare your phone's photos and videos with the saved library. File counts can differ from item counts because Live Photos contain a still photo and a motion video. Include edited versions you want to preserve.

For each Live Photo, confirm that both original components are saved. If either component is absent from the Windows folder, use an original export from Apple Photos and back up those files before deleting the phone copy.

### Test the OneDrive copy automatically

This test applies only when the second copy is in OneDrive. To test a sample of your cloud copy, click **Test the cloud copy** on the second-copy card, or run `photoxfer cloud-test --archive <Photo Backups folder> [--sample N]`. The test picks N files from the newest recovery file list (25 by default) and always includes the database snapshot. It makes them online-only, waits until Windows reports that their local bytes are gone, and reads them back. The read downloads each file from OneDrive. The test then compares size and contents, and restores each file's original pin state. It never deletes, moves, or writes file contents.

The test fails and names any file that does not go online-only before the timeout (it has not uploaded yet) and any file whose contents changed. The folder must be inside OneDrive. The test does not run while a backup or a downloaded-folder check is running. A sample cannot prove that every file is recoverable, so also run the full download check below.

### Verify a fresh cloud download

If the second copy is on Google Drive, follow [Restore from Google Drive](#restore-from-google-drive). The steps below are for OneDrive.

The second copy contains media files, database snapshots in `catalog-backups`, and matching recovery file lists in `manifests`. Each `.tsv` recovery file list records the contents expected in that backup batch.

1. Wait for OneDrive to report that the upload is complete.
2. Open the archive on the OneDrive website.
3. Download the latest recovery file list, every media file it lists, and its database snapshot into a separate folder outside OneDrive. The app shows the name of the latest list under **Test a fresh cloud download**.
4. Keep the downloaded files at the same paths relative to that folder.
5. In the app, select **Check a downloaded folder…**.
6. In the folder picker, open your download folder and select **Select Folder**. Don't select a subfolder first, or the app checks that subfolder instead.

Every listed media file and the database snapshot must pass. A copy made from the local OneDrive folder does not test cloud recovery, so the app refuses folders inside OneDrive, the saved library, or the second copy. If verification fails, keep your phone and iCloud copies and resolve the reported problem.

To verify from PowerShell instead, replace the example restore folder and manifest filename with your download location and recovery file list:

```powershell
$restore = 'C:\PhotoXfer-Restore'
$manifest = Join-Path $restore 'manifests\library-TIMESTAMP.tsv'
.\target\release\photoxfer.exe verify --from $restore --manifest $manifest
```

The app cannot delete photos from your phone or iCloud. Do not disable the whole iCloud library or empty **Recently Deleted** as part of this workflow.

## Set up the app

Use Windows with Rust, Cargo, and the Windows build tools installed. Configure iCloud for Windows and OneDrive before your first backup.

Close any open PhotoXfer windows before rebuilding. In PowerShell, open the repository folder and build both programs:

```powershell
cargo build --release -p photoxfer-gui -p photoxfer-cli
```

Create the desktop shortcut:

```powershell
powershell -NoProfile -ExecutionPolicy Bypass -File .\scripts\install-desktop-shortcut.ps1
```

The installer creates **PhotoXfer Desktop.lnk** in the repository folder. You can copy that shortcut to your desktop. It points to the compiled program in this repository, so recreate it if you move the repository.

The window uses Segoe UI fonts from Windows and falls back to bundled fonts if they are unavailable.

### Use different folders

Launch the desktop program with explicit paths:

```powershell
.\target\release\photoxfer-desktop.exe --from 'C:\Photo Inbox' --to 'C:\Saved Photos' --archive 'D:\Photo Backups'
```

These options apply to that launch. The saved library and second-copy folder must be separate, and neither can be inside the other.

## Keep the second copy on Google Drive

PhotoXfer can upload your saved library to Google Drive instead of copying it to **Photo Backups** in OneDrive. It uses [rclone](https://rclone.org/), a separate program that signs in to your Google account.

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

Set the destination, then close and reopen PhotoXfer and any PowerShell windows:

```powershell
[Environment]::SetEnvironmentVariable('PHOTOXFER_DRIVE', 'photoxfer:PhotoXfer', 'User')
```

The desktop app and the console shortcut both read this setting. `photoxfer` is the rclone remote, and `PhotoXfer` is the folder on Google Drive. To use a different destination for one run, pass `--drive` to `photoxfer-desktop.exe` or `-Drive` to `scripts\backup.ps1`. To go back to OneDrive, set the variable to `$null`.

While this setting is on, the app doesn't read, update, or delete anything in **Photo Backups**.

The first upload sends the whole library, so it can take a while. Later uploads send only new files. Keep the window open until the upload finishes. If the upload fails, your saved library is still good, and the next backup sends whatever is missing.

After each upload, the app compares Google's checksums with your saved library, and it stops with an error if any file differs.

The app never deletes or overwrites files on Google Drive:

- If you forget a photo, its Google Drive copy stays. Delete it on the Google Drive website.
- If you rename or date a photo, the next backup uploads it under the new name, and the old copy stays.
- Old recovery file lists and database snapshots stay.

### Restore from Google Drive

To download the backup, copy it to a new folder:

```powershell
rclone copy photoxfer:PhotoXfer C:\PhotoXfer-Restore
```

Then select **Check a downloaded folder…** in the app and choose that folder.

## Use the console shortcut

For a text summary or troubleshooting, create the console shortcut:

```powershell
powershell -NoProfile -ExecutionPolicy Bypass -File .\scripts\install-shortcut.ps1
```

Open **PhotoXfer Backup.lnk**. It runs the same backup steps in order, stops on failure, and waits for Enter before closing. **Backup finished successfully** confirms both local copies, subject to the same phone and cloud checks above.

To change folders when you run `scripts\backup.ps1` directly, pass `-Source`, `-Library`, or `-Archive`. To choose a Google Drive destination, pass `-Drive`. The script then ignores `-Archive`. Use `-Executable` to select a different command-line program. Use `-NoPause` for runs that must finish without waiting for Enter.

## Find a photo by its original filename

From the repository folder, run:

```powershell
.\target\release\photoxfer.exe find IMG_3353 --to "$env:USERPROFILE\Pictures\iPhone Backup"
```

The catalog retains source filenames encountered during imports. Nine files from the initial library have no recorded original names because they had left the source folder before name tracking began. Browse their date folders to find them. A matching original file can restore the missing name on a later import.

## Handle missing or damaged copies

If files are gone from the saved library, the desktop app lists them before it saves anything:

- To stop backing up files you deleted on purpose, select **Forget these files**. If the second copy is in **Photo Backups**, the app also deletes their copies there. If a copy is in use and can't be deleted, the app names it, and the next backup tries again.
- To restore files that are still in iCloud, select **Put back what's still in iCloud**.

The console shortcut does not ask. It restores every missing file that is still in iCloud.

If a saved copy is damaged, the app preserves it and stops. Keep the damaged file separately, restore the saved copy from a verified source or archive, and run the checks again. There is no automatic repair command.

Imports save database snapshots in the library's `.catalog-backups` folder. The second copy also keeps snapshots and recovery file lists. After a successful import, the app keeps the newest 10 library snapshots and deletes older ones. After a successful archive run, it keeps the newest 10 recovery sets and deletes older ones, removing each snapshot with its file list. It also removes leftover `.partial` temporary files from the library. This cleanup never deletes media files, and it does not run after a failed import or archive.

## Date photos that have no date

Photos without a capture date stay in `_unsorted`. To review them, run `photoxfer dates --to <library>`. The command writes `undated.tsv` and changes nothing else. Each row lists the original names, the source file's created and modified times, and a suggested date. Saved copies keep the source file's times, so a suggestion is still available after you delete the photo from iCloud. Copies saved before December 21, 2026 don't have those times. The suggested date is an estimate.

To accept a row, fill its `use` column: copy the suggested date to accept the estimate, or type your own date, such as `2022-03-04`. Then run `photoxfer dates --to <library> --apply undated.tsv`. Only filled rows move, to `YYYY/<Month>/YYYY-MM-DD_estimated_<id>.ext`, and the catalog records whether each date is an estimate or manual. Rows you leave blank stay undated. Bytes never change, and the next archive run moves the second copy to match.

## Rebuild the catalog

If `library.db` is missing, the backup stops and shows the `reindex` command to run, because saving without the catalog would copy every photo again. If `library.db` is damaged, move it out of the library first. Then run `photoxfer reindex --to <library>`.

If `library.db` is missing, the command restores the catalog from the newest snapshot in `.catalog-backups` that passes an integrity check. It then records renamed files, adds library files that the catalog does not know about, and reports duplicates without touching them. It never changes or deletes media, and a second run changes nothing.

## Rename files in the saved library

You can rename a saved photo to a name you will recognise later, such as `Sofi Crypto Receipt.png`. You can also change only the capitalization. Keep the file extension and do not edit the contents. The app matches a renamed file to its catalog entry by contents, so `check` stays clean and lists the rename. The next import or archive records the new name, so `find` can search it, and the archive moves its own copy to the new name instead of keeping two. Older recovery file lists still use the old name, so restore from the newest list.

Archive checks read every file's contents. OneDrive may download online-only files during each check. To avoid repeated downloads, select **Always keep on this device** for **Photo Backups** in OneDrive. Keeping the files locally uses computer disk space.
