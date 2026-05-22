//! Chapter editor: slice an `.rm` file's strokes into N stage layers along
//! user-supplied chronological cut points.
//!
//! The algorithm:
//! 1. Collect all visible (non-tombstoned) `SceneLineItemBlock`s in file order
//!    — that's the chronological stroke list, since file order matches
//!    creation order for single-author pages.
//! 2. For each new stage, generate three blocks: a `SceneTreeBlock` declaring
//!    the layer, a `TreeNodeBlock` carrying the label + visibility, and a
//!    `SceneGroupItemBlock` registering the layer as a child of the page
//!    root. The first stage is visible; the rest start hidden so the user
//!    reveals them sequentially during a presentation.
//! 3. Reassign each visible stroke's `parent_id` to its stage layer's
//!    `node_id`, and rebuild `left_id` chaining within each stage so the CRDT
//!    sequence stays consistent.
//! 4. Tombstones stay where they are (still chained under their original
//!    layer's child sequence — they're invisible anyway).
//! 5. Existing non-root `TreeNodeBlock`s are flipped to `visible = false` so
//!    the original layers don't leak into the staged view.
//!
//! New CRDT ids are minted from `(plan.author_byte, plan.clock_base + offset)`
//! — bump `clock_base` higher than any existing clock in the file to avoid
//! collisions.

use crate::tagged::{CrdtId, LwwValue};
use crate::{
    Block, OpaqueBlock, ReadError, RmFile, SceneGroupItemBlock, SceneLineItemBlock, SceneTreeBlock,
    TreeNodeBlock, BLOCK_TYPE_SCENE_GROUP_ITEM, BLOCK_TYPE_SCENE_LINE_ITEM, BLOCK_TYPE_SCENE_TREE,
    BLOCK_TYPE_TREE_NODE,
};

/// CRDT id of the root tree node in xochitl's scene tree.
pub const ROOT_NODE_ID: CrdtId = CrdtId { part1: 0, part2: 1 };

/// User-supplied chapter plan.
#[derive(Debug, Clone)]
pub struct ChapterPlan {
    /// Display names for each stage (length = number of stages, must be >= 1).
    pub stage_names: Vec<String>,
    /// Cut indices into the chronological visible-stroke list. Length must
    /// equal `stage_names.len() - 1`. Strictly increasing, each `0 < cut <
    /// stroke_count`.
    pub cut_indices: Vec<usize>,
    /// LWW clock value used as the base for newly-minted CRDT ids and
    /// timestamp bumps. Should exceed any clock value in the input file —
    /// `10_000` is a safe default for files that have only been touched by
    /// the device a few dozen times.
    pub clock_base: u64,
    /// Author byte for new CRDT ids. Use `1` to inherit the device's author
    /// slot (already declared in the file's `AuthorIdsBlock`).
    pub author_byte: u8,
    /// If true, the first stage starts visible and the rest hidden, so
    /// xochitl shows only Stage 1 on document open. If false, all stages
    /// start visible. Default true.
    pub start_with_stage1_only_visible: bool,
}

impl Default for ChapterPlan {
    fn default() -> Self {
        Self {
            stage_names: Vec::new(),
            cut_indices: Vec::new(),
            clock_base: 10_000,
            author_byte: 1,
            start_with_stage1_only_visible: true,
        }
    }
}

/// Error returned by `apply_chapter_plan`.
#[derive(Debug)]
pub enum ChapterError {
    /// Plan had zero stage names.
    ZeroStages,
    /// `cut_indices.len()` doesn't equal `stage_names.len() - 1`.
    CutCountMismatch {
        /// How many stages the caller asked for.
        stages: usize,
        /// How many cuts the caller supplied.
        cuts: usize,
    },
    /// A cut index is outside `1..stroke_count`.
    CutOutOfBounds {
        /// The offending cut value.
        cut: usize,
        /// Total visible strokes in the page.
        stroke_count: usize,
    },
    /// Cut indices weren't strictly increasing.
    CutsNotMonotonic,
    /// A block we needed to parse was malformed.
    Parse(ReadError),
}

impl From<ReadError> for ChapterError {
    fn from(e: ReadError) -> Self {
        Self::Parse(e)
    }
}

impl core::fmt::Display for ChapterError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::ZeroStages => f.write_str("chapter plan must have at least one stage"),
            Self::CutCountMismatch { stages, cuts } => write!(
                f,
                "cut count ({cuts}) must be stages ({stages}) - 1",
            ),
            Self::CutOutOfBounds { cut, stroke_count } => write!(
                f,
                "cut {cut} out of bounds (need 0 < cut < {stroke_count})",
            ),
            Self::CutsNotMonotonic => f.write_str("cut indices must be strictly increasing"),
            Self::Parse(e) => write!(f, "parse error: {e}"),
        }
    }
}

