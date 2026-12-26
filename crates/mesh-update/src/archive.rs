//! Takes the files out of a package.
//!
//! No path in an archive is ever used to write. Known names go to fixed places in the staging folder,
//! and an archive with anything odd in it, such as `..`, links or a second folder, is refused as a whole.

use crate::release::PACKAGE_LIMIT;
use crate::{Platform, UpdateError};
use std::fs::File;
use std::io::{Read, copy};
use std::path::Path;

fn bad(what: impl std::fmt::Display) -> UpdateError {
    UpdateError::BadPackage(what.to_string())
}

/// The programs come first; both have to be there.
pub(crate) fn wanted(platform: Platform) -> [String; 4] {
    let exe = platform.exe;
    [format!("i7mesh{exe}"), format!("i7mesh-mcp{exe}"), "README.txt".into(), "THIRD-PARTY.txt".into()]
}

struct Unpack<'a> {
    root: &'a str,
    wanted: [String; 4],
    to: &'a Path,
    entries: usize,
    /// Bytes that may still be written.
    left: u64,
}

impl Unpack<'_> {
    /// Checks the path of one entry, and writes it if it is one of ours.
    fn entry(&mut self, path: &str, folder: bool, data: &mut dyn Read) -> Result<(), UpdateError> {
        self.entries += 1;
        if self.entries > 1000 {
            return Err(bad("it has too many files"));
        }
        let path = path.strip_suffix('/').filter(|_| folder).unwrap_or(path);
        let odd = |part: &str| matches!(part, "" | "." | "..") || part.contains(['\\', ':', '\0']);
        let mut parts = path.split('/');
        if path.split('/').any(odd) || parts.next() != Some(self.root) {
            return Err(bad(format!("a file in it is called {path:?}")));
        }
        let name = parts.collect::<Vec<_>>().join("/");
        if folder || !self.wanted.contains(&name) {
            return Ok(());
        }
        // Fails for a name that comes twice.
        let mut out = File::create_new(self.to.join(&name)).map_err(|e| bad(format!("{name}: {e}")))?;
        let n = copy(&mut data.take(self.left + 1), &mut out).map_err(|e| bad(format!("{name}: {e}")))?;
        self.left = self.left.checked_sub(n).ok_or_else(|| bad("it is too large"))?;
        // It must be on the disk before it takes the place of a program that works.
        out.sync_all().map_err(|e| UpdateError::Io(e.to_string()))
    }
}

