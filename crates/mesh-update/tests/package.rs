//! Installs a package as `scripts/package.py` makes it, with its real programs, over programs that are
//! running. The release workflow does this on both systems before anything is published:
//!
//! ```sh
//! I7MESH_PACKAGES=$PWD/target/dist cargo test -p mesh-update --test package -- --ignored
//! ```

mod common;

use common::*;
use mesh_update::{Platform, Setup, State, Updater, Version, ask_version, clean_up};
use std::path::Path;
use std::process::{Child, Command, Stdio};

/// It waits for its standard input.
fn start(program: &Path) -> Child {
    let mut c = Command::new(program);
    c.stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::null()).spawn().unwrap()
}

#[test]
#[ignore = "needs a package"]
fn a_package_installs_over_programs_that_run() {
    let p = Platform::of_this_program().expect("a platform with packages");
    let packages = std::env::var("I7MESH_PACKAGES").expect("I7MESH_PACKAGES names the folder with the package");
    let end = format!("-{}.{}", p.name, p.extension);
    let names = std::fs::read_dir(packages).unwrap().map(|e| e.unwrap().path());
    let mut found: Vec<_> = names
        .filter_map(|f| {
            let name = f.file_name()?.to_str()?.strip_prefix("i7mesh-")?.strip_suffix(&end)?.to_owned();
            Some((Version::parse(&name)?, f))
        })
        .collect();
    found.sort();
    let (version, package) = found.pop().expect("a package with a build number for this platform");
    let server = Server::new();
    server.release(p, &version.to_string(), &std::fs::read(package).unwrap());

    // The first time over nothing but texts, which also gives programs to run.
    let installed = Installed::new(p);
    let mut u = Updater::new(Setup { ask: ask_version, ..installed.updater(server.source()).setup().clone() });
    // The version of the package may be a small one.
    let mut update = |current: Version| {
        u = Updater::new(Setup { current: Some(current), ..u.setup().clone() });
        u.check(false);
        assert_eq!(wait(&mut u), State::Available);
        u.install().unwrap();
        assert_eq!(wait(&mut u), State::Installed);
    };
    #[cfg(unix)]
    for n in programs(p) {
        let mode = std::os::unix::fs::PermissionsExt::from_mode(0o755);
        std::fs::set_permissions(installed.dir.path().join(n), mode).unwrap();
    }
    update(Version(0, 0, 1));
    let [main, mcp] = programs(p).map(|n| installed.dir.path().join(n));
    let says = |name: &str| Ok(format!("{name} {version}"));
    assert_eq!((ask_version(&main), ask_version(&mcp)), (says("i7mesh"), says("i7mesh-mcp")));

    // Now over programs that run. The server needs no graphics, so it plays the part of i7mesh as well.
    std::fs::copy(&mcp, &main).unwrap();
    let mut running = [start(&main), start(&mcp)];
    update(Version(0, 0, 2));
    assert_eq!((ask_version(&main), ask_version(&mcp)), (says("i7mesh"), says("i7mesh-mcp")));
    for r in &mut running {
        assert_eq!(r.try_wait().unwrap(), None, "what runs goes on running");
        drop(r.stdin.take());
        assert!(r.wait().unwrap().success());
    }
    let old = installed.files().iter().filter(|f| f.contains(".old-")).count();
    println!("{old} old programs had to stay until they ended");
    clean_up(&main);
    let mut left: Vec<_> = programs(p).into();
    left.extend(["README.txt".to_owned(), "THIRD-PARTY.txt".into()]);
    left.sort();
    assert_eq!(installed.files(), left);
}