impl std::error::Error for ChapterError {}

/// Summary of what `apply_chapter_plan` did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChapterReport {
    /// Number of new stage layers created (== `plan.stage_names.len()`).
    pub stages_created: usize,
    /// Number of (visible) strokes whose `parent_id` was rewritten.
    pub strokes_reassigned: usize,
    /// Number of pre-existing layers that were flipped to `visible = false`.
    pub original_layers_hidden: usize,
}

/// Spec for one user-defined layer in a `LayerAssignment`. A layer's strokes
/// are the union of half-open `[start, end)` index ranges into the page's
/// chronological visible-stroke list. Ranges within a layer may be
/// non-contiguous; ranges across different layers must be disjoint.
#[derive(Debug, Clone)]
pub struct LayerSpec {
    /// Display label in xochitl's layer panel.
    pub name: String,
    /// `visible` flag the layer is created with.
    pub visible: bool,
    /// Half-open stroke-index ranges. Each `(start, end)` covers indices
    /// `start..end` of the visible-stroke list.
    pub ranges: Vec<(usize, usize)>,
}

/// User-supplied layer assignment. Unlike `ChapterPlan`'s contiguous-cuts
/// model, this lets each layer own arbitrary stroke subsets (possibly
/// non-contiguous). Strokes not in any layer's ranges are left in their
/// original parent layers.
#[derive(Debug, Clone)]
pub struct LayerAssignment {
    /// One spec per output layer.
    pub layers: Vec<LayerSpec>,
    /// Lamport clock base for newly minted CRDT ids. Use a value higher than
    /// any clock in the source file (10_000 is a safe default).
    pub clock_base: u64,
    /// Author byte for newly minted CRDT ids. `1` matches the device's own author slot.
    pub author_byte: u8,
}

impl Default for LayerAssignment {
    fn default() -> Self {
        Self { layers: Vec::new(), clock_base: 10_000, author_byte: 1 }
    }
}

/// Summary of what `apply_layer_assignment` did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LayerAssignmentReport {
    /// Total new layers created.
    pub layers_created: usize,
    /// Total strokes reassigned (sum of all ranges' lengths).
    pub strokes_reassigned: usize,
    /// Number of visible strokes NOT covered by any range, which were left in
    /// their original parent (and thus end up hidden since original layers
    /// are flipped to invisible).
    pub strokes_unassigned: usize,
    /// Number of pre-existing non-root layers that were flipped to `visible=false`.
    pub original_layers_hidden: usize,
}

