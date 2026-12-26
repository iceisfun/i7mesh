use crate::{Launch, Server};
use mesh_control::read_line;
use std::io::{self, BufRead, Write};
use std::path::PathBuf;
use std::process::ExitCode;

pub const USAGE: &str = "\
usage: i7mesh-mcp [--app PROGRAM] [APP OPTIONS...]
       i7mesh-mcp --connect SOCKET
       i7mesh-mcp --version

Serves MCP on standard input and output. By default it starts the i7mesh next to this program,
headless, and passes the options on to it (such as --size 1600x1000). With --connect it joins one
that runs with --control unix:SOCKET.";

fn parse(mut args: impl Iterator<Item = String>) -> Result<Option<Launch>, String> {
    let mut program = None;
    let mut socket = None;
    let mut rest = Vec::new();
    while let Some(a) = args.next() {
        let mut value = || args.next().map(PathBuf::from).ok_or_else(|| format!("{a} needs a value"));
        match a.as_str() {
            "--help" | "-h" => return Ok(None),
            "--app" => program = Some(value()?),
            "--connect" => socket = Some(value()?),
            "--headless" => {}
            "--control" => return Err("--control is set by this server; use --connect to join a running i7mesh".into()),
            _ => rest.push(a),
        }
    }
    match socket {
        Some(s) if program.is_none() && rest.is_empty() => Ok(Some(Launch::Connect(s))),
        Some(_) => Err("--connect takes no other options".into()),
        None => Ok(Some(Launch::Spawn { program: program.unwrap_or_else(crate::server::beside), args: rest })),
    }
}

/// Serves until standard input ends.
pub fn main(args: impl Iterator<Item = String>) -> ExitCode {
    let mut args = args.peekable();
    // Only alone and first: elsewhere it may belong to the program.
    if args.next_if(|a| a == "--version").is_some() {
        println!("i7mesh-mcp {}", mesh_control::version());
        return ExitCode::SUCCESS;
    }
    let mut server = match parse(args) {
        Ok(Some(l)) => Server::new(l),
        Ok(None) => {
            println!("{USAGE}");
            return ExitCode::SUCCESS;
        }
        Err(e) => {
            eprintln!("i7mesh-mcp: {e}\n{USAGE}");
            return ExitCode::from(2);
        }
    };
    match serve(&mut server, io::stdin().lock(), io::stdout().lock()) {
        // The host closing its end is the normal way to stop, wherever it is noticed first.
        Err(e) if e.kind() != io::ErrorKind::BrokenPipe => {
            eprintln!("i7mesh-mcp: {e}");
            ExitCode::FAILURE
        }
        _ => ExitCode::SUCCESS,
    }
}

fn serve(server: &mut Server, mut input: impl BufRead, mut output: impl Write) -> io::Result<()> {
    while let Some(line) = read_line(&mut input)? {
        let answer = match &line {
            Ok(l) if l.trim().is_empty() => continue,
            Ok(l) => server.handle(l),
            Err(e) => Some(Server::unreadable(e)),
        };
        if let Some(answer) = answer {
            writeln!(output, "{answer}")?;
            output.flush()?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bytes_that_are_not_text_get_an_answer_and_the_server_goes_on() {
        let mut server = Server::new(Launch::Connect("/nonexistent".into()));
        let input: &[u8] = b"{\"id\": 1, \"method\": \"\xff\"}\n{\"id\": 2, \"method\": \"ping\"}\n";
        let mut output = Vec::new();
        serve(&mut server, input, &mut output).unwrap();
        let answers: Vec<serde_json::Value> =
            String::from_utf8(output).unwrap().lines().map(|l| serde_json::from_str(l).unwrap()).collect();
        assert_eq!((&answers[0]["error"]["code"], &answers[0]["id"]), (&(-32700).into(), &serde_json::Value::Null));
        assert_eq!((answers.len(), &answers[1]["id"], answers[1].get("result").is_some()), (2, &2.into(), true));
    }

    #[test]
    fn options_go_to_the_program_and_connect_stands_alone() {
        let p = |s: &str| parse(s.split_whitespace().map(str::to_owned));
        let Ok(Some(Launch::Spawn { program, args })) = p("--app /x/i7mesh --size 800x600 a.i7mesh") else { panic!() };
        assert_eq!((program, args.len()), (PathBuf::from("/x/i7mesh"), 3));
        assert!(matches!(p("--connect /run/s"), Ok(Some(Launch::Connect(s))) if s.as_os_str() == "/run/s"));
        assert!(matches!(p("--help"), Ok(None)));
        for bad in ["--connect", "--connect a --size 1x1", "--size 1x1 --connect a", "--control stdio"] {
            assert!(p(bad).is_err(), "{bad}");
        }
    }
}
