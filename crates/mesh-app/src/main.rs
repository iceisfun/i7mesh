// A release build on Windows opens no console window when double-clicked. Pipes still work.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

use mesh_app::{Args, ControlAddress, Headless, Settings, USAGE, run_window, serve};
use mesh_scene::CommandCall;
use mesh_ui::Shell;
use std::process::ExitCode;

fn main() -> ExitCode {
    if cfg!(all(windows, not(debug_assertions))) {
        std::panic::set_hook(Box::new(|panic| report(&panic.to_string())));
    }
    // Standard output belongs to the control protocol.
    let args = match Args::parse(std::env::args().skip(1)) {
        Ok(a) => a,
        Err(e) => {
            eprintln!("i7mesh: {e}\n{USAGE}");
            return ExitCode::from(2);
        }
    };
    if args.help {
        println!("{USAGE}");
    } else if args.version {
        println!("i7mesh {}", env!("CARGO_PKG_VERSION"));
    } else if args.commands {
        print!("{}", command_table());
    } else if let Err(e) = run(&args) {
        report(&e.to_string());
        return ExitCode::FAILURE;
    }
    ExitCode::SUCCESS
}

/// A Windows release build has no console, so a startup failure also goes to a file.
fn report(message: &str) {
    eprintln!("i7mesh: {message}");
    if cfg!(windows) {
        let _ = std::fs::write(std::env::temp_dir().join("i7mesh-error.log"), format!("{message}\n"));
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
    let Some(path) = &args.file else { return Ok(()) };
    let call = CommandCall::new("file.open").with("path", path.to_string_lossy().into_owned());
    let name = path.display().to_string();
    // Some errors name the file themselves.
    let named = |e: String| if e.starts_with(&name) { e } else { format!("{name}: {e}") };
    shell.dispatch(&call).map(drop).map_err(|e| named(e.to_string()))
}

/// The person's settings come before the file, which then enters the list of recent files.
fn run(args: &Args) -> Result<(), String> {
    if !args.headless {
        let mut shell = Shell::default();
        // A broken settings file is not overwritten on exit either.
        let settings = args.profile.as_ref().map_or(Ok(Settings::default()), |p| Settings::load(p, &mut shell));
        let settings = settings.unwrap_or_else(|e| {
            eprintln!("i7mesh: settings are ignored: {e}");
            Settings::default()
        });
        // The window opens anyway and shows the reason in its status line.
        if let Err(e) = open(&mut shell, args) {
            eprintln!("i7mesh: {e}");
        }
        run_window(args, shell, settings)?;
        tidy(args);
        return Ok(());
    }
    let mut app = Headless::new(args.size.unwrap_or(Args::DEFAULT_SIZE), args.scale, args.adapter).map_err(|e| e.to_string())?;
    let settings = args.profile.as_ref().map_or(Ok(Settings::default()), |p| Settings::load(p, app.shell_mut()))?;
    open(app.shell_mut(), args)?;
    let control = args.control.as_ref().ok_or("--headless needs --control")?;
    let requests = serve(control, || {}).map_err(|e| format!("control: {e}"))?;
    app.serve(&requests);
    tidy(args);
    settings.save(app.shell()).map_err(|e| format!("settings were not saved: {e}"))
}

/// Removes the socket this program served on. One left behind by a crash is replaced at the next start.
fn tidy(args: &Args) {
    if let Some(ControlAddress::Unix(path)) = &args.control {
        let _ = std::fs::remove_file(path);
    }
}