/// Apply `assignment` to `rm` in place. Each `LayerSpec` becomes one new tree
/// layer; strokes are reassigned according to its ranges. Strokes not in any
/// range stay in their original parent (and become hidden when we flip the
/// pre-existing layers to invisible).
pub fn apply_layer_assignment(
    rm: &mut RmFile,
    assignment: &LayerAssignment,
) -> Result<LayerAssignmentReport, ChapterError> {
    if assignment.layers.is_empty() {
        return Err(ChapterError::ZeroStages);
    }

    // ----- 1. Find visible strokes in file order ----------------------------
    let mut visible_blocks: Vec<usize> = Vec::new();
    for (i, block) in rm.blocks.iter().enumerate() {
        let Block::Opaque(o) = block;
        if o.block_type != BLOCK_TYPE_SCENE_LINE_ITEM {
            continue;
        }
        let line = SceneLineItemBlock::parse(o)?;
        if !line.is_tombstoned() {
            visible_blocks.push(i);
        }
    }
    let stroke_count = visible_blocks.len();

    // ----- 2. Validate ranges + build stroke→layer mapping ------------------
    // Maps stroke index → layer index. None means "unassigned".
    let mut stroke_to_layer: Vec<Option<usize>> = vec![None; stroke_count];
    for (layer_idx, layer) in assignment.layers.iter().enumerate() {
        for &(start, end) in &layer.ranges {
            if start >= end {
                return Err(ChapterError::CutsNotMonotonic);
            }
            if end > stroke_count {
                return Err(ChapterError::CutOutOfBounds { cut: end, stroke_count });
            }
            for i in start..end {
                if stroke_to_layer[i].is_some() {
                    return Err(ChapterError::CutsNotMonotonic);
                }
                stroke_to_layer[i] = Some(layer_idx);
            }
        }
    }

    let n_layers = assignment.layers.len();

    // ----- 3. Mint CRDT ids for new layers + group items ------------------
    // Use a clock_base that's strictly greater than any clock value already
    // referenced in the file. The caller's `assignment.clock_base` is a
    // floor; if the file already used higher values (from prior Apply runs)
    // we bump past them, otherwise new node_ids would collide with stale
    // TreeNodeBlocks and the layer panel would accumulate duplicates on
    // every Apply.
    let observed_max_clock = max_observed_clock(rm);
    let clock_base = assignment.clock_base.max(observed_max_clock + 100);
    let layer_node_ids: Vec<CrdtId> = (0..n_layers)
        .map(|i| CrdtId::new(assignment.author_byte, clock_base + i as u64))
        .collect();
    let layer_group_item_ids: Vec<CrdtId> = (0..n_layers)
        .map(|i| {
            CrdtId::new(
                assignment.author_byte,
                clock_base + n_layers as u64 + i as u64,
            )
        })
        .collect();

    // ----- 4. Build the per-layer SceneTreeBlocks + TreeNodeBlocks --------
    // (SceneGroupItemBlocks are built later, after we know what root's tail
    // child item is — that depends on which existing layers we'll remove.)
    let mut new_scene_trees: Vec<OpaqueBlock> = Vec::with_capacity(n_layers);
    let mut new_tree_nodes: Vec<OpaqueBlock> = Vec::with_capacity(n_layers);
    let lww_clock_base = assignment.clock_base + 3 * n_layers as u64;
    for (i, layer) in assignment.layers.iter().enumerate() {
        let node_id = layer_node_ids[i];
        new_scene_trees.push(
            SceneTreeBlock {
                reserved: 0,
                min_version: 1,
                current_version: 1,
                tree_id: node_id,
                node_id: CrdtId::new(0, 0),
                is_update: true,
                parent_id: ROOT_NODE_ID,
            }
            .to_opaque(),
        );
        new_tree_nodes.push(
            TreeNodeBlock {
                reserved: 0,
                min_version: 1,
                current_version: 1,
                node_id,
                label: LwwValue {
                    timestamp: CrdtId::new(assignment.author_byte, assignment.clock_base + i as u64 + 1),
                    value: layer.name.clone(),
                },
                visible: LwwValue {
                    timestamp: CrdtId::new(assignment.author_byte, lww_clock_base + i as u64),
                    value: layer.visible,
                },
                tail: Vec::new(),
            }
            .to_opaque(),
        );
    }

    // ----- 5. Reassign strokes + rewrite their left_id chains -----------
    // Group covered strokes by destination layer, keeping file order so the
    // within-layer chain stays chronological.
    let mut strokes_by_layer: Vec<Vec<usize>> = vec![Vec::new(); n_layers];
    let mut strokes_reassigned = 0;
    let mut strokes_unassigned = 0;
    for (pos, dest) in stroke_to_layer.iter().enumerate() {
        match dest {
            Some(layer_idx) => {
                strokes_by_layer[*layer_idx].push(pos);
                strokes_reassigned += 1;
            }
            None => {
                strokes_unassigned += 1;
            }
        }
    }
    for (layer_idx, members) in strokes_by_layer.iter().enumerate() {
        let layer_node = layer_node_ids[layer_idx];
        let mut prev_item_id = CrdtId::new(0, 0);
        for &pos in members {
            let block_idx = visible_blocks[pos];
            let Block::Opaque(o) = &rm.blocks[block_idx];
            let mut line = SceneLineItemBlock::parse(o)?;
            line.parent_id = layer_node;
            line.left_id = prev_item_id;
            line.right_id = CrdtId::new(0, 0);
            prev_item_id = line.item_id;
            rm.blocks[block_idx] = Block::Opaque(line.to_opaque());
        }
    }

    // Tombstone any visible stroke that wasn't covered by any range in the
    // plan. The plan represents the user's complete intent, so an unassigned
    // stroke is one they chose to drop. Without this step, the stroke stays
    // in its original parent layer, which keeps that layer non-empty and
    // therefore non-removable in step 6 — producing the "ghost hidden
    // layers" the user was seeing after delete-and-apply.
    for (pos, dest) in stroke_to_layer.iter().enumerate() {
        if dest.is_some() {
            continue;
        }
        let block_idx = visible_blocks[pos];
        let Block::Opaque(o) = &rm.blocks[block_idx];
        let mut line = SceneLineItemBlock::parse(o)?;
        line.deleted_length = 1;
        line.value_tail = Vec::new();
        rm.blocks[block_idx] = Block::Opaque(line.to_opaque());
    }

    // ----- 6. Tombstone (don't delete) pre-existing root-child layers ----
    // The reason: xochitl caches the notebook's CRDT state in memory while
    // the document is loaded. When we write the file and xochitl re-reads,
    // it merges its cache with disk. A hard delete of a block doesn't carry
    // through CRDT merges — the cache's "alive" copy wins, and the deleted
    // layer comes back. To genuinely remove a root-child placement we have
    // to tombstone the SceneGroupItemBlock (CRDT-sticky deletion) and leave
    // it on disk. The TreeNodeBlock and SceneTreeBlock that it referenced
    // are kept too — they're orphaned without a placing group item, so
    // xochitl won't show them in the layer panel. Yes, this means the file
    // accumulates dead TreeNodeBlocks over many Applies; in practice that's
    // a few hundred bytes per Apply, well below the threshold where it would
    // matter. A periodic garbage-collect pass is future work.
    let mut last_root_child_item_id = CrdtId::new(0, 0);
    let mut layers_tombstoned = 0usize;
    for block in rm.blocks.iter_mut() {
        let Block::Opaque(o) = block;
        if o.block_type != BLOCK_TYPE_SCENE_GROUP_ITEM {
            continue;
        }
        let Ok(mut g) = SceneGroupItemBlock::parse(o) else { continue };
        if g.parent_id != ROOT_NODE_ID {
            continue;
        }
        // Remember the last item_id in the existing sequence so our first new
        // group item chains off it (CRDT order is determined by left_id even
        // when the predecessor is tombstoned).
        if g.right_id == CrdtId::new(0, 0) {
            last_root_child_item_id = g.item_id;
        }
        if g.is_tombstoned() {
            continue;
        }
        g.deleted_length = 1;
        g.value = None;
        g.extra_value_data = Vec::new();
        *block = Block::Opaque(g.to_opaque());
        layers_tombstoned += 1;
    }

    // ----- 7. Build + splice the new layer blocks ------------------------
    let mut new_group_items: Vec<OpaqueBlock> = Vec::with_capacity(n_layers);
    for i in 0..n_layers {
        let node_id = layer_node_ids[i];
        let left = if i == 0 { last_root_child_item_id } else { layer_group_item_ids[i - 1] };
        new_group_items.push(
            SceneGroupItemBlock {
                reserved: 0,
                min_version: 1,
                current_version: 1,
                parent_id: ROOT_NODE_ID,
                item_id: layer_group_item_ids[i],
                left_id: left,
                right_id: CrdtId::new(0, 0),
                deleted_length: 0,
                value: Some(node_id),
                extra_value_data: Vec::new(),
            }
            .to_opaque(),
        );
    }
    insert_after_last(&mut rm.blocks, BLOCK_TYPE_SCENE_TREE, new_scene_trees);
    insert_after_last(&mut rm.blocks, BLOCK_TYPE_TREE_NODE, new_tree_nodes);
    insert_after_last(&mut rm.blocks, BLOCK_TYPE_SCENE_GROUP_ITEM, new_group_items);

    Ok(LayerAssignmentReport {
        layers_created: n_layers,
        strokes_reassigned,
        strokes_unassigned,
        original_layers_hidden: layers_tombstoned,
    })
}

