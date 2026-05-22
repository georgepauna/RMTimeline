//! Verify `apply_layer_assignment` is idempotent — applying the same plan
//! twice to a pristine file should yield the same *visible* layer structure
//! both times, not a doubled or accumulating one.
//!
//! "Visible layer" means a `TreeNodeBlock` whose `node_id` is the `value` of
//! a non-tombstoned root-child `SceneGroupItemBlock`. That's the set xochitl
//! shows in its layer panel. Orphaned `TreeNodeBlock`s left behind by the
//! tombstone-in-place strategy don't count.

use std::collections::HashSet;
use std::path::PathBuf;

use rm_blocks::{
    apply_layer_assignment, Block, LayerAssignment, LayerSpec, RmFile, SceneGroupItemBlock,
    TreeNodeBlock, BLOCK_TYPE_SCENE_GROUP_ITEM, BLOCK_TYPE_TREE_NODE, ROOT_NODE_ID,
};

fn live_layers(rm: &RmFile) -> Vec<(String, bool)> {
    let mut live_node_ids = HashSet::new();
    for b in &rm.blocks {
        let Block::Opaque(o) = b;
        if o.block_type != BLOCK_TYPE_SCENE_GROUP_ITEM {
            continue;
        }
        let Ok(g) = SceneGroupItemBlock::parse(o) else { continue };
        if g.parent_id != ROOT_NODE_ID || g.is_tombstoned() {
            continue;
        }
        if let Some(v) = g.value {
            live_node_ids.insert(v);
        }
    }
    let mut out = Vec::new();
    for b in &rm.blocks {
        let Block::Opaque(o) = b;
        if o.block_type != BLOCK_TYPE_TREE_NODE {
            continue;
        }
        let Ok(tn) = TreeNodeBlock::parse(o) else { continue };
        if tn.node_id == ROOT_NODE_ID {
            continue;
        }
        if live_node_ids.contains(&tn.node_id) {
            out.push((tn.label.value.clone(), tn.visible.value));
        }
    }
    out
}

fn dump_layers(rm: &RmFile, label: &str) {
    println!("--- {label} ---");
    let live = live_layers(rm);
    for (name, vis) in &live {
        println!("  label={:?} visible={}", name, vis);
    }
    let orphan_count = rm
        .blocks
        .iter()
        .filter(|b| {
            let Block::Opaque(o) = b;
            if o.block_type != BLOCK_TYPE_TREE_NODE {
                return false;
            }
            TreeNodeBlock::parse(o)
                .map(|tn| tn.node_id != ROOT_NODE_ID)
                .unwrap_or(false)
        })
        .count()
        - live.len();
    println!("  ({} orphan TreeNodeBlocks left behind)", orphan_count);
}

fn main() {
    let fixture = PathBuf::from("fixtures/5f7a0f74-146d-4297-a223-0e4de1b0754d/7fd53912-63b2-4eb8-9b34-91576d2e8ff0.rm");
    if !fixture.exists() {
        eprintln!("fixture not found at {} — run from repo root", fixture.display());
        std::process::exit(1);
    }
    let bytes = std::fs::read(&fixture).expect("read fixture");
    let mut rm = RmFile::read(&bytes).expect("parse fixture");

    println!("pristine live layers: {}", live_layers(&rm).len());
    dump_layers(&rm, "pristine");

    let plan = LayerAssignment {
        layers: vec![
            LayerSpec { name: "Bottom".into(), visible: true, ranges: vec![(0, 5)] },
            LayerSpec { name: "Top".into(),    visible: true, ranges: vec![(5, 10)] },
        ],
        clock_base: 10_000,
        author_byte: 1,
    };

    for round in 1..=4 {
        let report = apply_layer_assignment(&mut rm, &plan).expect("apply");

        // Round-trip through write+read so we exercise the same path xochitl
        // would on reopen — if a stale block can resurrect, we see it here.
        let bytes = rm.write();
        rm = RmFile::read(&bytes).expect("reparse after write");

        let live = live_layers(&rm);
        println!();
        println!(
            "after apply #{round}: {} live layers (created {}, reassigned {}, tombstoned {})",
            live.len(),
            report.layers_created,
            report.strokes_reassigned,
            report.original_layers_hidden
        );
        dump_layers(&rm, &format!("after apply #{round}"));
        assert_eq!(live.len(), 2, "should have exactly 2 live layers after apply #{round}");
        let labels: Vec<&str> = live.iter().map(|(n, _)| n.as_str()).collect();
        assert_eq!(labels, vec!["Bottom", "Top"], "labels should be Bottom,Top after apply #{round}");
    }

    println!();
    println!("OK — idempotent across 4 applies");
}
