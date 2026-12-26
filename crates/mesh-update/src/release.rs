//! What is released, and how to get it.

use crate::{REPOSITORY, UpdateError};
use std::fmt;
use std::io::Read;
use std::time::Duration;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Version(pub u32, pub u32, pub u32);

impl Version {
    /// Three plain numbers and nothing else: the text goes into file names and addresses.
    pub fn parse(text: &str) -> Option<Self> {
        let mut parts = text.split('.').map(|p| {
            let plain = !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()) && (p == "0" || !p.starts_with('0'));
            p.parse().ok().filter(|_| plain)
        });
        let v = Version(parts.next()??, parts.next()??, parts.next()??);
        parts.next().is_none().then_some(v)
    }

    /// `None` in a development build.
    pub fn of_this_program() -> Option<Self> {
        mesh_control::BUILD.and_then(|_| Self::parse(mesh_control::version()))
    }
}

impl fmt::Display for Version {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}.{}.{}", self.0, self.1, self.2)
    }
}

/// A kind of package.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Platform {
    pub name: &'static str,
    pub extension: &'static str,
    /// `.exe` or nothing.
    pub exe: &'static str,
}

impl Platform {
    pub const WINDOWS: Platform = Platform { name: "windows-x64", extension: "zip", exe: ".exe" };
    pub const LINUX: Platform = Platform { name: "linux-x64", extension: "tar.gz", exe: "" };

    /// `None` where nothing is released for.
    pub fn of_this_program() -> Option<Self> {
        if !cfg!(target_arch = "x86_64") {
            None
        } else if cfg!(windows) {
            Some(Self::WINDOWS)
        } else if cfg!(target_os = "linux") {
            Some(Self::LINUX)
        } else {
            None
        }
    }

    /// The name of the package without its extension. The folder in it is called the same.
    pub fn package(&self, v: Version) -> String {
        format!("i7mesh-{v}-{}", self.name)
    }
}

/// The package of one version for one platform.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Release {
    pub version: Version,
    pub file: String,
    pub sha256: [u8; 32],
}

impl Release {
    /// Its page, for people.
    pub fn page(&self) -> String {
        format!("{REPOSITORY}/releases/tag/v{}", self.version)
    }

    /// Reads `SHA256SUMS`: a checksum, two spaces and a name on each line.
    fn find(list: &str, platform: Platform) -> Result<Self, UpdateError> {
        let mut found = None;
        for line in list.lines().filter(|l| !l.trim().is_empty()) {
            let (sum, name) = line.split_once(' ').ok_or_else(|| UpdateError::BadList("a line without a name".into()))?;
            let name = name.trim_start_matches([' ', '*']).trim_end();
            let rest = name.strip_prefix("i7mesh-").and_then(|n| n.strip_suffix(platform.extension)?.strip_suffix('.'));
            let version = rest.and_then(|n| n.strip_suffix(platform.name)?.strip_suffix('-')).and_then(Version::parse);
            let Some(version) = version else { continue };
            let sha256 = parse_sum(sum).ok_or_else(|| UpdateError::BadList("a checksum is not one".into()))?;
            if found.replace(Release { version, file: name.to_owned(), sha256 }).is_some() {
                return Err(UpdateError::BadList("two packages for one platform".into()));
            }
        }
        found.ok_or(UpdateError::NoPackage)
    }
}

fn parse_sum(hex: &str) -> Option<[u8; 32]> {
    if hex.len() != 64 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let mut out = [0; 32];
    for (i, o) in out.iter_mut().enumerate() {
        *o = u8::from_str_radix(&hex[2 * i..2 * i + 2], 16).ok()?;
    }
    Some(out)
}

/// The server. Only code can choose another one than GitHub, and then only one on this machine: neither
/// the settings nor, in a release build, the environment have a say in it.
#[derive(Clone, Debug)]
pub struct Source {
    base: String,
    local: bool,
}

const LIST_LIMIT: u64 = 64 * 1024;
/// Far more than a package has.
pub(crate) const PACKAGE_LIMIT: u64 = 512 * 1024 * 1024;

impl Source {
    pub fn github() -> Self {
        Source { base: format!("{REPOSITORY}/releases"), local: false }
    }

    /// For tests: a server on this machine.
    pub fn local(port: u16) -> Self {
        Source { base: format!("http://127.0.0.1:{port}/releases"), local: true }
    }