/// Scan every block in `rm` and return the largest `part2` value of any
/// `CrdtId` we find (across all block types we know how to deep-parse).
/// Used to seed a fresh `clock_base` that won't collide with pre-existing ids.
fn max_observed_clock(rm: &RmFile) -> u64 {
    let mut max_clock = 0u64;
    let mut bump = |id: CrdtId| { if id.part2 > max_clock { max_clock = id.part2; } };
    for block in &rm.blocks {
        let Block::Opaque(o) = block;
        match o.block_type {
            BLOCK_TYPE_TREE_NODE => {
                if let Ok(tn) = TreeNodeBlock::parse(o) {
                    bump(tn.node_id);
                    bump(tn.label.timestamp);
                    bump(tn.visible.timestamp);
                }
            }
            BLOCK_TYPE_SCENE_TREE => {
                if let Ok(st) = SceneTreeBlock::parse(o) {
                    bump(st.tree_id);
                    bump(st.node_id);
                    bump(st.parent_id);
                }
            }
            BLOCK_TYPE_SCENE_GROUP_ITEM => {
                if let Ok(g) = SceneGroupItemBlock::parse(o) {
                    bump(g.parent_id);
                    bump(g.item_id);
                    bump(g.left_id);
                    bump(g.right_id);
                    if let Some(v) = g.value { bump(v); }
                }
            }
            BLOCK_TYPE_SCENE_LINE_ITEM => {
                if let Ok(line) = SceneLineItemBlock::parse(o) {
                    bump(line.parent_id);
                    bump(line.item_id);
                    bump(line.left_id);
                    bump(line.right_id);
                }
            }
            _ => {}
        }
    }
    max_clock
}

