//! A server on this machine that answers like the release pages of GitHub, and packages for it.
//! The tests of `mesh-app` use it as well.
#![allow(dead_code, reason = "each test program uses a part of this")]

use mesh_update::{Platform, Setup, Source, State, Updater, Version};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

#[derive(Clone, Debug)]
pub enum Answer {
    Body(Vec<u8>),
    /// Ends in the middle.
    Cut(Vec<u8>),
    /// Sends half and then nothing more.
    Hang(Vec<u8>),
    Redirect(String),
    Status(u16),
}

#[derive(Default)]
struct Shared {
    answers: HashMap<String, Answer>,
    asked: Vec<String>,
}

pub struct Server {
    pub port: u16,
    shared: Arc<Mutex<Shared>>,
}

impl Server {
    /// Nothing is released yet.
    pub fn new() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let shared = Arc::<Mutex<Shared>>::default();
        let of = shared.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let of = of.clone();
                std::thread::spawn(move || drop(answer(stream, &of)));
            }
        });
        Server { port, shared }
    }

    pub fn source(&self) -> Source {
        Source::local(self.port)
    }
    pub fn set(&self, path: &str, a: Answer) {
        self.shared.lock().unwrap().answers.insert(path.to_owned(), a);
    }
    /// The paths that were asked for so far.
    pub fn asked(&self) -> Vec<String> {
        self.shared.lock().unwrap().asked.clone()
    }

    /// Releases a package, with redirects like GitHub's. Returns the path its bytes come from.
    pub fn release(&self, p: Platform, version: &str, package: &[u8]) -> String {
        let name = format!("i7mesh-{version}-{}.{}", p.name, p.extension);
        let list = format!("{}  {name}\n{}  i7mesh-{version}-other.zip\n", hex(package), hex(b"other"));
        let blob = format!("/blob/{name}");
        self.set("/releases/latest/download/SHA256SUMS", Answer::Redirect(format!("/releases/download/v{version}/SHA256SUMS")));
        self.set(&format!("/releases/download/v{version}/SHA256SUMS"), Answer::Body(list.into()));
        self.set(&format!("/releases/download/v{version}/{name}"), Answer::Redirect(blob.clone()));
        self.set(&blob, Answer::Body(package.to_owned()));
        blob
    }
}

fn hex(data: &[u8]) -> String {
    Sha256::digest(data).iter().map(|b| format!("{b:02x}")).collect()
}

fn answer(mut stream: TcpStream, shared: &Mutex<Shared>) -> std::io::Result<()> {
    let mut lines = BufReader::new(stream.try_clone()?).lines();
    let first = lines.next().transpose()?.unwrap_or_default();
    while lines.next().transpose()?.is_some_and(|l| !l.is_empty()) {}
    let path = first.split(' ').nth(1).unwrap_or_default().to_owned();
    let answer = {
        let mut s = shared.lock().unwrap();
        s.asked.push(path.clone());
        s.answers.get(&path).cloned().unwrap_or(Answer::Status(404))
    };
    let head = |status: &str, more: &str, n: usize| {
        format!("HTTP/1.1 {status}\r\n{more}Content-Length: {n}\r\nConnection: close\r\n\r\n")
    };
    match answer {
        Answer::Body(b) => {
            stream.write_all(head("200 OK", "", b.len()).as_bytes())?;
            stream.write_all(&b)
        }
        Answer::Cut(b) | Answer::Hang(b) if b.is_empty() => stream.write_all(head("200 OK", "", 10).as_bytes()),
        Answer::Cut(b) => {
            stream.write_all(head("200 OK", "", b.len()).as_bytes())?;
            stream.write_all(&b[..b.len() / 2])
        }
        Answer::Hang(b) => {
            stream.write_all(head("200 OK", "", b.len()).as_bytes())?;
            stream.write_all(&b[..b.len() / 2])?;
            std::thread::sleep(Duration::from_secs(60));
            Ok(())
        }
        Answer::Redirect(to) => stream.write_all(head("302 Found", &format!("Location: {to}\r\n"), 0).as_bytes()),
        Answer::Status(s) => stream.write_all(head(&format!("{s} No"), "", 0).as_bytes()),
    }
}

