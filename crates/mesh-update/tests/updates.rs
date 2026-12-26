//! Whole updates from a release server on this machine, for the packages of both platforms.

mod common;

use common::*;
use mesh_update::{Platform, Setup, Source, State, UpdateError, Updater};

const BOTH: [Platform; 2] = [Platform::LINUX, Platform::WINDOWS];
const LIST: &str = "/releases/latest/download/SHA256SUMS";

type Files = Vec<(String, String)>;
type Expected = fn(&UpdateError) -> bool;

#[test]
fn a_newer_release_replaces_both_programs() {
    for p in BOTH {
        let (server, installed) = (Server::new(), Installed::new(p));
        // Not ours, although it has the name of a file in the package.
        std::fs::write(installed.dir.path().join("README.txt"), "My notes").unwrap();
        #[cfg(unix)]
        std::fs::set_permissions(installed.program(), std::os::unix::fs::PermissionsExt::from_mode(0o750)).unwrap();
        let before = installed.files();
        server.release(p, "0.1.12", &pack(p, &good(p, "0.1.12")));
        let mut u = installed.updater(server.source());
        assert!(u.install().unwrap_err().contains("Check for updates"));
        u.check(true);
        assert_eq!(wait(&mut u), State::Available);
        assert_eq!(installed.versions(), ["0.1.5", "0.1.5"], "nothing happens unasked");
        u.install().unwrap();
        assert_eq!(wait(&mut u), State::Installed);
        assert_eq!((installed.versions(), installed.files()), (["0.1.12".into(), "0.1.12".into()], before));
        let text = |n: &str| std::fs::read_to_string(installed.dir.path().join(n)).unwrap();
        assert_eq!((text("README.txt").as_str(), text("THIRD-PARTY.txt").as_str()), ("My notes", "i7mesh contains 0.1.12"));
        assert!(u.install().unwrap_err().contains("restart"));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(installed.program()).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o750, "as the old one was");
        }
    }
}

/// The real way to ask a program, with programs that really run.
#[cfg(unix)]
#[test]
fn the_new_programs_are_tried_before_they_are_used() {
    use std::os::unix::fs::PermissionsExt;
    let p = Platform::LINUX;
    let (server, installed) = (Server::new(), Installed::new(p));
    std::fs::set_permissions(installed.program(), std::fs::Permissions::from_mode(0o700)).unwrap();
    let setup = Setup { ask: mesh_update::ask_version, ..installed.updater(server.source()).setup().clone() };
    let mut u = Updater::new(setup);
    let mut files = good(p, "0.1.6");
    files[0].1 = "#!/bin/sh\nkill -SEGV $$\n".into();
    server.release(p, "0.1.6", &pack(p, &files));
    u.check(false);
    wait(&mut u);
    u.install().unwrap();
    assert!(matches!(wait(&mut u), State::Failed(UpdateError::DoesNotRun(_))), "{:?}", u.state());
    assert_eq!(mesh_update::ask_version(&installed.program()).unwrap(), "i7mesh 0.1.5");

    server.release(p, "0.1.7", &pack(p, &good(p, "0.1.7")));
    u.check(false);
    wait(&mut u);
    u.install().unwrap();
    assert_eq!(wait(&mut u), State::Installed);
    assert_eq!(mesh_update::ask_version(&installed.program()).unwrap(), "i7mesh 0.1.7");
}

#[test]
fn a_bad_download_leaves_everything_as_it_was() {
    for p in BOTH {
        let v = "0.1.6";
        let whole = pack(p, &good(p, v));
        let with = |f: &dyn Fn(&mut Files)| {
            let mut files = good(p, v);
            f(&mut files);
            pack(p, &files)
        };
        let evil = with(&|f| f.push(("../../evil".into(), "x".into())));
        let other = with(&|f| f[0].1 = f[0].1.replace(v, "0.1.4"));
        let broken = with(&|f| f[1].1 = "MZ".into());
        let half = with(&|f| drop(f.remove(1)));
        let cases: Vec<(&str, &[u8], Option<Answer>, Expected)> = vec![
            ("tampered", &whole, Some(Answer::Body(with(&|f| f[0].1.push_str("evil")))), |e| *e == UpdateError::Checksum),
            ("cut off", &whole, Some(Answer::Cut(whole.clone())), |e| {
                matches!(e, UpdateError::Offline(_) | UpdateError::Checksum)
            }),
            ("gone", &whole, Some(Answer::Status(404)), |e| *e == UpdateError::Status(404)),
            ("limited", &whole, Some(Answer::Status(429)), |e| *e == UpdateError::Busy),
            ("not a package", b"<html>", None, |e| matches!(e, UpdateError::BadPackage(_))),
            ("goes elsewhere", &evil, None, |e| matches!(e, UpdateError::BadPackage(_))),
            ("incomplete", &half, None, |e| matches!(e, UpdateError::BadPackage(_))),
            ("another version", &other, None, |e| matches!(e, UpdateError::DoesNotRun(_))),
            ("does not run", &broken, None, |e| matches!(e, UpdateError::DoesNotRun(_))),
        ];
        for (what, package, sent, expected) in cases {
            let (server, installed) = (Server::new(), Installed::new(p));
            let before = installed.files();
            let blob = server.release(p, v, package);
            if let Some(a) = sent {
                server.set(&blob, a);
            }
            let mut u = installed.updater(server.source());
            u.check(false);
            assert_eq!(wait(&mut u), State::Available, "{what}");
            u.install().unwrap();
            let State::Failed(e) = wait(&mut u) else { panic!("{what}: {:?}", u.state()) };
            assert!(expected(&e), "{what}: {e:?}");
            assert_eq!((installed.versions(), installed.files()), (["0.1.5".into(), "0.1.5".into()], before), "{what}");
            // And it can be tried again.
            server.set(&blob, Answer::Body(whole.clone()));
            assert!(u.refusal().is_none(), "{what}");
        }
    }
}