/// Apply `plan` to `rm` in place. New stage layers are appended after the
/// existing blocks of each type so the file structure stays close to what
/// rmscene/xochitl produce.
pub fn apply_chapter_plan(rm: &mut RmFile, plan: &ChapterPlan) -> Result<ChapterReport, ChapterError> {
    if plan.stage_names.is_empty() {
        return Err(ChapterError::ZeroStages);
    }
    if plan.cut_indices.len() + 1 != plan.stage_names.len() {
        return Err(ChapterError::CutCountMismatch {
            stages: plan.stage_names.len(),
            cuts: plan.cut_indices.len(),
        });
    }
    for w in plan.cut_indices.windows(2) {
        if w[0] >= w[1] {
            return Err(ChapterError::CutsNotMonotonic);
        }
    }

    // ----- 1. Find visible strokes in file order ----------------------------
    let mut visible_blocks: Vec<usize> = Vec::new();
    for (i, block) in rm.blocks.iter().enumerate() {
        let Block::Opaque(o) = block;
        if o.block_type != BLOCK_TYPE_SCENE_LINE_ITEM {
            continue;
        }
        let line = SceneLineItemBlock::parse(o)?;
        if !line.is_tombstoned() {
            visible_blocks.push(i);
        }
    }
    let stroke_count = visible_blocks.len();
    for &cut in &plan.cut_indices {
        if cut == 0 || cut >= stroke_count {
            return Err(ChapterError::CutOutOfBounds { cut, stroke_count });
        }
    }

    // ----- 2. Find tail of root's child sequence ---------------------------
    // Last existing root-child group's item_id becomes left_id for our first
    // new group. (CRDT sequence is left-chain based — right_id stays (0,0).)
    let mut last_root_child_item_id = CrdtId::new(0, 0);
    for block in &rm.blocks {
        let Block::Opaque(o) = block;
        if o.block_type != BLOCK_TYPE_SCENE_GROUP_ITEM {
            continue;
        }
        let g = SceneGroupItemBlock::parse(o)?;
        if g.parent_id == ROOT_NODE_ID && !g.is_tombstoned() && g.right_id == CrdtId::new(0, 0) {
            // In practice there's exactly one such terminal — last write wins.
            last_root_child_item_id = g.item_id;
        }
    }

    // ----- 3. Mint CRDT ids for new stage layers + group items -------------
    let n_stages = plan.stage_names.len();
    let stage_node_ids: Vec<CrdtId> = (0..n_stages)
        .map(|i| CrdtId::new(plan.author_byte, plan.clock_base + i as u64))
        .collect();
    let stage_group_item_ids: Vec<CrdtId> = (0..n_stages)
        .map(|i| {
            CrdtId::new(plan.author_byte, plan.clock_base + n_stages as u64 + i as u64)
        })
        .collect();

    // ----- 4. Build the new blocks (SceneTree + TreeNode + GroupItem each) -
    let mut new_scene_trees: Vec<OpaqueBlock> = Vec::with_capacity(n_stages);
    let mut new_tree_nodes: Vec<OpaqueBlock> = Vec::with_capacity(n_stages);
    let mut new_group_items: Vec<OpaqueBlock> = Vec::with_capacity(n_stages);

    let visible_clock_base = plan.clock_base + 3 * n_stages as u64; // for LWW timestamps
    for (i, name) in plan.stage_names.iter().enumerate() {
        let node_id = stage_node_ids[i];

        new_scene_trees.push(
            SceneTreeBlock {
                reserved: 0,
                min_version: 1,
                current_version: 1,
                tree_id: node_id,
                node_id: CrdtId::new(0, 0),
                is_update: true,
                parent_id: ROOT_NODE_ID,
            }
            .to_opaque(),
        );

        let visible = if plan.start_with_stage1_only_visible { i == 0 } else { true };
        new_tree_nodes.push(
            TreeNodeBlock {
                reserved: 0,
                min_version: 1,
                current_version: 1,
                node_id,
                label: LwwValue {
                    timestamp: CrdtId::new(plan.author_byte, plan.clock_base + i as u64 + 1),
                    value: name.clone(),
                },
                visible: LwwValue {
                    timestamp: CrdtId::new(plan.author_byte, visible_clock_base + i as u64),
                    value: visible,
                },
                tail: Vec::new(),
            }
            .to_opaque(),
        );

        let left = if i == 0 {
            last_root_child_item_id
        } else {
            stage_group_item_ids[i - 1]
        };
        new_group_items.push(
            SceneGroupItemBlock {
                reserved: 0,
                min_version: 1,
                current_version: 1,
                parent_id: ROOT_NODE_ID,
                item_id: stage_group_item_ids[i],
                left_id: left,
                right_id: CrdtId::new(0, 0),
                deleted_length: 0,
                value: Some(node_id),
                extra_value_data: Vec::new(),
            }
            .to_opaque(),
        );
    }

    // ----- 5. Compute stage assignments + rewrite strokes ------------------
    // Iterate cut_indices to assign each visible stroke to a stage.
    let mut stage_of = vec![0usize; stroke_count];
    let mut stage_iter = 0usize;
    let mut next_cut_idx = 0usize;
    for i in 0..stroke_count {
        while next_cut_idx < plan.cut_indices.len() && i >= plan.cut_indices[next_cut_idx] {
            stage_iter += 1;
            next_cut_idx += 1;
        }
        stage_of[i] = stage_iter;
    }

    // Group strokes by stage; within each stage, rewrite parent_id and left_id chain.
    let mut strokes_by_stage: Vec<Vec<usize>> = vec![Vec::new(); n_stages];
    for (pos, &stage) in stage_of.iter().enumerate() {
        strokes_by_stage[stage].push(pos);
    }

    let mut strokes_reassigned = 0usize;
    for (stage_idx, members) in strokes_by_stage.iter().enumerate() {
        let stage_node = stage_node_ids[stage_idx];
        let mut prev_item_id = CrdtId::new(0, 0);
        for &pos in members {
            let block_idx = visible_blocks[pos];
            let Block::Opaque(o) = &rm.blocks[block_idx];
            let mut line = SceneLineItemBlock::parse(o)?;
            line.parent_id = stage_node;
            line.left_id = prev_item_id;
            line.right_id = CrdtId::new(0, 0);
            prev_item_id = line.item_id;
            rm.blocks[block_idx] = Block::Opaque(line.to_opaque());
            strokes_reassigned += 1;
        }
    }

    // ----- 6. Hide existing non-root TreeNodeBlocks ------------------------
    // Two-pass: collect indices to mutate (immutable borrow), then mutate.
    let mut hide_targets: Vec<usize> = Vec::new();
    for (i, block) in rm.blocks.iter().enumerate() {
        let Block::Opaque(o) = block;
        if o.block_type != BLOCK_TYPE_TREE_NODE {
            continue;
        }
        let parsed = TreeNodeBlock::parse(o)?;
        if parsed.node_id == ROOT_NODE_ID {
            continue;
        }
        hide_targets.push(i);
    }
    let visibility_bump_base = plan.clock_base + 6 * n_stages as u64;
    for &i in &hide_targets {
        let Block::Opaque(o) = &rm.blocks[i];
        let mut tn = TreeNodeBlock::parse(o)?;
        tn.visible = LwwValue {
            timestamp: CrdtId::new(plan.author_byte, visibility_bump_base + i as u64),
            value: false,
        };
        rm.blocks[i] = Block::Opaque(tn.to_opaque());
    }
    let original_layers_hidden = hide_targets.len();

    // ----- 7. Splice new blocks into the right sections --------------------
    insert_after_last(&mut rm.blocks, BLOCK_TYPE_SCENE_TREE, new_scene_trees);
    insert_after_last(&mut rm.blocks, BLOCK_TYPE_TREE_NODE, new_tree_nodes);
    insert_after_last(&mut rm.blocks, BLOCK_TYPE_SCENE_GROUP_ITEM, new_group_items);

    Ok(ChapterReport {
        stages_created: n_stages,
        strokes_reassigned,
        original_layers_hidden,
    })
}

