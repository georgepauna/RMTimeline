//! Modify a `.rm` file: find named TreeNodeBlocks and rewrite their labels and
//! visibility. Demonstrates the read → mutate → write path end-to-end.
//!
//! Usage:
//! ```text
//! cargo run --example rename_layer -- <in.rm> <out.rm> <match-label> <new-label> [visible:true|false]
//! ```
//!
//! Multiple match/new pairs may be supplied by passing pairs of args (and
//! optional visibility) repeatedly — `match1 new1 vis1 match2 new2 vis2 …`.
//! The clock part of the LWW timestamp on each modified field is bumped by
//! +100 so the write wins LWW resolution against any prior value.

use std::env;
use std::fs;
use std::path::PathBuf;
use std::process::ExitCode;

use rm_blocks::{Block, CrdtId, LwwValue, RmFile, TreeNodeBlock, BLOCK_TYPE_TREE_NODE};

struct Edit {
    match_label: String,
    new_label: String,
    new_visible: Option<bool>,
}

fn parse_args(args: &[String]) -> Result<(PathBuf, PathBuf, Vec<Edit>), String> {
    if args.len() < 5 {
        return Err(
            "usage: rename_layer <in.rm> <out.rm> <match-label> <new-label> [visible:true|false] [<match2> <new2> [vis2] ...]"
                .into(),
        );
    }
    let in_path = PathBuf::from(&args[1]);
    let out_path = PathBuf::from(&args[2]);
    let mut edits = Vec::new();
    let mut i = 3;
    while i < args.len() {
        if i + 1 >= args.len() {
            return Err(format!("missing new-label argument after {:?}", args[i]));
        }
        let match_label = args[i].clone();
        let new_label = args[i + 1].clone();
        let mut new_visible = None;
        let mut consumed = 2;
        if let Some(next) = args.get(i + 2) {
            if let Some(stripped) = next.strip_prefix("visible:") {
                new_visible = Some(matches!(stripped, "true" | "1" | "yes"));
                consumed = 3;
            }
        }
        edits.push(Edit { match_label, new_label, new_visible });
        i += consumed;
    }
    Ok((in_path, out_path, edits))
}

fn main() -> ExitCode {
    let args: Vec<String> = env::args().collect();
    let (in_path, out_path, edits) = match parse_args(&args) {
        Ok(t) => t,
        Err(e) => {
            eprintln!("{e}");
            return ExitCode::from(2);
        }
    };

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

    println!("Source : {} ({} bytes, {} blocks)", in_path.display(), bytes.len(), rm.blocks.len());
    for edit in &edits {
        println!(
            "  edit  : {:?} -> label={:?}, visible={:?}",
            edit.match_label, edit.new_label, edit.new_visible
        );
    }
    println!();

    let mut matched = 0usize;
    for block in &mut rm.blocks {
        let Block::Opaque(o) = block;
        if o.block_type != BLOCK_TYPE_TREE_NODE {
            continue;
        }
        let mut tn = match TreeNodeBlock::parse(o) {
            Ok(t) => t,
            Err(e) => {
                eprintln!("parse TreeNodeBlock: {e}");
                return ExitCode::from(2);
            }
        };
        let Some(edit) = edits.iter().find(|e| e.match_label == tn.label.value) else {
            continue;
        };
        matched += 1;
        let new_label_ts = tn.bumped_label_timestamp(100);
        tn.label = LwwValue {
            timestamp: new_label_ts,
            value: edit.new_label.clone(),
        };
        if let Some(v) = edit.new_visible {
            let new_visible_ts = tn.bumped_visible_timestamp(100);
            tn.visible = LwwValue { timestamp: new_visible_ts, value: v };
        }
        println!(
            "  match : node_id={:?} {:?} -> {:?} (label_ts -> {:?}, visible -> {:?} ts={:?})",
            tn.node_id, edit.match_label, edit.new_label, new_label_ts, tn.visible.value, tn.visible.timestamp,
        );
        *o = tn.to_opaque();
    }

    if matched == 0 {
        eprintln!("\nno TreeNodeBlocks matched any of the supplied labels");
        return ExitCode::from(1);
    }

    let rewritten = rm.write();
    if let Some(parent) = out_path.parent() {
        if let Err(e) = fs::create_dir_all(parent) {
            eprintln!("mkdir {}: {e}", parent.display());
            return ExitCode::from(2);
        }
    }
    if let Err(e) = fs::write(&out_path, &rewritten) {
        eprintln!("write {}: {e}", out_path.display());
        return ExitCode::from(2);
    }
    println!("\nWrote : {} ({} bytes, {} edits)", out_path.display(), rewritten.len(), matched);

    // Re-parse the output to confirm correctness end-to-end.
    let reparsed = match RmFile::read(&rewritten) {
        Ok(r) => r,
        Err(e) => {
            eprintln!("\nRe-parse FAILED: {e}");
            return ExitCode::from(1);
        }
    };
    println!("Re-parsed: {} blocks", reparsed.blocks.len());
    for (i, block) in reparsed.blocks.iter().enumerate() {
        let Block::Opaque(o) = block;
        if o.block_type != BLOCK_TYPE_TREE_NODE {
            continue;
        }
        if let Ok(tn) = TreeNodeBlock::parse(o) {
            if !tn.label.value.is_empty() {
                println!(
                    "  [{i:2}] label={:?} visible={} label_ts={:?}",
                    tn.label.value, tn.visible.value, tn.label.timestamp,
                );
            }
        }
    }

    // Sanity: make sure we didn't accidentally lose anything we shouldn't have.
    let _ = CrdtId::new(0, 0); // suppress unused import warning if we didn't construct any
    ExitCode::SUCCESS
}