/// Writes the wanted files of the package into the folder `to`.
pub(crate) fn unpack(package: File, platform: Platform, root: &str, to: &Path) -> Result<(), UpdateError> {
    let mut u = Unpack { root, wanted: wanted(platform), to, entries: 0, left: PACKAGE_LIMIT };
    if platform.extension == "zip" {
        let mut zip = zip::ZipArchive::new(package).map_err(bad)?;
        for i in 0..zip.len() {
            let mut f = zip.by_index(i).map_err(bad)?;
            if f.is_symlink() {
                return Err(bad("it has a link"));
            }
            let (name, folder) = (f.name().map_err(bad)?.into_owned(), f.is_dir());
            u.entry(&name, folder, &mut f)?;
        }
    } else {
        let mut tar = tar::Archive::new(flate2::read::GzDecoder::new(package).take(2 * PACKAGE_LIMIT));
        for f in tar.entries().map_err(bad)? {
            let mut f = f.map_err(bad)?;
            let kind = f.header().entry_type();
            if !kind.is_file() && !kind.is_dir() {
                return Err(bad("it has a link or something else that is no file"));
            }
            let name = String::from_utf8(f.path_bytes().into_owned()).map_err(bad)?;
            u.entry(&name, kind.is_dir(), &mut f)?;
        }
    }
    match u.wanted[..2].iter().find(|n| !to.join(n).is_file()) {
        Some(n) => Err(bad(format!("{n} is not in it"))),
        None => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Seek, Write};

    const ROOT: &str = "i7mesh-0.1.7-x";

    fn tar_of(files: &[(&str, &str)]) -> File {
        let mut b = tar::Builder::new(flate2::write::GzEncoder::new(tempfile::tempfile().unwrap(), Default::default()));
        for (name, text) in files {
            let mut h = tar::Header::new_gnu();
            // Written by hand: the library refuses such names itself.
            h.as_old_mut().name[..name.len()].copy_from_slice(name.as_bytes());
            h.set_size(text.len() as u64);
            h.set_mode(0o644);
            if let Some(to) = text.strip_prefix("link:") {
                h.set_entry_type(tar::EntryType::Symlink);
                h.set_link_name(to).unwrap();
                h.set_size(0);
            }
            h.set_cksum();
            b.append(&h, if text.starts_with("link:") { &[][..] } else { text.as_bytes() }).unwrap();
        }
        let mut f = b.into_inner().unwrap().finish().unwrap();
        f.rewind().unwrap();
        f
    }

    fn zip_of(files: &[(&str, &str)]) -> File {
        let mut z = zip::ZipWriter::new(tempfile::tempfile().unwrap());
        let options = zip::write::SimpleFileOptions::default();
        for (name, text) in files {
            match text.strip_prefix("link:") {
                Some(to) => z.add_symlink(*name, to, options).unwrap(),
                None => {
                    z.start_file(*name, options).unwrap();
                    z.write_all(text.as_bytes()).unwrap();
                }
            }
        }
        let mut f = z.finish().unwrap();
        f.rewind().unwrap();
        f
    }

    #[test]
    fn only_the_known_files_come_out_and_only_into_the_folder() {
        for p in [Platform::LINUX, Platform::WINDOWS] {
            let pack = if p == Platform::LINUX { tar_of } else { zip_of };
            let [main, mcp, _, _] = wanted(p).map(|n| format!("{ROOT}/{n}"));
            let good = [(main.as_str(), "main"), (mcp.as_str(), "mcp")];
            let dir = tempfile::tempdir().unwrap();
            let more = [("i7mesh-0.1.7-x/README.txt", "read"), ("i7mesh-0.1.7-x/docs/i7mesh", "other")];
            unpack(pack(&[&good[..], &more].concat()), p, ROOT, dir.path()).unwrap();
            let mut names: Vec<_> =
                std::fs::read_dir(dir.path()).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
            names.sort();
            let mut expected = vec!["README.txt".to_owned(), format!("i7mesh{}", p.exe), format!("i7mesh-mcp{}", p.exe)];
            expected.sort();
            assert_eq!(names, expected);

            for evil in [
                ("../evil", "x"),
                ("/tmp/evil", "x"),
                ("i7mesh-0.1.7-x/../../evil", "x"),
                ("i7mesh-0.1.7-x/..\\evil", "x"),
                ("C:\\evil", "x"),
                ("i7mesh-0.1.7-x/C:evil", "x"),
                ("i7mesh-0.1.7-x//evil", "x"),
                ("other/i7mesh", "x"),
                ("i7mesh-0.1.7-x/README.txt", "link:/etc/passwd"),
            ] {
                let outer = tempfile::tempdir().unwrap();
                let dir = outer.path().join("a/b");
                std::fs::create_dir_all(&dir).unwrap();
                let r = unpack(pack(&[&good[..], &[evil]].concat()), p, ROOT, &dir);
                assert!(matches!(r, Err(UpdateError::BadPackage(_))), "{evil:?}: {r:?}");
                assert_eq!(std::fs::read_dir(outer.path()).unwrap().count(), 1, "{evil:?}");
                assert_eq!(std::fs::read_dir(outer.path().join("a")).unwrap().count(), 1, "{evil:?}");
            }
        }
    }

    #[test]
    fn what_is_not_a_package_is_refused() {
        for p in [Platform::LINUX, Platform::WINDOWS] {
            let pack = if p == Platform::LINUX { tar_of } else { zip_of };
            let [main, mcp, _, _] = wanted(p).map(|n| format!("{ROOT}/{n}"));
            let refused = |f: File| {
                let dir = tempfile::tempdir().unwrap();
                matches!(unpack(f, p, ROOT, dir.path()), Err(UpdateError::BadPackage(_)))
            };
            assert!(refused(pack(&[(&main, "main")])), "one program is missing");
            if p == Platform::LINUX {
                assert!(refused(pack(&[(&main, "main"), (&mcp, "mcp"), (&main, "again")])));
            }
            let mut junk = tempfile::tempfile().unwrap();
            junk.write_all(b"<html>not found</html>").unwrap();
            junk.rewind().unwrap();
            assert!(refused(junk));
        }
    }
}
