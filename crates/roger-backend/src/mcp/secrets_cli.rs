use crate::mcp::secrets::SecretStore;
use crate::worker::cli::parse_flag_value;
use std::env;
use std::path::PathBuf;

const USAGE: &str = "Usage: roger-backend secrets reset [--data-dir <dir>]\n\n\
     Sets aside saved keys that can't be opened, so they can be entered again. Nothing is deleted.\n\n\
     Options:\n\
     \x20 --data-dir <dir>  Data folder (default: ROGER_DATA_DIR, else the server's default)";

struct Reset {
    data_dir: PathBuf,
}

pub fn run_if_requested(default_data_dir: PathBuf) -> Option<i32> {
    let args: Vec<String> = env::args().collect();
    if args.get(1).map(String::as_str) != Some("secrets") {
        return None;
    }
    let rest = args.get(3..).unwrap_or_default();
    let parsed = match args.get(2).map(String::as_str) {
        Some("reset") => parse_reset(rest, default_data_dir),
        None | Some("help" | "--help" | "-h") => {
            println!("{USAGE}");
            return Some(0);
        }
        Some(other) => Err(format!("Unknown secrets subcommand '{other}'")),
    };
    Some(match parsed {
        Ok(options) => reset(&options),
        Err(message) => {
            eprintln!("ERROR: {message}\nRun `roger-backend secrets help` for usage.");
            2
        }
    })
}

fn parse_reset(args: &[String], default_data_dir: PathBuf) -> Result<Reset, String> {
    let mut data_dir = None;
    let mut idx = 0;
    while idx < args.len() {
        match args[idx].as_str() {
            "--data-dir" => {
                let value = parse_flag_value(args, &mut idx, "--data-dir")?;
                data_dir = Some(PathBuf::from(value));
            }
            other => return Err(format!("Unknown option '{other}'")),
        }
        idx += 1;
    }
    Ok(Reset {
        data_dir: data_dir.unwrap_or(default_data_dir),
    })
}

fn reset(options: &Reset) -> i32 {
    match SecretStore::open(&options.data_dir).reset() {
        Ok(report) => {
            for (from, to) in report.moved {
                println!("Moved {} to {}", from.display(), to.display());
            }
            println!("Restart Roger, then enter your keys again.");
            0
        }
        Err(message) => {
            eprintln!("ERROR: {message}");
            1
        }
    }
}
