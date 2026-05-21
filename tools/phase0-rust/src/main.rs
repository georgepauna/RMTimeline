// Phase 0 step 2 (Rust track): does `remarkable_lines` v0.1.x parse our rMPP fixture?
//
// The crate is read-only and last released July 2023, before rMPP shipped, so this is
// a diagnostic — we expect either clean reads or specific failures that tell us what's missing.

use std::env;
use std::fs;
use std::path::PathBuf;
use std::process::ExitCode;

use remarkable_lines::RemarkableFile;

fn inspect(path: &PathBuf) {
    let bytes = match fs::read(path) {
        Ok(b) => b,
        Err(e) => {
            eprintln!("[{}] read error: {}", path.display(), e);
            return;
        }
    };
    println!(
        "\n=== {} ({} bytes) ===",
        path.file_name().unwrap().to_string_lossy(),
        bytes.len()
    );

    match RemarkableFile::read(&bytes[..]) {
        Ok(rm) => {
            let dbg = format!("{:#?}", rm);
            let preview: String = dbg.chars().take(2000).collect();
            println!("OK parse — debug preview ({}/{} chars):", preview.len(), dbg.len());
            println!("{}", preview);
            if dbg.len() > preview.len() {
                println!("... [truncated]");
            }
        }
        Err(e) => {
            println!("PARSE ERROR: {:?}", e);
        }
    }
}

fn main() -> ExitCode {
    let args: Vec<String> = env::args().collect();
    let fixture_dir = if args.len() > 1 {
        PathBuf::from(&args[1])
    } else {
        PathBuf::from("../../fixtures/5f7a0f74-146d-4297-a223-0e4de1b0754d")
    };

    if !fixture_dir.exists() {
        eprintln!("fixture dir not found: {}", fixture_dir.display());
        return ExitCode::from(1);
    }

    let mut paths: Vec<PathBuf> = fs::read_dir(&fixture_dir)
        .unwrap()
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .filter(|p| p.extension().map(|s| s == "rm").unwrap_or(false))
        .collect();
    paths.sort();

    if paths.is_empty() {
        eprintln!("no .rm files in {}", fixture_dir.display());
        return ExitCode::from(1);
    }

    for p in &paths {
        inspect(p);
    }
    ExitCode::SUCCESS
}