/// Insert `new_blocks` immediately after the last existing block of type
/// `block_type`. If no such block exists, append at the end.
fn insert_after_last(blocks: &mut Vec<Block>, block_type: u8, new_blocks: Vec<OpaqueBlock>) {
    if new_blocks.is_empty() {
        return;
    }
    let mut last_idx: Option<usize> = None;
    for (i, b) in blocks.iter().enumerate() {
        let Block::Opaque(o) = b;
        if o.block_type == block_type {
            last_idx = Some(i);
        }
    }
    let insert_at = last_idx.map_or(blocks.len(), |i| i + 1);
    for (offset, nb) in new_blocks.into_iter().enumerate() {
        blocks.insert(insert_at + offset, Block::Opaque(nb));
    }
}

#[cfg(test)]
mod tests {
    use super::{apply_chapter_plan, ChapterError, ChapterPlan, ROOT_NODE_ID};
    use crate::tagged::CrdtId;
    use crate::{Block, RmFile, SceneGroupItemBlock, SceneLineItemBlock, SceneTreeBlock, TreeNodeBlock};

    /// Build a tiny synthetic RmFile with `n` visible strokes under a single
    /// layer, plus root + layer TreeNode + SceneTree + GroupItem blocks. Mirrors
    /// the structural shape of a real rMPP page well enough to exercise the
    /// chapter editor.
    fn synthetic_file(n: usize) -> RmFile {
        use crate::tagged::{LwwValue, TaggedWriter};
        use crate::{OpaqueBlock, BLOCK_TYPE_SCENE_LINE_ITEM};

        let layer_id = CrdtId::new(0, 11);
        let mut blocks: Vec<Block> = Vec::new();

        // Root TreeNode
        blocks.push(Block::Opaque(
            TreeNodeBlock {
                reserved: 0,
                min_version: 1,
                current_version: 1,
                node_id: ROOT_NODE_ID,
                label: LwwValue { timestamp: CrdtId::new(0, 0), value: String::new() },
                visible: LwwValue { timestamp: CrdtId::new(0, 0), value: true },
                tail: Vec::new(),
            }
            .to_opaque(),
        ));
        // SceneTree declaring layer
        blocks.push(Block::Opaque(
            SceneTreeBlock {
                reserved: 0,
                min_version: 1,
                current_version: 1,
                tree_id: layer_id,
                node_id: CrdtId::new(0, 0),
                is_update: true,
                parent_id: ROOT_NODE_ID,
            }
            .to_opaque(),
        ));
        // Layer TreeNode
        blocks.push(Block::Opaque(
            TreeNodeBlock {
                reserved: 0,
                min_version: 1,
                current_version: 1,
                node_id: layer_id,
                label: LwwValue { timestamp: CrdtId::new(1, 5), value: "OriginalLayer".to_string() },
                visible: LwwValue { timestamp: CrdtId::new(0, 0), value: true },
                tail: Vec::new(),
            }
            .to_opaque(),
        ));
        // GroupItem placing layer under root
        blocks.push(Block::Opaque(
            SceneGroupItemBlock {
                reserved: 0,
                min_version: 1,
                current_version: 1,
                parent_id: ROOT_NODE_ID,
                item_id: CrdtId::new(0, 13),
                left_id: CrdtId::new(0, 0),
                right_id: CrdtId::new(0, 0),
                deleted_length: 0,
                value: Some(layer_id),
                extra_value_data: Vec::new(),
            }
            .to_opaque(),
        ));
        // n strokes under that layer
        let mut prev = CrdtId::new(0, 0);
        for i in 0..n {
            let item_id = CrdtId::new(1, 100 + i as u64);
            blocks.push(Block::Opaque(
                SceneLineItemBlock {
                    reserved: 0,
                    min_version: 2,
                    current_version: 2,
                    parent_id: layer_id,
                    item_id,
                    left_id: prev,
                    right_id: CrdtId::new(0, 0),
                    deleted_length: 0,
                    value_tail: {
                        // Minimal value subblock — just enough bytes that
                        // SceneLineItemBlock::parse + to_opaque round-trips.
                        let mut w = TaggedWriter::new();
                        w.write_raw(&[]); // empty tail is fine
                        w.into_bytes()
                    },
                }
                .to_opaque(),
            ));
            prev = item_id;
        }
        // Suppress unused-import warning from OpaqueBlock in the helper since
        // we wrap everything in Block::Opaque.
        let _ = OpaqueBlock {
            reserved: 0,
            min_version: 0,
            current_version: 0,
            block_type: BLOCK_TYPE_SCENE_LINE_ITEM,
            payload: Vec::new(),
        };

        RmFile { version: 6, blocks }
    }