/// The names of both programs, `i7mesh` first.
pub fn programs(p: Platform) -> [String; 2] {
    ["i7mesh", "i7mesh-mcp"].map(|n| format!("{n}{}", p.exe))
}

/// Programs that say this version when [`said`] asks them.
pub fn good(p: Platform, version: &str) -> Vec<(String, String)> {
    let root = format!("i7mesh-{version}-{}", p.name);
    let mut files: Vec<_> = programs(p)
        .iter()
        .map(|n| (format!("{root}/{n}"), format!("#!/bin/sh\necho {} {version}\n", n.trim_end_matches(p.exe))))
        .collect();
    files.push((format!("{root}/README.txt"), format!("i7mesh {version}")));
    files.push((format!("{root}/THIRD-PARTY.txt"), format!("i7mesh contains {version}")));
    files
}

pub fn pack(p: Platform, files: &[(String, String)]) -> Vec<u8> {
    if p.extension == "zip" {
        let mut z = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        for (name, text) in files {
            z.start_file(name.as_str(), zip::write::SimpleFileOptions::default()).unwrap();
            z.write_all(text.as_bytes()).unwrap();
        }
        return z.finish().unwrap().into_inner();
    }
    let mut b = tar::Builder::new(flate2::write::GzEncoder::new(Vec::new(), Default::default()));
    for (name, text) in files {
        let mut h = tar::Header::new_gnu();
        // Written by hand: the library refuses names like "../x" itself.
        h.as_old_mut().name[..name.len()].copy_from_slice(name.as_bytes());
        h.set_size(text.len() as u64);
        h.set_mode(0o644);
        h.set_cksum();
        b.append(&h, text.as_bytes()).unwrap();
    }
    b.into_inner().unwrap().finish().unwrap()
}

/// Reads what a program from [`good`] would say, on any system.
pub fn said(program: &Path) -> Result<String, String> {
    let text = std::fs::read_to_string(program).map_err(|e| e.to_string())?;
    text.trim().strip_prefix("#!/bin/sh\necho ").map(str::to_owned).ok_or_else(|| "it crashes".into())
}

/// A folder with version 0.1.5 in it, and an updater for it.
pub struct Installed {
    pub dir: tempfile::TempDir,
    pub platform: Platform,
}

impl Installed {
    pub fn new(platform: Platform) -> Self {
        let dir = tempfile::tempdir().unwrap();
        for (name, text) in good(platform, "0.1.5") {
            std::fs::write(dir.path().join(name.rsplit('/').next().unwrap()), text).unwrap();
        }
        Installed { dir, platform }
    }
    pub fn program(&self) -> PathBuf {
        self.dir.path().join(&programs(self.platform)[0])
    }
    pub fn updater(&self, source: Source) -> Updater {
        let current = Version::parse("0.1.5");
        Updater::new(Setup { source, platform: Some(self.platform), current, program: self.program(), ask: said })
    }
    /// What the programs say, `i7mesh` first.
    pub fn versions(&self) -> [String; 2] {
        programs(self.platform).map(|n| said(&self.dir.path().join(n)).unwrap().rsplit(' ').next().unwrap().to_owned())
    }
    /// Names of all files and folders.
    pub fn files(&self) -> Vec<String> {
        let mut all: Vec<_> =
            std::fs::read_dir(self.dir.path()).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
        all.sort();
        all
    }
}

pub fn wait(u: &mut Updater) -> State {
    let until = Instant::now() + Duration::from_secs(30);
    while u.is_busy() {
        u.poll();
        assert!(Instant::now() < until, "{:?} takes too long", u.state());
        std::thread::sleep(Duration::from_millis(5));
    }
    u.state().clone()
}
