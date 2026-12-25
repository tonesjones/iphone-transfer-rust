use clap::{Parser, Subcommand};
use std::path::{Path, PathBuf};
use tracing::Level;
use tracing_subscriber::{
    filter::{LevelFilter, Targets},
    prelude::*,
};

#[derive(Parser)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    Import {
        #[arg(long = "from", required = true)]
        from: PathBuf,
        #[arg(long = "to", required = true)]
        to: PathBuf,
    },
    /// Confirm every media file in --from has a verified copy in the library. Read-only.
    Check {
        #[arg(long = "from", required = true)]
        from: PathBuf,
        #[arg(long = "to", required = true)]
        to: PathBuf,
    },
    /// Rebuild or repair library.db from the library folder.
    Reindex {
        #[arg(long)]
        to: PathBuf,
    },
    /// List files you deleted from the library; with --yes, forget them in the catalog and
    /// remove their copies from --archive.
    Forget {
        #[arg(long)]
        to: PathBuf,
        #[arg(long)]
        archive: Option<PathBuf>,
        #[arg(long)]
        yes: bool,
    },
    /// Find a saved file by its original name or source path.
    Find {
        text: String,
        #[arg(long)]
        to: PathBuf,
    },
    /// Review estimated dates or apply the dates accepted in a preview.
    Dates {
        #[arg(long)]
        to: PathBuf,
        #[arg(long, default_value = "undated.tsv")]
        out: PathBuf,
        #[arg(long)]
        apply: Option<PathBuf>,
    },
    /// Copy verified media and a database snapshot to a separate archive folder.
    Archive {
        #[arg(long = "from")]
        from: PathBuf,
        #[arg(long = "to")]
        to: PathBuf,
    },
    /// Verify every file in an archive manifest, including a cloud-restored batch.
    Verify {
        #[arg(long = "from")]
        from: PathBuf,
        #[arg(long)]
        manifest: PathBuf,
    },
    /// Download a sample of the archive from OneDrive and verify its contents.
    CloudTest {
        #[arg(long)]
        archive: PathBuf,
        #[arg(long, default_value_t = 25)]
        sample: usize,
    },
    /// Upload the library and a new recovery set to Google Drive with rclone, then compare
    /// checksums. Never deletes or overwrites anything there.
    Drive {
        #[arg(long = "from")]
        from: PathBuf,
        /// An rclone remote and folder, such as photoxfer:PhotoXfer.
        #[arg(long)]
        remote: String,
    },
}

