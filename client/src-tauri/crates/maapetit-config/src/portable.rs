//! One-time Windows import. Never run a legacy executable or merge two profiles.
use std::fs;
use std::io;
use std::os::windows::fs::MetadataExt;
use std::path::Path;
use std::time::SystemTime;

const MAIN: &str = "mxu-MaaPetit.json";

fn regular(path: &Path) -> io::Result<Option<fs::Metadata>> {
    match fs::symlink_metadata(path) {
        Ok(m) if m.file_attributes() & 0x400 == 0 => Ok(Some(m)), // no reparse points
        Ok(_) => Ok(None),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

fn valid_config(dir: &Path) -> io::Result<Option<SystemTime>> {
    if !regular(dir)?.is_some_and(|m| m.is_dir()) {
        return Ok(None);
    }
    let path = dir.join(MAIN);
    let Some(meta) = regular(&path)?.filter(|m| m.is_file()) else {
        return Ok(None);
    };
    if serde_json::from_slice(&fs::read(path)?)
        .is_ok_and(|v| super::app_config::is_valid_mxu_config(&v))
    {
        return meta.modified().map(Some);
    }
    Ok(None)
}

fn copy_tree(source: &Path, target: &Path) -> io::Result<()> {
    for entry in fs::read_dir(source)? {
        let entry = entry?;
        let path = entry.path();
        let Some(meta) = regular(&path)? else { continue };
        let dest = target.join(entry.file_name());
        if meta.is_dir() {
            fs::create_dir(&dest)?;
            copy_tree(&path, &dest)?;
        } else if meta.is_file() && entry.file_name() != "host.lock" && !path.extension().is_some_and(|x| x == "tmp") {
            // Fresh files inherit the user's profile permissions, not the old ACL.
            io::copy(&mut fs::File::open(path)?, &mut fs::File::create_new(dest)?)?;
        }
    }
    Ok(())
}

/// Called after desktop single-instance acquisition, before the config writer
/// creates config/host.lock. The directory rename publishes a complete copy.
pub fn import_portable_config(
    base: &Path,
    data: &Path,
    confirm: impl FnOnce(&Path) -> bool,
) -> io::Result<()> {
    let dest = data.join("config");
    if dest.try_exists()? || base == data {
        return Ok(());
    }
    let mut source = base.join("config");
    if valid_config(&source)?.is_none() {
        let Some(parent) = base.parent() else { return Ok(()) };
        let mut newest = None;
        // Some read-only installations cannot enumerate the parent directory.
        let Ok(entries) = fs::read_dir(parent) else { return Ok(()) };
        for entry in entries.flatten() {
            let dir = entry.path();
            let name = entry.file_name();
            let Some(tag) = name.to_str().and_then(|s| s.strip_prefix("MaaPetit-Offline-"))
                .and_then(|s| s.strip_suffix("-win64")) else { continue };
            if !(7..=40).contains(&tag.len()) || !tag.bytes().all(|b| b.is_ascii_hexdigit())
                || dir == base || !matches!(regular(&dir), Ok(Some(m)) if m.is_dir())
                || !matches!(regular(&dir.join("MaaPetit.exe")), Ok(Some(m)) if m.is_file())
            {
                continue;
            }
            let candidate = dir.join("config");
            if let Ok(Some(time)) = valid_config(&candidate) {
                if newest.is_none_or(|old| time > old) {
                    newest = Some(time);
                    source = candidate;
                }
            }
        }
        if newest.is_none() || !confirm(&source) {
            return Ok(());
        }
    }
    fs::create_dir_all(data)?;
    let stage = data.join(format!(".import-{}", std::process::id()));
    fs::create_dir(&stage)?;
    let result = (|| {
        copy_tree(&source, &stage)?;
        if valid_config(&stage)?.is_none() {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "旧版配置已变更，请退出旧版后重试"));
        }
        fs::rename(&stage, dest)
    })();
    if result.is_err() {
        let _ = fs::remove_dir_all(stage);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn upgrade_preserves_original_and_never_overwrites_profile() -> io::Result<()> {
        let root = std::env::temp_dir().join(format!("profile-{}", std::process::id()));
        fs::create_dir(&root)?;
        let base = root.join("new");
        let data = root.join("profile");
        let old = root.join("MaaPetit-Offline-123abcd-win64");
        let source = old.join("config");
        let dest = data.join("config");
        fs::create_dir(&base)?;
        fs::create_dir_all(source.join("routes"))?;
        fs::write(old.join("MaaPetit.exe"), "")?;
        fs::write(source.join("host.lock"), "")?;
        fs::write(source.join("routes/a.json"), "{}")?;
        fs::write(source.join(MAIN), "broken")?;
        import_portable_config(&base, &data, |_| panic!("invalid source"))?;
        let config = r#"{"version":"1","instances":[],"settings":{}}"#;
        fs::write(source.join(MAIN), config)?;
        import_portable_config(&base, &data, |_| false)?;
        assert!(!dest.exists());
        import_portable_config(&base, &data, |path| path == source)?;
        assert_eq!(fs::read_to_string(dest.join(MAIN))?, config);
        assert!(dest.join("routes/a.json").is_file());
        assert!(!dest.join("host.lock").exists());
        fs::write(dest.join(MAIN), "newer")?;
        import_portable_config(&old, &data, |_| panic!("already imported"))?;
        assert_eq!(fs::read_to_string(dest.join(MAIN))?, "newer");
        assert_eq!(fs::read_to_string(source.join(MAIN))?, config);
        import_portable_config(&old, &root.join("second"), |_| panic!("local copy"))?;
        assert_eq!(fs::read_to_string(root.join("second/config").join(MAIN))?, config);
        fs::remove_dir_all(root)
    }
}
