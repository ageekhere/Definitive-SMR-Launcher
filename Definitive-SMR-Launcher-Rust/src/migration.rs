use anyhow::{ensure, Context, Result};
use std::{fs, os::windows::fs::MetadataExt, path::Path};

pub fn migrate(old: &Path, target: &Path, progress: &dyn Fn(String)) -> Result<()> {
    if !old.is_dir() {
        return Ok(());
    }
    let old = old.canonicalize()?;
    let target = target.canonicalize()?;
    ensure!(
        !target.starts_with(&old) && !old.starts_with(&target),
        "Choose an installation folder separate from the old AppData folder."
    );
    let lock_path = old.join("cache/launcher.lock");
    fs::create_dir_all(lock_path.parent().unwrap())?;
    let lock = fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(&lock_path)?;
    lock.try_lock()
        .context("Close the old launcher before moving its data")?;

    let backup = tempfile::Builder::new()
        .prefix("migration-backup-")
        .tempdir_in(&target)?;
    let result = (|| -> Result<()> {
        for name in ["config", "maps", "downloads", "voices_data", "cache"] {
            let source = old.join(name);
            if source.is_dir() {
                progress(format!("Moving {name}…"));
                transfer(
                    &source,
                    &target.join(name),
                    &backup.path().join(name),
                    progress,
                )?;
            }
        }
        drop(lock);
        fs::remove_file(&lock_path)?;
        let _ = fs::remove_dir(old.join("cache"));
        for entry in fs::read_dir(&old)? {
            let entry = entry?;
            transfer(
                &entry.path(),
                &backup.path().join(entry.file_name()),
                &backup.path().join("conflicts").join(entry.file_name()),
                progress,
            )?;
        }
        fs::remove_dir(&old)?;
        if let Some(parent) = old.parent().filter(|path| {
            path.file_name()
                .is_some_and(|name| name == "Definitive SMR Launcher")
                && !target.starts_with(path)
        }) {
            for entry in fs::read_dir(parent)? {
                let entry = entry?;
                let destination = backup.path().join("old-appdata").join(entry.file_name());
                transfer(
                    &entry.path(),
                    &destination,
                    &backup
                        .path()
                        .join("old-appdata-conflicts")
                        .join(entry.file_name()),
                    progress,
                )?;
            }
            fs::remove_dir(parent)?;
        }
        Ok(())
    })();
    if fs::read_dir(backup.path())?.next().is_some() {
        let path = backup.keep();
        progress(format!("Preserved conflicting files in {}", path.display()));
    }
    result.context("Move launcher data. Restart the launcher to retry if files were in use")
}

fn transfer(source: &Path, target: &Path, backup: &Path, progress: &dyn Fn(String)) -> Result<()> {
    if source
        .file_name()
        .is_some_and(|name| name == "launcher.lock")
    {
        return Ok(());
    }
    let info = fs::symlink_metadata(source)?;
    ensure!(
        info.file_attributes() & 0x400 == 0,
        "Cannot safely move a linked entry: {}",
        source.display()
    );
    let existing = match fs::symlink_metadata(target) {
        Ok(meta) => Some(meta),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => return Err(e.into()),
    };
    if let Some(meta) = existing {
        if !info.is_dir() || !meta.is_dir() || meta.file_attributes() & 0x400 != 0 {
            return transfer(source, backup, &backup.with_extension("previous"), progress);
        }
    } else {
        fs::create_dir_all(
            target
                .parent()
                .context("Missing migration destination folder")?,
        )?;
        if source.file_name().is_some_and(|name| name != "cache")
            && fs::rename(source, target).is_ok()
        {
            return Ok(());
        }
    }
    if info.is_dir() {
        fs::create_dir_all(target)?;
        for entry in fs::read_dir(source)? {
            let entry = entry?;
            if source.file_name().is_some_and(|name| name == "cache")
                && entry.file_name() == "WebView2"
            {
                transfer(
                    &entry.path(),
                    &backup.join("WebView2"),
                    &backup.join("previous-WebView2"),
                    progress,
                )?;
            } else {
                transfer(
                    &entry.path(),
                    &target.join(entry.file_name()),
                    &backup.join(entry.file_name()),
                    progress,
                )?;
            }
        }
        if fs::read_dir(source)?.next().is_none() {
            fs::remove_dir(source)?;
        }
    } else if info.is_file() {
        progress(format!(
            "Moving {}…",
            source.file_name().unwrap_or_default().to_string_lossy()
        ));
        let mut temp = tempfile::NamedTempFile::new_in(target.parent().unwrap())?;
        std::io::copy(&mut fs::File::open(source)?, &mut temp)?;
        temp.as_file().sync_all()?;
        temp.persist_noclobber(target)?;
        fs::remove_file(source)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn removes_old_data_and_keeps_conflicting_files() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let parent = temp.path().join("Definitive SMR Launcher");
        let old = parent.join("Data");
        let target = temp.path().join("install");
        crate::data::atomic(&old.join("maps/sample/mapInfo.txt"), b"map")?;
        crate::data::atomic(&old.join("config/config.ini"), b"old")?;
        crate::data::atomic(&old.join("cache/WebView2/cache.dat"), b"old webview")?;
        crate::data::atomic(&target.join("config/config.ini"), b"new")?;
        migrate(&old, &target, &|_| {})?;
        assert!(!parent.exists());
        assert_eq!(fs::read(target.join("maps/sample/mapInfo.txt"))?, b"map");
        assert_eq!(fs::read(target.join("config/config.ini"))?, b"new");
        let backup = fs::read_dir(&target)?
            .filter_map(Result::ok)
            .find(|e| {
                e.file_name()
                    .to_string_lossy()
                    .starts_with("migration-backup-")
            })
            .unwrap();
        assert_eq!(fs::read(backup.path().join("config/config.ini"))?, b"old");
        assert!(backup.path().join("cache/WebView2/cache.dat").is_file());
        Ok(())
    }
}