fn main() -> anyhow::Result<()> {
    // nom_exif logs every EXIF entry it parses; keep it quiet and send the rest to stderr.
    tracing_subscriber::registry()
        .with(tracing_subscriber::fmt::layer().with_writer(std::io::stderr))
        .with(
            Targets::new()
                .with_default(Level::WARN)
                .with_target("nom_exif", LevelFilter::OFF),
        )
        .init();
    let cli = Cli::parse();
    match cli.command {
        Command::Import { from, to } => {
            let report = photoxfer_core::import::import_folder(&from, &to)?;
            if report.forgotten > 0 {
                println!(
                    "Skipped {} files you deleted from the library and forgot.",
                    report.forgotten
                );
            }
            println!(
                "Photos, videos, and related files found in the source folder: {}",
                report.found
            );
            if report.copied == 0 {
                println!("No files needed copying.");
            } else {
                println!("Files copied to your saved library: {}", report.copied);
            }
            println!("Files already saved and checked: {}", report.skipped);
            if report.failed > 0 {
                println!("Could not back up {} files or folders:", report.failed);
            }
            for error in report.errors {
                println!("{error}");
            }
            print_unsupported(&report.unsupported);
            if report.failed > 0 {
                std::process::exit(1);
            }
        }
        Command::Check { from, to } => {
            let report = photoxfer_core::check::check(&from, &to)?;
            println!(
                "Saved library: {} files checked and unchanged.",
                report.verified_library_files
            );
            println!(
                "Source folder: {} files have matching saved copies.",
                report.safe.len()
            );
            let clean = report.is_clean();
            if clean {
                println!("No missing, changed, unrecorded, or unreadable files found.");
            } else {
                println!(
                    "Needs attention: {} source files without verified copies, {} missing or changed saved files, {} unrecorded saved files, {} read errors.",
                    report.missing.len(),
                    report.library_problems.len(),
                    report.untracked.len(),
                    report.errors.len()
                );
            }
            for (old, new) in &report.renamed {
                println!(
                    "Renamed since import (the next import or archive records it): {old} -> {new}"
                );
            }
            for path in &report.missing {
                println!("No verified saved copy: {}", display_path(path));
            }
            for problem in &report.library_problems {
                println!("Saved copy needs attention: {problem}");
            }
            for path in &report.untracked {
                println!("File missing from the catalog: {}", display_path(path));
            }
            if !report.untracked.is_empty() {
                println!(
                    "Repair the catalog: {}",
                    photoxfer_core::reindex::command(&to)
                );
            }
            for error in &report.errors {
                println!("Could not read: {error}");
            }
            print_unsupported(&report.unsupported);
            if !clean {
                std::process::exit(1);
            }
        }
        Command::Reindex { to } => {
            let report = photoxfer_core::reindex::reindex(&to)?;
            if let Some(snapshot) = &report.restored_from {
                println!("Catalog restored from: {}", display_path(snapshot));
            }
            for (old, new) in &report.renamed {
                println!("Renamed since import: {old} -> {new}");
            }
            println!("Files added to the catalog: {}", report.adopted.len());
            for path in &report.adopted {
                println!("Added: {}", display_path(&to.join(path)));
            }
            for (extra, recorded) in &report.duplicates {
                println!(
                    "Duplicate: {} matches {}",
                    display_path(&to.join(extra)),
                    display_path(&to.join(recorded))
                );
            }
            if !report.duplicates.is_empty() {
                println!("Both copies are kept. Compare them, then remove the extra one yourself.");
            }
            for error in &report.errors {
                println!("Could not read: {error}");
            }
            if !report.errors.is_empty() {
                std::process::exit(1);
            }
        }
        Command::Forget { to, archive, yes } => {
            let found = photoxfer_core::forget::deleted(&to)?;
            let pending = photoxfer_core::forget::pending(&to)?;
            for entry in &found {
                println!("Deleted from the library: {}", entry.path);
            }
            for entry in &pending {
                println!("Forgotten, but still in the archive: {}", entry.path);
            }
            if found.is_empty() && pending.is_empty() {
                println!("No deleted files.");
            } else if !yes {
                println!(
                    "{} deleted files, {} archive copies left to remove. Nothing changed; add --yes to finish.",
                    found.len(),
                    pending.len()
                );
            } else {
                let report = photoxfer_core::forget::forget(&to, archive.as_deref(), &found)?;
                println!(
                    "Forgot {} files; removed {} copies from the archive.",
                    report.forgotten.len(),
                    report.archive_removed.len()
                );
                for path in &report.archive_kept {
                    println!("Kept in the archive because it differs: {path}");
                }
                for (path, error) in &report.archive_failed {
                    println!("Could not remove from the archive: {path}: {error}");
                }
                if !report.archive_failed.is_empty() {
                    println!("Run the same command again to retry.");
                    std::process::exit(1);
                }
            }
        }
        Command::Find { text, to } => {
            let db = photoxfer_core::db::Db::open_read_only(&to.join("library.db"))?;
            let matches = db.find(&text)?;
            for (original, relative) in &matches {
                println!("{original}\t{}", display_path(&to.join(relative)));
            }
            println!("{} matching source references", matches.len());
        }
        Command::Dates { to, out, apply } => {
            if let Some(tsv) = apply {
                let report = photoxfer_core::dates::apply(&to, &tsv)?;
                for (old, new) in &report.moved {
                    println!("{old} -> {new}");
                }
                println!(
                    "{} files dated, {} left undated. The next archive run moves your second copy to the new paths.",
                    report.moved.len(),
                    report.kept_undated
                );
                return Ok(());
            }
            let rows = photoxfer_core::dates::undated(&to)?;
            photoxfer_core::dates::write_preview(&rows, &out)?;
            println!("{} undated files", rows.len());
            println!("Preview: {}", display_path(&out));
            println!(
                "Suggested dates come from file timestamps and are estimates. Fill the `use` column only for dates you trust."
            );
        }
        Command::Archive { from, to } => {
            let report = photoxfer_core::archive::archive(&from, &to)?;
            println!(
                "Second copy: {} saved files checked against your library; {} needed copying.",
                report.verified, report.copied
            );
            println!("Recovery file list: {}", display_path(&report.manifest));
            println!(
                "This checks the second copy on this computer. It does not check OneDrive's cloud copy."
            );
        }
        Command::Verify { from, manifest } => {
            let count = photoxfer_core::archive::verify(&from, &manifest)?;
            println!(
                "All {count} files in the recovery file list match, including the database backup.\nThis confirms cloud recovery only if you downloaded this folder from OneDrive or Google Drive."
            );
        }
        Command::CloudTest { archive, sample } => {
            #[cfg(windows)]
            {
                use photoxfer_core::cloud::{WindowsCloudFiles, cloud_test};
                let onedrive = ["OneDrive", "OneDriveConsumer", "OneDriveCommercial"]
                    .into_iter()
                    .find_map(std::env::var_os)
                    .map(PathBuf::from);
                let seed = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)?
                    .as_nanos() as u64;
                let report = cloud_test(
                    &archive,
                    onedrive.as_deref(),
                    sample,
                    seed,
                    &WindowsCloudFiles,
                    &mut |_| {},
                )?;
                println!(
                    "Cloud test passed: {} files downloaded from OneDrive match {}.",
                    report.files, report.manifest
                );
            }
            #[cfg(not(windows))]
            {
                let _ = (archive, sample);
                anyhow::bail!("The cloud-test command needs Windows.");
            }
        }
        Command::Drive { from, remote } => {
            use photoxfer_core::drive::{InstalledRclone, backup};
            let mut shown = 0;
            let report = backup(&from, &remote, &InstalledRclone::find(), &mut |done| {
                let percent = (done * 100.0) as u32;
                if percent >= shown + 10 {
                    shown = percent - percent % 10;
                    println!("Google Drive: {shown}%");
                }
            })?;
            println!(
                "Google Drive copy: {} files match this computer; {} newly uploaded.\nRecovery file list: {}",
                report.files, report.uploaded, report.manifest
            );
        }
    }
    Ok(())
}

fn print_unsupported(paths: &[PathBuf]) {
    if paths.is_empty() {
        return;
    }
    println!(
        "Not backed up, because PhotoXfer doesn't save this file type: {}",
        paths.len()
    );
    for path in paths {
        println!("  {}", display_path(path));
    }
}

fn display_path(path: &Path) -> String {
    let text = path.to_string_lossy();
    if let Some(unc) = text.strip_prefix(r"\\?\UNC\") {
        format!(r"\\{unc}")
    } else {
        text.strip_prefix(r"\\?\").unwrap_or(&text).to_string()
    }
}
