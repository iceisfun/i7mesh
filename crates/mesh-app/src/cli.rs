use crate::Adapter;
use std::path::PathBuf;

pub const USAGE: &str = "\
usage: i7mesh [options] [FILE.i7mesh]

  --headless             no window; draws offscreen and answers the control protocol
  --control stdio        protocol on standard input and output (default with --headless)
  --control unix:PATH    protocol on a Unix socket that only this user can open
  --size WxH             window size in points (as last time, or 1600x1000)
  --scale S              pixels per point with --headless (1)
  --adapter KIND         auto, software or hardware
  --profile PATH|none    settings file, read at the start and written after changes; copies of
                         unsaved work go to a folder beside it (the user's; none with --headless)
  --commands             prints all commands as a table
  --version, --help";

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ControlAddress {
    Stdio,
    Unix(PathBuf),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Args {
    pub headless: bool,
    pub control: Option<ControlAddress>,
    pub size: Option<[f32; 2]>,
    pub scale: f32,
    pub adapter: Adapter,
    pub profile: Option<PathBuf>,
    pub file: Option<PathBuf>,
    /// Everything but the file, to start the program again in the same way.
    pub options: Vec<String>,
    pub commands: bool,
    pub help: bool,
    pub version: bool,
}

impl Args {
    pub const DEFAULT_SIZE: [f32; 2] = [1600.0, 1000.0];

    pub fn parse(args: impl IntoIterator<Item = String>) -> Result<Args, String> {
        let mut a = Args {
            headless: false,
            control: None,
            size: None,
            scale: 1.0,
            adapter: Adapter::Auto,
            profile: None,
            file: None,
            options: Vec::new(),
            commands: false,
            help: false,
            version: false,
        };
        let mut profile = None;
        let mut args = args.into_iter();
        while let Some(arg) = args.next() {
            if arg.starts_with('-') {
                a.options.push(arg.clone());
            }
            let mut value = || {
                let v = args.next().ok_or_else(|| format!("{arg} needs a value"))?;
                a.options.push(v.clone());
                Ok::<_, String>(v)
            };
            match arg.as_str() {
                "--headless" => a.headless = true,
                "--help" | "-h" => a.help = true,
                "--version" => a.version = true,
                "--commands" => a.commands = true,
                "--control" => {
                    let v = value()?;
                    a.control = Some(match v.strip_prefix("unix:") {
                        Some(path) if !path.is_empty() => ControlAddress::Unix(path.into()),
                        _ if v == "stdio" => ControlAddress::Stdio,
                        _ => return Err(format!("--control takes stdio or unix:PATH, not '{v}'")),
                    });
                }
                "--size" => {
                    let v = value()?;
                    let size = v.split_once('x').and_then(|(w, h)| Some([w.parse::<f32>().ok()?, h.parse().ok()?]));
                    let size = size
                        .filter(|s| s.iter().all(|v| (64.0..=16384.0).contains(v)))
                        .ok_or_else(|| format!("--size takes WxH from 64 to 16384, not '{v}'"))?;
                    a.size = Some(size);
                }
                "--scale" => {
                    let v = value()?;
                    a.scale = v.parse().ok().filter(|s| (0.5..=4.0).contains(s)).ok_or_else(|| format!("bad --scale '{v}'"))?;
                }
                "--adapter" => {
                    a.adapter = match value()?.as_str() {
                        "auto" => Adapter::Auto,
                        "software" => Adapter::Software,
                        "hardware" => Adapter::Hardware,
                        v => return Err(format!("--adapter takes auto, software or hardware, not '{v}'")),
                    }
                }
                "--profile" => profile = Some(value()?),
                v if v.starts_with('-') => return Err(format!("unknown option {v}")),
                v if a.file.is_none() => a.file = Some(v.into()),
                v => return Err(format!("only one file can be opened, not also '{v}'")),
            }
        }
        if a.headless && a.control.is_none() {
            a.control = Some(ControlAddress::Stdio);
        }
        a.profile = match profile.as_deref() {
            Some("none") => None,
            Some(p) => Some(p.into()),
            None if a.headless => None,
            None => mesh_store::Profile::default_path(),
        };
        Ok(a)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_and_refuses() {
        let parse = |s: &str| Args::parse(s.split_whitespace().map(str::to_owned));
        let a = parse("--headless --size 800x600 --scale 2 x.i7mesh").unwrap();
        assert_eq!((a.control, a.size, a.scale, a.profile), (Some(ControlAddress::Stdio), Some([800.0, 600.0]), 2.0, None));
        assert_eq!(a.file, Some("x.i7mesh".into()));
        assert_eq!(a.options, ["--headless", "--size", "800x600", "--scale", "2"]);
        for bad in [
            "--size 5",
            "--size 1x99999999",
            "--size 800xax600",
            "--control tcp:1",
            "--control unix:",
            "--nope",
            "a b",
            "--scale",
        ] {
            assert!(parse(bad).is_err(), "{bad}");
        }
    }
}
