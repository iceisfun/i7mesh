// A release build on Windows opens no console window when double-clicked. Pipes still work.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

use mesh_app::{Args, ControlAddress, End, Headless, Settings, USAGE, run_window, serve, watch};
use mesh_scene::CommandCall;
use mesh_ui::Shell;
use mesh_update::{Setup, Updater};
use std::panic::AssertUnwindSafe;
use std::path::PathBuf;
use std::process::ExitCode;

fn main() -> ExitCode {
    // Standard output belongs to the control protocol.
    let given: Vec<String> = std::env::args().skip(1).collect();
    let args = match Args::parse(given.iter().cloned()) {
        Ok(a) => a,
        Err(e) => {
            eprintln!("i7mesh: {e}\n{USAGE}");
            return ExitCode::from(2);
        }
    };
    if args.help {
        println!("{USAGE}");
    } else if args.version {
        println!("i7mesh {}", mesh_control::version());
    } else if args.commands {
        print!("{}", command_table());
    } else if args.headless {
        // Whoever started it sees how it ends.
        if let Err(e) = run(&args) {
            eprintln!("i7mesh: {e}");
            return ExitCode::FAILURE;
        }
    } else {
        watch::open_log(args.profile.as_deref());
        return watch::watch(&given).unwrap_or_else(|| in_window(&args));
    }
    ExitCode::SUCCESS
}

/// The process with the window.
fn in_window(args: &Args) -> ExitCode {
    watch::log_panics();
    // While the stack of a panic is taken down, the interface writes the last recovery copy.
    match std::panic::catch_unwind(AssertUnwindSafe(|| run(args))) {
        Ok(Ok(())) => ExitCode::SUCCESS,
        Ok(Err(e)) => {
            watch::log(&e);
            ExitCode::from(watch::STARTUP_FAILED)
        }
        Err(_) => ExitCode::from(watch::PANICKED),
    }
}

/// As in docs/ARCHITECTURE.md.
fn command_table() -> String {
    let mut t = "| Command | Runs in | Parameters | Now |\n|---|---|---|---|\n".to_owned();
    for c in Shell::default().commands_dto("") {
        let params: Vec<_> = c.params.iter().map(|p| format!("{}{}", p.name, if p.required { "*" } else { "" })).collect();
        let now = if c.implemented { "works" } else { "planned" };
        t += &format!("| `{}` | {} | {} | {now} |\n", c.id, c.scope, params.join(", "));
    }
    t
}

fn open(shell: &mut Shell, args: &Args) -> Result<(), String> {
    let last = shell.file_to_reopen();
    let Some(path) = args.file.as_ref().or(last.as_ref()) else { return Ok(()) };
    let call = CommandCall::new("file.open").with("path", path.to_string_lossy().into_owned());
    let name = path.display().to_string();
    // Some errors name the file themselves.
    let named = |e: String| if e.starts_with(&name) { e } else { format!("{name}: {e}") };
    shell.dispatch(&call).map(drop).map_err(|e| named(e.to_string()))
}

/// The person's settings come before the file, which then enters the list of recent files. Returns what
/// was wrong with the settings.
fn prepare(shell: &mut Shell, args: &Args) -> (Settings, Option<String>) {
    let Some(profile) = &args.profile else { return (Settings::default(), None) };
    let (settings, notice) = Settings::load(profile, shell);
    if let Some(n) = &notice {
        eprintln!("i7mesh: {n}");
        shell.warn(n);
    }
    if let Err(e) = shell.enable_recovery(&Settings::recovery_dir(profile)) {
        eprintln!("i7mesh: no recovery copies are kept: {e}");
    }
    (settings, notice)
}

fn run(args: &Args) -> Result<(), String> {
    if !args.headless {
        let mut shell = Shell::default();
        // Only here: a program without a window never uses the network.
        let update = Setup::of_this_program().ok();
        if let Some(setup) = &update {
            shell.enable_updates(Updater::new(setup.clone()));
            clean_up_updates(setup);
        }
        let (settings, notice) = prepare(&mut shell, args);
        // The window opens anyway and shows the reason in its status line.
        if let Err(e) = open(&mut shell, args) {
            eprintln!("i7mesh: {e}");
        }
        if let Some(n) = notice {
            shell.notice("Settings", n);
        }
        if let Some(why) = watch::message().filter(|m| !m.is_empty()) {
            shell.notice("Unexpected end", why);
        }
        shell.offer_recovery();
        shell.check_updates_at_start();
        let end = run_window(args, shell, settings)?;
        tidy(args);
        return match (end, update) {
            (End::Restart { file }, Some(setup)) => restart(&setup, args, file),
            _ => Ok(()),
        };
    }
    let mut app = Headless::new(args.size.unwrap_or(Args::DEFAULT_SIZE), args.scale, args.adapter).map_err(|e| e.to_string())?;
    let (mut settings, _) = prepare(app.shell_mut(), args);
    open(app.shell_mut(), args)?;
    let control = args.control.as_ref().ok_or("--headless needs --control")?;
    let requests = serve(control, || {}).map_err(|e| format!("control: {e}"))?;
    let mut saved = Ok(());
    let mut save = |shell: &Shell| settings.save(shell).map(|n| n.into_iter().for_each(|n| eprintln!("i7mesh: {n}")));
    app.serve(&requests, |shell| saved = save(shell));
    tidy(args);
    saved.and(save(app.shell())).map_err(|e| format!("settings were not saved: {e}"))
}

/// Removes what an update has left behind. The program that was replaced may still be ending.
fn clean_up_updates(setup: &Setup) {
    // A development build has no part in this.
    if setup.current.is_none() {
        return;
    }
    let program = setup.program.clone();
    std::thread::spawn(move || {
        for wait in [0, 3, 10] {
            std::thread::sleep(std::time::Duration::from_secs(wait));
            mesh_update::clean_up(&program);
        }
    });
}

/// Starts the program that is now in the place of this one.
fn restart(setup: &Setup, args: &Args, file: Option<PathBuf>) -> Result<(), String> {
    let mut next = std::process::Command::new(&setup.program);
    next.args(&args.options);
    watch::hand_on(&mut next);
    if let Some(f) = file {
        // Never taken for an option.
        next.arg(std::path::absolute(&f).unwrap_or(f));
    }
    // On Unix it takes over this process, so whoever waits for this one goes on waiting.
    #[cfg(unix)]
    let failed = std::os::unix::process::CommandExt::exec(&mut next);
    #[cfg(not(unix))]
    let Err(failed) = next.spawn() else { return Ok(()) };
    Err(format!("the new version did not start: {failed}"))
}

/// Removes the socket this program served on. One left behind by a crash is replaced at the next start.
fn tidy(args: &Args) {
    if let Some(ControlAddress::Unix(path)) = &args.control {
        let _ = std::fs::remove_file(path);
    }
}