#[test]
fn without_an_answer_the_start_is_quiet_and_a_question_is_answered() {
    let p = Platform::LINUX;
    let installed = Installed::new(p);
    let closed = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let tries: Vec<(Option<Answer>, Expected)> = vec![
        (None, |e| matches!(e, UpdateError::Offline(_))),
        (Some(Answer::Status(404)), |e| *e == UpdateError::NoRelease),
        (Some(Answer::Status(429)), |e| *e == UpdateError::Busy),
        (Some(Answer::Status(403)), |e| *e == UpdateError::Busy),
        (Some(Answer::Status(500)), |e| *e == UpdateError::Status(500)),
        (Some(Answer::Redirect(LIST.into())), |e| matches!(e, UpdateError::Offline(_))),
        (Some(Answer::Body(b"<!doctype html>\n<p>Log in to the hotel".to_vec())), |e| {
            matches!(e, UpdateError::BadList(_) | UpdateError::NoPackage)
        }),
        (Some(Answer::Body(vec![b'x'; 1 << 20])), |e| matches!(e, UpdateError::BadList(_))),
        (Some(Answer::Body(vec![0xff; 100])), |e| matches!(e, UpdateError::BadList(_))),
    ];
    for (answer, expected) in tries {
        let server = Server::new();
        let source = match &answer {
            None => Source::local(closed),
            Some(a) => {
                server.set(LIST, a.clone());
                server.source()
            }
        };
        let mut u = installed.updater(source);
        u.check(true);
        assert_eq!(wait(&mut u), State::Idle, "{answer:?}");
        u.check(false);
        let State::Failed(e) = wait(&mut u) else { panic!("{:?}", u.state()) };
        assert!(expected(&e), "{answer:?}: {e:?}");
    }
}

#[test]
fn nothing_is_replaced_by_an_older_release_or_in_a_development_build() {
    let p = Platform::WINDOWS;
    let (server, installed) = (Server::new(), Installed::new(p));
    for old in ["0.1.4", "0.1.5"] {
        server.release(p, old, &pack(p, &good(p, old)));
        let mut u = installed.updater(server.source());
        u.check(false);
        assert_eq!(wait(&mut u), State::Current, "{old}");
        assert!(u.install().is_err());
    }
    server.release(p, "0.1.9", &pack(p, &good(p, "0.1.9")));
    let mut u = Updater::new(Setup { current: None, ..installed.updater(server.source()).setup().clone() });
    u.check(false);
    assert_eq!(wait(&mut u), State::Available);
    assert!(u.install().unwrap_err().contains("development build"));
    let mut u = Updater::new(Setup { platform: None, ..installed.updater(server.source()).setup().clone() });
    u.check(true);
    assert_eq!(*u.state(), State::Idle);
    u.check(false);
    assert_eq!(*u.state(), State::Failed(UpdateError::NoPackage));
    // What this test itself was built as.
    let own = Setup::of_this_program().unwrap();
    assert_eq!(own.current.is_none(), mesh_control::BUILD.is_none());
}

#[test]
fn a_download_that_hangs_can_be_cancelled_and_the_end_does_not_wait_for_it() {
    let p = Platform::LINUX;
    let (server, installed) = (Server::new(), Installed::new(p));
    let package = pack(p, &good(p, "0.1.6"));
    let blob = server.release(p, "0.1.6", &package);
    server.set(&blob, Answer::Hang(package.clone()));
    let begin = std::time::Instant::now();
    let mut u = installed.updater(server.source());
    u.check(false);
    wait(&mut u);
    u.install().unwrap();
    let half = |u: &mut Updater| {
        while u.progress().is_none_or(|(n, _)| n == 0) {
            u.poll();
            assert_eq!(*u.state(), State::Installing);
            assert!(begin.elapsed().as_secs() < 20, "nothing arrives");
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    };
    half(&mut u);
    assert_eq!(u.progress(), Some((package.len() as u64 / 2, Some(package.len() as u64))));
    u.cancel();
    assert_eq!(wait(&mut u), State::Available);
    // The one that hangs is not in the way of the next.
    u.install().unwrap();
    half(&mut u);
    drop(u);
    // Windows keeps a file that is open; the next start removes it.
    if cfg!(unix) {
        assert_eq!(installed.files().len(), 4, "{:?}", installed.files());
    }
    assert!(begin.elapsed().as_secs() < 20);
    assert_eq!(installed.versions(), ["0.1.5", "0.1.5"]);
}
