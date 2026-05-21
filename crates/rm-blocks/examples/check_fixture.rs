//! Round-trip every `.rm` file in a directory through `rm-blocks` and report
//! whether each comes back byte-exact.
//!
//! Usage:
//! ```text
//! cargo run --example check_fixture -- <fixture-dir>
//! ```
//!
//! Designed to be pointed at a directory pulled from an rMPP via scp, e.g.
//! `fixtures/5f7a0f74-...`. The fixture directory itself is gitignored — bring
//! your own.

use std::env;
use std::fs;
use std::path::PathBuf;
use std::process::ExitCode;

use rm_blocks::{
    Block, RmFile, SceneGroupItemBlock, SceneLineItemBlock, SceneTreeBlock, TreeNodeBlock,
    BLOCK_TYPE_SCENE_GROUP_ITEM, BLOCK_TYPE_SCENE_LINE_ITEM, BLOCK_TYPE_SCENE_TREE,
    BLOCK_TYPE_TREE_NODE,
};

fn main() -> ExitCode {
    let args: Vec<String> = env::args().collect();
    let fixture_dir = match args.get(1) {
        Some(p) => PathBuf::from(p),
        None => {
            eprintln!("usage: cargo run --example check_fixture -- <fixture-dir>");
            return ExitCode::from(2);
        }
    };

    if !fixture_dir.is_dir() {
        eprintln!("not a directory: {}", fixture_dir.display());
        return ExitCode::from(2);
    }

    let mut paths: Vec<PathBuf> = match fs::read_dir(&fixture_dir) {
        Ok(it) => it
            .filter_map(Result::ok)
            .map(|e| e.path())
            .filter(|p| p.extension().is_some_and(|e| e == "rm"))
            .collect(),
        Err(e) => {
            eprintln!("read_dir({}): {e}", fixture_dir.display());
            return ExitCode::from(2);
        }
    };
    paths.sort();

    if paths.is_empty() {
        eprintln!("no .rm files in {}", fixture_dir.display());
        return ExitCode::from(2);
    }

    let mut all_pass = true;
    for path in &paths {
        let name = path.file_name().unwrap().to_string_lossy();
        let bytes = match fs::read(path) {
            Ok(b) => b,
            Err(e) => {
                println!("  {name}: read error: {e}");
                all_pass = false;
                continue;
            }
        };

        let rm = match RmFile::read(&bytes) {
            Ok(rm) => rm,
            Err(e) => {
                println!("  {name} ({} bytes): PARSE FAILED: {e}", bytes.len());
                all_pass = false;
                continue;
            }
        };

        let rewritten = rm.write();
        let block_type_counts = count_block_types(&rm.blocks);
        let summary: Vec<String> = block_type_counts
            .into_iter()
            .map(|(t, c)| format!("0x{t:02x}:{c}"))
            .collect();

        if rewritten == bytes {
            println!(
                "  {name} ({} bytes, {} blocks [{}]): round-trip OK",
                bytes.len(),
                rm.blocks.len(),
                summary.join(" ")
            );
            // Per-TreeNode and per-SceneLineItem detail + per-block round-trip.
            let mut tree_node_count = 0usize;
            let mut line_count = 0usize;
            let mut tombstone_count = 0usize;
            let mut scene_tree_count = 0usize;
            let mut group_item_count = 0usize;
            for (i, block) in rm.blocks.iter().enumerate() {
                let Block::Opaque(o) = block;
                match o.block_type {
                    BLOCK_TYPE_SCENE_TREE => match SceneTreeBlock::parse(o) {
                        Ok(st) => {
                            scene_tree_count += 1;
                            let rebuilt = st.to_opaque();
                            if rebuilt != *o {
                                println!("      block[{i:2}] SceneTree: DIFFERS");
                                all_pass = false;
                            }
                        }
                        Err(e) => {
                            println!("      block[{i:2}] SceneTree parse FAILED: {e}");
                            all_pass = false;
                        }
                    },
                    BLOCK_TYPE_SCENE_GROUP_ITEM => match SceneGroupItemBlock::parse(o) {
                        Ok(g) => {
                            group_item_count += 1;
                            let rebuilt = g.to_opaque();
                            if rebuilt != *o {
                                println!("      block[{i:2}] GroupItem: DIFFERS");
                                all_pass = false;
                            }
                        }
                        Err(e) => {
                            println!("      block[{i:2}] GroupItem parse FAILED: {e}");
                            all_pass = false;
                        }
                    },
                    BLOCK_TYPE_TREE_NODE => match TreeNodeBlock::parse(o) {
                        Ok(tn) => {
                            tree_node_count += 1;
                            let rebuilt = tn.to_opaque();
                            let match_str = if rebuilt == *o { "byte-exact" } else { "DIFFERS" };
                            println!(
                                "      block[{i:2}] TreeNode: node_id={:?} label={:?} visible={} tail={}B [{}]",
                                tn.node_id, tn.label.value, tn.visible.value, tn.tail.len(), match_str,
                            );
                            if rebuilt != *o {
                                all_pass = false;
                            }
                        }
                        Err(e) => {
                            println!("      block[{i:2}] TreeNode parse FAILED: {e}");
                            all_pass = false;
                        }
                    },
                    BLOCK_TYPE_SCENE_LINE_ITEM => match SceneLineItemBlock::parse(o) {
                        Ok(line) => {
                            line_count += 1;
                            if line.is_tombstoned() {
                                tombstone_count += 1;
                            }
                            let rebuilt = line.to_opaque();
                            let match_str = if rebuilt == *o { "byte-exact" } else { "DIFFERS" };
                            let kind = if line.is_tombstoned() { "TOMB " } else { "Line " };
                            // Try parse_line for visible strokes — confirms the point geometry parses.
                            let point_info = if line.is_tombstoned() {
                                "(tombstone)".to_string()
                            } else {
                                match line.parse_line() {
                                    Ok(Some(l)) => format!(
                                        "{} pts, tool={} color={} first=({:.1},{:.1}) last=({:.1},{:.1})",
                                        l.points.len(),
                                        l.tool,
                                        l.color,
                                        l.points.first().map(|p| p.x).unwrap_or(0.0),
                                        l.points.first().map(|p| p.y).unwrap_or(0.0),
                                        l.points.last().map(|p| p.x).unwrap_or(0.0),
                                        l.points.last().map(|p| p.y).unwrap_or(0.0),
                                    ),
                                    Ok(None) => "(no value subblock)".to_string(),
                                    Err(e) => {
                                        all_pass = false;
                                        format!("parse_line ERROR: {e}")
                                    }
                                }
                            };
                            println!(
                                "      block[{i:2}] {kind}: parent={:?} item={:?} cv={} value_tail={}B [{}] {point_info}",
                                line.parent_id, line.item_id, line.current_version, line.value_tail.len(), match_str,
                            );
                            if rebuilt != *o {
                                all_pass = false;
                            }
                        }
                        Err(e) => {
                            println!("      block[{i:2}] SceneLineItem parse FAILED: {e}");
                            all_pass = false;
                        }
                    },
                    _ => {}
                }
            }
            println!(
                "      ({} SceneTree + {} TreeNode + {} GroupItem + {} SceneLineItem [{} tombstoned] all round-trip byte-exact)",
                scene_tree_count, tree_node_count, group_item_count, line_count, tombstone_count
            );
        } else {
            all_pass = false;
            let first_diff = first_diff_offset(&bytes, &rewritten);
            println!(
                "  {name} ({} bytes, {} blocks [{}]): MISMATCH original={} rebuilt={} first_diff={:?}",
                bytes.len(),
                rm.blocks.len(),
                summary.join(" "),
                bytes.len(),
                rewritten.len(),
                first_diff,
            );
        }
    }

    if all_pass {
        println!("\nAll fixtures round-trip byte-exact.");
        ExitCode::SUCCESS
    } else {
        println!("\nOne or more fixtures failed.");
        ExitCode::from(1)
    }
}

fn count_block_types(blocks: &[Block]) -> Vec<(u8, usize)> {
    let mut counts: std::collections::BTreeMap<u8, usize> = std::collections::BTreeMap::new();
    for b in blocks {
        *counts.entry(b.block_type()).or_insert(0) += 1;
    }
    counts.into_iter().collect()
}

fn first_diff_offset(a: &[u8], b: &[u8]) -> Option<usize> {
    let n = a.len().min(b.len());
    for i in 0..n {
        if a[i] != b[i] {
            return Some(i);
        }
    }
    if a.len() != b.len() { Some(n) } else { None }
}
