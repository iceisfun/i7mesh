//! Replacing a file so that either the old or the complete new content is there, also after a crash.

use crate::StoreError;
use std::fs::{self, File};
use std::io;
use std::path::Path;

/// Lets `write` fill a temporary file beside `path`, flushes it and renames it over `path`. When
/// anything fails the temporary file is removed and `path` is as it was.
///
/// A symbolic link is followed, so the link itself survives. Permissions of an existing file are
/// kept; a file marked read-only is refused although a rename could replace it.
pub(crate) fn replace<T>(path: &Path, write: impl FnOnce(&Path) -> Result<T, StoreError>) -> Result<T, StoreError> {
    let err = StoreError::io(path);
    let is_link = fs::symlink_metadata(path).is_ok_and(|m| m.file_type().is_symlink());
    let target = if is_link { fs::canonicalize(path).map_err(&err)? } else { std::path::absolute(path).map_err(&err)? };
    let old = match fs::metadata(&target) {
        Ok(m) if !m.is_file() => return Err(err(io::Error::other("this is not a regular file"))),
        Ok(m) if m.permissions().readonly() => {
            return Err(err(io::Error::new(io::ErrorKind::PermissionDenied, "the file is read-only")));
        }
        Ok(m) => Some(m.permissions()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => None,
        Err(e) => return Err(err(e)),
    };
    let dir = target.parent().ok_or_else(|| err(io::Error::other("the path has no directory")))?;

    let mut builder = tempfile::Builder::new();
    builder.prefix(".i7mesh-").suffix(".tmp");
    #[cfg(unix)]
    {
        // Reduced by the umask, like any newly created file.
        use std::os::unix::fs::PermissionsExt;
        builder.permissions(fs::Permissions::from_mode(0o666));
    }
    // The handle is closed so that `write` may open the path in its own way.
    let tmp = builder.tempfile_in(dir).map_err(&err)?.into_temp_path();
    let out = write(&tmp)?;
    if let Some(p) = old {
        fs::set_permissions(&tmp, p).map_err(&err)?;
    }
    File::options().write(true).open(&tmp).and_then(|f| f.sync_all()).map_err(&err)?;
    tmp.persist(&target).map_err(|e| err(e.error))?;
    // Makes the rename itself durable. The new content is in place already, so a file system that
    // cannot do this is not a failed save.
    #[cfg(unix)]
    let _ = File::open(dir).and_then(|d| d.sync_all());
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entries(dir: &Path) -> usize {
        fs::read_dir(dir).unwrap().count()
    }

    #[test]
    fn a_failed_write_leaves_the_old_file_and_no_litter() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a");
        fs::write(&path, "old").unwrap();
        let r: Result<(), _> = replace(&path, |tmp| {
            fs::write(tmp, "half").unwrap();
            Err(StoreError::CannotSave("stop".into()))
        });
        assert!(r.is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), "old");
        assert_eq!(entries(dir.path()), 1);
        replace(&path, |tmp| fs::write(tmp, "new").map_err(StoreError::io(tmp))).unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), "new");
        assert_eq!(entries(dir.path()), 1);
        assert!(replace(dir.path(), |_| Ok(())).is_err(), "a directory is not replaced");
    }

    #[cfg(unix)]
    #[test]
    fn links_modes_and_read_only_files_are_respected() {
        use std::os::unix::fs::{PermissionsExt, symlink};
        let dir = tempfile::tempdir().unwrap();
        let (file, link) = (dir.path().join("file"), dir.path().join("link"));
        fs::write(&file, "old").unwrap();
        fs::set_permissions(&file, fs::Permissions::from_mode(0o640)).unwrap();
        symlink(&file, &link).unwrap();
        let write = |tmp: &Path| fs::write(tmp, "new").map_err(StoreError::io(tmp));
        replace(&link, write).unwrap();
        assert!(fs::symlink_metadata(&link).unwrap().is_symlink());
        assert_eq!(fs::read_to_string(&file).unwrap(), "new");
        assert_eq!(fs::metadata(&file).unwrap().permissions().mode() & 0o777, 0o640);
        fs::set_permissions(&file, fs::Permissions::from_mode(0o444)).unwrap();
        assert!(replace(&file, write).is_err());
    }
}
