//! Apply a `ChapterPlan` to a `.rm` file and write the staged output.
//!
//! Usage:
//! ```text
//! cargo run --example make_chapters -- <in.rm> <out.rm> <cuts> <names>
//! ```
//!
//! Where:
//! - `<cuts>` is a comma-separated list of stroke indices (1-based not used; uses
//!   0-based indices into the chronological visible-stroke list). May be empty
//!   for a single-stage plan.
//! - `<names>` is a comma-separated list of stage labels. Must equal cut count + 1.
//!
//! Example: a page with 10 visible strokes, split into 3 stages of 4 + 3 + 3:
//! ```text
//! cargo run --example make_chapters -- in.rm out.rm 4,7 Intro,Demo,QA
//! ```

use std::env;
use std::fs;
use std::path::PathBuf;
use std::process::ExitCode;

use rm_blocks::{apply_chapter_plan, ChapterPlan, RmFile, SceneLineItemBlock, TreeNodeBlock, Block};

fn parse_usize_list(s: &str) -> Result<Vec<usize>, String> {
    if s.is_empty() {
        return Ok(Vec::new());
    }
    s.split(',')
        .map(|x| x.trim().parse::<usize>().map_err(|e| format!("bad index {x:?}: {e}")))
        .collect()
}

fn parse_string_list(s: &str) -> Vec<String> {
    s.split(',').map(|x| x.trim().to_string()).collect()
}

fn main() -> ExitCode {
    let args: Vec<String> = env::args().collect();
    if args.len() != 5 {
        eprintln!("usage: make_chapters <in.rm> <out.rm> <cuts (comma-sep, may be empty)> <names (comma-sep)>");
        return ExitCode::from(2);
    }
    let in_path = PathBuf::from(&args[1]);
    let out_path = PathBuf::from(&args[2]);
    let cuts = match parse_usize_list(&args[3]) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("{e}");
            return ExitCode::from(2);
        }
    };
    let names = parse_string_list(&args[4]);

    let bytes = match fs::read(&in_path) {
        Ok(b) => b,
        Err(e) => {
            eprintln!("read {}: {e}", in_path.display());
            return ExitCode::from(2);
        }
    };
    let mut rm = match RmFile::read(&bytes) {
        Ok(rm) => rm,
        Err(e) => {
            eprintln!("parse {}: {e}", in_path.display());
            return ExitCode::from(2);
        }
    };

    // Pre-flight: how many visible strokes does this page have?
    let visible_strokes: usize = rm
        .blocks
        .iter()
        .filter_map(|b| {
            let Block::Opaque(o) = b;
            if o.block_type != rm_blocks::BLOCK_TYPE_SCENE_LINE_ITEM {
                return None;
            }
            let line = SceneLineItemBlock::parse(o).ok()?;
            (!line.is_tombstoned()).then_some(())
        })
        .count();
    println!("Input  : {} ({} bytes, {} blocks, {} visible strokes)",
             in_path.display(), bytes.len(), rm.blocks.len(), visible_strokes);
    println!("Plan   : cuts={:?}, stages={:?}", cuts, names);
    println!();

    let plan = ChapterPlan {
        stage_names: names,
        cut_indices: cuts,
        clock_base: 10_000,
        author_byte: 1,
        start_with_stage1_only_visible: true,
    };

    let report = match apply_chapter_plan(&mut rm, &plan) {
        Ok(r) => r,
        Err(e) => {
            eprintln!("apply_chapter_plan: {e}");
            return ExitCode::from(1);
        }
    };
    println!(
        "Result : {} stages, {} strokes reassigned, {} original layers hidden",
        report.stages_created, report.strokes_reassigned, report.original_layers_hidden,
    );

    let out_bytes = rm.write();
    if let Some(parent) = out_path.parent() {
        if let Err(e) = fs::create_dir_all(parent) {
            eprintln!("mkdir {}: {e}", parent.display());
            return ExitCode::from(2);
        }
    }
    if let Err(e) = fs::write(&out_path, &out_bytes) {
        eprintln!("write {}: {e}", out_path.display());
        return ExitCode::from(2);
    }
    println!("Wrote  : {} ({} bytes, {} blocks)", out_path.display(), out_bytes.len(), rm.blocks.len());

    // Sanity: re-parse and summarise layer state.
    println!();
    println!("Layer panel preview:");
    let reparsed = match RmFile::read(&out_bytes) {
        Ok(r) => r,
        Err(e) => {
            eprintln!("re-parse failed: {e}");
            return ExitCode::from(1);
        }
    };
    for block in &reparsed.blocks {
        let Block::Opaque(o) = block;
        if o.block_type != rm_blocks::BLOCK_TYPE_TREE_NODE {
            continue;
        }
        if let Ok(tn) = TreeNodeBlock::parse(o) {
            if tn.label.value.is_empty() {
                continue; // skip root
            }
            let eye = if tn.visible.value { "[*]" } else { "[ ]" };
            println!("  {eye} {} (node_id={:?})", tn.label.value, tn.node_id);
        }
    }
    ExitCode::SUCCESS
}