    /// GitHub. A debug build, which is never released, can be pointed at a server on this machine, so
    /// that whole programs can be tested.
    pub fn of_this_program() -> Self {
        #[cfg(debug_assertions)]
        if let Some(port) = std::env::var("I7MESH_TEST_RELEASE_PORT").ok().and_then(|p| p.parse().ok()) {
            return Self::local(port);
        }
        Self::github()
    }

    fn get(&self, url: &str, whole: Duration) -> Result<ureq::http::Response<ureq::Body>, UpdateError> {
        let config = ureq::Agent::config_builder()
            // Redirects included.
            .https_only(!self.local)
            .http_status_as_error(false)
            .max_redirects(5)
            .timeout_connect(Some(Duration::from_secs(15)))
            .timeout_recv_response(Some(Duration::from_secs(20)))
            .timeout_global(Some(whole))
            .user_agent(format!("i7mesh/{}", mesh_control::version()));
        // A proxy for the network has no business with a server on this machine.
        let config = if self.local { config.proxy(None) } else { config };
        let agent = ureq::Agent::new_with_config(config.build());
        let r = agent.get(url).call().map_err(|e| UpdateError::Offline(e.to_string()))?;
        match r.status().as_u16() {
            200 => Ok(r),
            404 => Err(UpdateError::NoRelease),
            403 | 429 => Err(UpdateError::Busy),
            s => Err(UpdateError::Status(s)),
        }
    }

    /// The newest release. Takes a while: not for the thread of the interface.
    pub fn latest(&self, platform: Platform) -> Result<Release, UpdateError> {
        let mut r = self.get(&format!("{}/latest/download/SHA256SUMS", self.base), Duration::from_secs(30))?;
        let mut text = String::new();
        let mut body = r.body_mut().as_reader().take(LIST_LIMIT + 1);
        body.read_to_string(&mut text).map_err(|e| match e.kind() {
            std::io::ErrorKind::InvalidData => UpdateError::BadList("it is not text".into()),
            _ => UpdateError::Offline(e.to_string()),
        })?;
        if text.len() as u64 > LIST_LIMIT {
            return Err(UpdateError::BadList("it is too long".into()));
        }
        Release::find(&text, platform)
    }

    /// The package as a stream, with its size if the server tells.
    pub(crate) fn download(&self, r: &Release) -> Result<(Option<u64>, impl Read + use<>), UpdateError> {
        let url = format!("{}/download/v{}/{}", self.base, r.version, r.file);
        let r = self.get(&url, Duration::from_secs(3600)).map_err(|e| match e {
            UpdateError::NoRelease => UpdateError::Status(404),
            e => e,
        });
        let body = r?.into_body();
        Ok((body.content_length(), body.into_reader()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_are_three_plain_numbers() {
        assert_eq!(Version::parse("0.1.57"), Some(Version(0, 1, 57)));
        assert!(Version(0, 1, 10) > Version(0, 1, 9) && Version(0, 2, 1) > Version(0, 1, 900));
        for bad in ["", "0.1", "0.1.2.3", "0.1.+5", "0.1.05", "0.1.5-dev", "0.1. 5", "0.1.99999999999", "../0.1.2"] {
            assert_eq!(Version::parse(bad), None, "{bad}");
        }
    }

    #[test]
    fn the_list_names_the_package_of_each_platform() {
        let (a, b) = ("ab".repeat(32), "CD".repeat(32));
        let list = format!("{a}  i7mesh-0.1.7-linux-x64.tar.gz\n{b} *i7mesh-0.1.7-windows-x64.zip\r\n{a}  notes.txt\n");
        let of = |list: &str, p| Release::find(list, p);
        let linux = of(&list, Platform::LINUX).unwrap();
        assert_eq!((linux.version, linux.sha256), (Version(0, 1, 7), [0xab; 32]));
        let windows = of(&list, Platform::WINDOWS).unwrap();
        assert_eq!((windows.file.as_str(), windows.sha256), ("i7mesh-0.1.7-windows-x64.zip", [0xcd; 32]));
        assert_eq!(of("", Platform::LINUX), Err(UpdateError::NoPackage));
        assert_eq!(of(&format!("{a}  i7mesh-0.1.7/../x-linux-x64.tar.gz"), Platform::LINUX), Err(UpdateError::NoPackage));
        for bad in ["<html>".to_owned(), format!("{list}{list}"), "12 i7mesh-0.1.7-linux-x64.tar.gz".into()] {
            assert!(matches!(of(&bad, Platform::LINUX), Err(UpdateError::BadList(_))), "{bad}");
        }
    }
}