    #[test]
    fn rejects_zero_stages() {
        let mut rm = synthetic_file(2);
        let err = apply_chapter_plan(&mut rm, &ChapterPlan::default()).unwrap_err();
        assert!(matches!(err, ChapterError::ZeroStages));
    }

    #[test]
    fn rejects_cut_count_mismatch() {
        let mut rm = synthetic_file(4);
        let plan = ChapterPlan {
            stage_names: vec!["A".into(), "B".into(), "C".into()],
            cut_indices: vec![2], // need 2 cuts for 3 stages
            ..Default::default()
        };
        let err = apply_chapter_plan(&mut rm, &plan).unwrap_err();
        assert!(matches!(err, ChapterError::CutCountMismatch { stages: 3, cuts: 1 }));
    }

    #[test]
    fn rejects_out_of_bounds_cut() {
        let mut rm = synthetic_file(2);
        let plan = ChapterPlan {
            stage_names: vec!["A".into(), "B".into()],
            cut_indices: vec![5],
            ..Default::default()
        };
        let err = apply_chapter_plan(&mut rm, &plan).unwrap_err();
        assert!(matches!(err, ChapterError::CutOutOfBounds { cut: 5, .. }));
    }

    #[test]
    fn single_stage_collects_all_strokes() {
        let mut rm = synthetic_file(3);
        let plan = ChapterPlan {
            stage_names: vec!["All".into()],
            cut_indices: vec![],
            ..Default::default()
        };
        let report = apply_chapter_plan(&mut rm, &plan).unwrap();
        assert_eq!(report.stages_created, 1);
        assert_eq!(report.strokes_reassigned, 3);
        assert_eq!(report.original_layers_hidden, 1);

        // All visible strokes should now point at the new stage layer.
        let new_layer_id = CrdtId::new(1, 10_000);
        for b in &rm.blocks {
            let Block::Opaque(o) = b;
            if o.block_type != crate::BLOCK_TYPE_SCENE_LINE_ITEM {
                continue;
            }
            let line = SceneLineItemBlock::parse(o).unwrap();
            if !line.is_tombstoned() {
                assert_eq!(line.parent_id, new_layer_id);
            }
        }
    }

