//! ClipDeck composition root: CLI dispatch and GPUI application start.

mod app;
mod controller;
mod logic;
mod thumbnails;
mod tray;
mod overlay;
mod settings;

use clipdeck_daemon::profile;
use std::path::Path;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        None | Some("run") => app::run(),
        Some(cmd @ ("toggle" | "open" | "settings" | "quit")) => {
            if let Err(error) = profile::send_command(cmd) {
                eprintln!("cannot contact ClipDeck for this profile: {error}");
                std::process::exit(1);
            }
        }
        Some("export") => {
            let path = args.get(1).map(String::as_str).unwrap_or("clipdeck-export.json");
            let data = profile::user_data();
            let _lock = locked(&data, "export");
            if let Err(error) = profile::export_profile(&data, Path::new(path)) {
                eprintln!("cannot export ClipDeck history: {error}");
                std::process::exit(1);
            }
            println!("exported to {path}");
        }
        Some("import") => {
            let Some(path) = args.get(1) else {
                eprintln!("usage: clipdeck import <file>");
                std::process::exit(1);
            };
            let data = profile::user_data();
            let _lock = locked(&data, "import");
            match profile::import_profile(&data, Path::new(path)) {
                Ok(c) => println!("imported {}, skipped {}", c.imported, c.skipped),
                Err(error) => {
                    eprintln!("cannot import ClipDeck history: {error}");
                    std::process::exit(1);
                }
            }
        }
        Some("--version" | "-V") => println!("ClipDeck {}", clipdeck_daemon::VERSION),
        Some("help" | "--help" | "-h") => print_help(),
        Some(other) => {
            eprintln!("unknown command: {other}");
            print_help();
            std::process::exit(2);
        }
    }
}

fn locked(data: &Path, what: &str) -> std::fs::File {
    profile::lock_profile(data).unwrap_or_else(|error| {
        eprintln!("cannot {what} while the profile is in use; quit ClipDeck first: {error}");
        std::process::exit(1);
    })
}

fn print_help() {
    println!("usage: clipdeck [run|toggle|open|settings|quit|export [file]|import <file>|--version]");
}
