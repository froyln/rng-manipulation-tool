//! Standalone MCP terrain worker. One trusted JSON request per line.

use rng_terrain::{mark, Scanner};
use serde::Deserialize;
use serde_json::json;
use std::{
    io::{self, BufRead, Write},
    path::PathBuf,
};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "lowercase", deny_unknown_fields)]
enum Request {
    Scan {
        source: PathBuf,
        plan: String,
        #[serde(default)]
        max_clearance: u32,
        #[serde(default)]
        generated_only: bool,
    },
    Mark {
        source: PathBuf,
        report: String,
        destination: PathBuf,
    },
}

fn run(line: &str, scanner: &mut Scanner) -> Result<serde_json::Value> {
    match serde_json::from_str(line)? {
        Request::Scan {
            source,
            plan,
            max_clearance,
            generated_only,
        } => {
            let (clear, report) = scanner.scan(&source, &plan, max_clearance, generated_only)?;
            Ok(json!({"clear":clear,"report":report}))
        }
        Request::Mark {
            source,
            report,
            destination,
        } => {
            mark(&source, &report, &destination)?;
            Ok(json!({"ok":true}))
        }
    }
}

fn main() -> io::Result<()> {
    let mut scanner = Scanner::default();
    for line in io::stdin().lock().lines() {
        let event = run(&line?, &mut scanner).unwrap_or_else(|error| {
            scanner = Scanner::default();
            json!({"error":error.to_string()})
        });
        writeln!(io::stdout(), "{event}")?;
    }
    Ok(())
}