    #[test]
    fn two_stages_split_strokes() {
        let mut rm = synthetic_file(4);
        let plan = ChapterPlan {
            stage_names: vec!["Stage1".into(), "Stage2".into()],
            cut_indices: vec![2],
            ..Default::default()
        };
        let report = apply_chapter_plan(&mut rm, &plan).unwrap();
        assert_eq!(report.strokes_reassigned, 4);

        let stage1_id = CrdtId::new(1, 10_000);
        let stage2_id = CrdtId::new(1, 10_001);
        let mut visible_lines: Vec<_> = rm
            .blocks
            .iter()
            .filter_map(|b| {
                let Block::Opaque(o) = b;
                if o.block_type != crate::BLOCK_TYPE_SCENE_LINE_ITEM {
                    return None;
                }
                let line = SceneLineItemBlock::parse(o).unwrap();
                (!line.is_tombstoned()).then_some(line)
            })
            .collect();
        // Preserve file order.
        visible_lines.sort_by_key(|l| l.item_id);
        assert_eq!(visible_lines[0].parent_id, stage1_id);
        assert_eq!(visible_lines[1].parent_id, stage1_id);
        assert_eq!(visible_lines[2].parent_id, stage2_id);
        assert_eq!(visible_lines[3].parent_id, stage2_id);

        // First stage's first stroke has left=(0,0); second stroke chains.
        assert_eq!(visible_lines[0].left_id, CrdtId::new(0, 0));
        assert_eq!(visible_lines[1].left_id, visible_lines[0].item_id);
        assert_eq!(visible_lines[2].left_id, CrdtId::new(0, 0));
        assert_eq!(visible_lines[3].left_id, visible_lines[2].item_id);
    }

    #[test]
    fn stage1_visible_others_hidden_by_default() {
        let mut rm = synthetic_file(3);
        let plan = ChapterPlan {
            stage_names: vec!["S1".into(), "S2".into(), "S3".into()],
            cut_indices: vec![1, 2],
            ..Default::default()
        };
        apply_chapter_plan(&mut rm, &plan).unwrap();

        let mut found_visible_stage = false;
        let mut found_hidden_stage = false;
        for b in &rm.blocks {
            let Block::Opaque(o) = b;
            if o.block_type != crate::BLOCK_TYPE_TREE_NODE {
                continue;
            }
            let tn = TreeNodeBlock::parse(o).unwrap();
            if tn.label.value == "S1" {
                assert!(tn.visible.value, "S1 should be visible");
                found_visible_stage = true;
            } else if tn.label.value == "S2" || tn.label.value == "S3" {
                assert!(!tn.visible.value, "{} should be hidden", tn.label.value);
                found_hidden_stage = true;
            }
        }
        assert!(found_visible_stage);
        assert!(found_hidden_stage);
    }

    #[test]
    fn full_file_still_parses_after_plan() {
        let mut rm = synthetic_file(5);
        let plan = ChapterPlan {
            stage_names: vec!["A".into(), "B".into()],
            cut_indices: vec![3],
            ..Default::default()
        };
        apply_chapter_plan(&mut rm, &plan).unwrap();

        // Re-serialise and re-parse to confirm the resulting file is well-formed.
        let bytes = rm.write();
        let reparsed = RmFile::read(&bytes).unwrap();
        assert_eq!(reparsed.version, 6);
        // We added 3 blocks per stage (SceneTree + TreeNode + GroupItem) × 2 = 6
        // new blocks; the original synthetic file had 4 (root + scene tree +
        // layer + group) + 5 strokes = 9.
        assert_eq!(reparsed.blocks.len(), 9 + 6);
    }
}
