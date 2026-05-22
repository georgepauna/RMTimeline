//! Backend binary for the RMTimeline rm-appload app.
//!
//! Receives typed messages from the QML frontend over the appload Unix-socket
//! protocol and answers with JSON-encoded responses. Each handler walks the
//! on-device xochitl notebook directory and (for `APPLY_PLAN`) calls into the
//! `rm-blocks` chapter editor.

use std::path::{Path, PathBuf};

use appload_client::{
    AppLoad, AppLoadBackend, BackendReplier, Message, MSG_SYSTEM_NEW_COORDINATOR,
};
use async_trait::async_trait;
use rm_blocks::{
    apply_chapter_plan, apply_layer_assignment, Block, ChapterPlan, LayerAssignment, LayerSpec,
    RmFile, SceneGroupItemBlock, SceneLineItemBlock,
};
use std::collections::HashSet;
use serde::{Deserialize, Serialize};

/// Root of the device's notebook directory.
const NOTEBOOK_ROOT: &str = "/home/root/.local/share/remarkable/xochitl";

/// Custom message types. Frontend-to-backend are odd-numbered ranges 1..99,
/// backend-to-frontend are 100..199. `MSG_SYSTEM_*` IDs (0xFFFF_FFFE+) are
/// reserved by appload and handled separately.
mod msg {
    pub const FRONTEND_LIST_NOTEBOOKS: u32 = 1;
    pub const FRONTEND_LIST_PAGES: u32 = 2;
    pub const FRONTEND_APPLY_PLAN: u32 = 3;
    pub const FRONTEND_PREPARE_REVIEW: u32 = 4;
    pub const FRONTEND_RESTORE_BACKUP: u32 = 5;
    pub const FRONTEND_GET_STROKES: u32 = 6;
    pub const FRONTEND_APPLY_LAYERS: u32 = 7;

    pub const BACKEND_STATUS: u32 = 110;
    pub const BACKEND_NOTEBOOK_LIST: u32 = 120;
    pub const BACKEND_PAGE_LIST: u32 = 121;
    pub const BACKEND_APPLY_RESULT: u32 = 130;
    pub const BACKEND_PREPARE_RESULT: u32 = 131;
    pub const BACKEND_RESTORE_RESULT: u32 = 132;
    pub const BACKEND_STROKES_RESULT: u32 = 140;
    pub const BACKEND_LAYERS_RESULT: u32 = 150;
    pub const BACKEND_ERROR: u32 = 199;
}

/// Notebook summary sent in `NOTEBOOK_LIST` payload.
#[derive(Debug, Clone, Serialize)]
struct NotebookSummary {
    uuid: String,
    name: String,
    page_count: usize,
}

/// Per-page summary sent in `PAGE_LIST` payload.
#[derive(Debug, Clone, Serialize)]
struct PageSummary {
    page_uuid: String,
    /// Page number, 1-based, in the notebook's user-visible order.
    page_number: usize,
    /// Total visible strokes (excludes tombstones).
    stroke_count: usize,
    /// Number of `TreeNodeBlock` non-root layers currently in the page.
    layer_count: usize,
    /// Absolute path of xochitl's pre-rendered thumbnail PNG.
    thumbnail_path: String,
}

/// Request payload for `APPLY_PLAN`. Mirrors `ChapterPlan` from rm-blocks.
#[derive(Debug, Clone, Deserialize)]
struct ApplyPlanRequest {
    notebook_uuid: String,
    page_uuid: String,
    cut_indices: Vec<usize>,
    stage_names: Vec<String>,
}

/// Reply payload for `APPLY_PLAN`.
#[derive(Debug, Clone, Serialize)]
struct ApplyPlanReply {
    success: bool,
    message: String,
    stages_created: usize,
    strokes_reassigned: usize,
}

/// Request payload for `PREPARE_REVIEW` and `RESTORE_BACKUP`.
#[derive(Debug, Clone, Deserialize)]
struct PageRequest {
    notebook_uuid: String,
    page_uuid: String,
}

/// Reply payload for `PREPARE_REVIEW`.
#[derive(Debug, Clone, Serialize)]
struct PrepareReviewReply {
    success: bool,
    message: String,
    stroke_count: usize,
}

/// Reply payload for `RESTORE_BACKUP`.
#[derive(Debug, Clone, Serialize)]
struct RestoreReply {
    success: bool,
    message: String,
}

/// One layer in an `APPLY_LAYERS` request.
#[derive(Debug, Clone, Deserialize)]
struct LayerIn {
    name: String,
    visible: bool,
    /// Half-open `[start, end)` ranges into the chronological visible-stroke list.
    ranges: Vec<[usize; 2]>,
}

/// Request payload for `APPLY_LAYERS`.
#[derive(Debug, Clone, Deserialize)]
struct ApplyLayersRequest {
    notebook_uuid: String,
    page_uuid: String,
    layers: Vec<LayerIn>,
}

/// Reply payload for `APPLY_LAYERS`.
#[derive(Debug, Clone, Serialize)]
struct ApplyLayersReply {
    success: bool,
    message: String,
    layers_created: usize,
    strokes_reassigned: usize,
    strokes_unassigned: usize,
}

struct RmTimelineBackend;

#[async_trait]
impl AppLoadBackend for RmTimelineBackend {
    async fn handle_message(
        &mut self,
        replier: &BackendReplier<RmTimelineBackend>,
        message: Message,
    ) {
        match message.msg_type {
            MSG_SYSTEM_NEW_COORDINATOR => {
                eprintln!("[rmtimeline-backend] frontend connected");
                let _ = replier.send_message(msg::BACKEND_STATUS, "rmtimeline-backend ready");
            }
            msg::FRONTEND_LIST_NOTEBOOKS => self.handle_list_notebooks(replier),
            msg::FRONTEND_LIST_PAGES => self.handle_list_pages(replier, &message.contents),
            msg::FRONTEND_APPLY_PLAN => self.handle_apply_plan(replier, &message.contents),
            msg::FRONTEND_PREPARE_REVIEW => self.handle_prepare_review(replier, &message.contents),
            msg::FRONTEND_RESTORE_BACKUP => self.handle_restore_backup(replier, &message.contents),
            msg::FRONTEND_GET_STROKES => self.handle_get_strokes(replier, &message.contents),
            msg::FRONTEND_APPLY_LAYERS => self.handle_apply_layers(replier, &message.contents),
            other => {
                eprintln!("[rmtimeline-backend] unknown msg_type {other}");
                let _ = replier.send_message(
                    msg::BACKEND_ERROR,
                    &format!("unknown msg_type {other}"),
                );
            }
        }
    }
}

impl RmTimelineBackend {
    fn handle_list_notebooks(&self, replier: &BackendReplier<RmTimelineBackend>) {
        match list_notebooks(Path::new(NOTEBOOK_ROOT)) {
            Ok(notebooks) => {
                let json = serde_json::to_string(&notebooks).unwrap_or_else(|e| {
                    eprintln!("[rmtimeline-backend] notebook list serialise: {e}");
                    "[]".to_string()
                });
                let _ = replier.send_message(msg::BACKEND_NOTEBOOK_LIST, &json);
            }
            Err(e) => {
                let _ = replier.send_message(
                    msg::BACKEND_ERROR,
                    &format!("list_notebooks failed: {e}"),
                );
            }
        }
    }

    fn handle_list_pages(&self, replier: &BackendReplier<RmTimelineBackend>, payload: &str) {
        // Payload is the notebook UUID as a bare string (not JSON).
        let uuid = payload.trim();
        match list_pages(Path::new(NOTEBOOK_ROOT), uuid) {
            Ok(pages) => {
                let json = serde_json::to_string(&pages).unwrap_or_else(|e| {
                    eprintln!("[rmtimeline-backend] page list serialise: {e}");
                    "[]".to_string()
                });
                let _ = replier.send_message(msg::BACKEND_PAGE_LIST, &json);
            }
            Err(e) => {
                let _ = replier.send_message(
                    msg::BACKEND_ERROR,
                    &format!("list_pages({uuid}) failed: {e}"),
                );
            }
        }
    }

    fn handle_apply_plan(&self, replier: &BackendReplier<RmTimelineBackend>, payload: &str) {
        let req: ApplyPlanRequest = match serde_json::from_str(payload) {
            Ok(r) => r,
            Err(e) => {
                let _ = replier.send_message(
                    msg::BACKEND_ERROR,
                    &format!("apply_plan bad JSON: {e}"),
                );
                return;
            }
        };

        let rm_path = page_rm_path(Path::new(NOTEBOOK_ROOT), &req.notebook_uuid, &req.page_uuid);
        let bytes = match std::fs::read(&rm_path) {
            Ok(b) => b,
            Err(e) => {
                let _ = replier.send_message(
                    msg::BACKEND_ERROR,
                    &format!("read {} failed: {e}", rm_path.display()),
                );
                return;
            }
        };
        let mut rm = match RmFile::read(&bytes) {
            Ok(rm) => rm,
            Err(e) => {
                let _ = replier.send_message(
                    msg::BACKEND_ERROR,
                    &format!("parse {} failed: {e}", rm_path.display()),
                );
                return;
            }
        };

        let plan = ChapterPlan {
            stage_names: req.stage_names,
            cut_indices: req.cut_indices,
            clock_base: 10_000,
            author_byte: 1,
            start_with_stage1_only_visible: true,
        };

        let report = match apply_chapter_plan(&mut rm, &plan) {
            Ok(r) => r,
            Err(e) => {
                let _ = replier.send_message(
                    msg::BACKEND_ERROR,
                    &format!("apply_chapter_plan failed: {e}"),
                );
                return;
            }
        };

        if let Err(e) = backup_then_write(&rm_path, &rm) {
            let _ = replier.send_message(msg::BACKEND_ERROR, &e);
            return;
        }
        let out_bytes = rm.write();

        let reply = ApplyPlanReply {
            success: true,
            message: format!(
                "Wrote {} bytes ({} stages, {} strokes reassigned)",
                out_bytes.len(),
                report.stages_created,
                report.strokes_reassigned
            ),
            stages_created: report.stages_created,
            strokes_reassigned: report.strokes_reassigned,
        };
        let json = serde_json::to_string(&reply).unwrap_or_else(|_| "{}".to_string());
        let _ = replier.send_message(msg::BACKEND_APPLY_RESULT, &json);
    }

    fn handle_prepare_review(&self, replier: &BackendReplier<RmTimelineBackend>, payload: &str) {
        let req: PageRequest = match serde_json::from_str(payload) {
            Ok(r) => r,
            Err(e) => {
                let _ = replier.send_message(
                    msg::BACKEND_ERROR,
                    &format!("prepare_review bad JSON: {e}"),
                );
                return;
            }
        };
        let rm_path = page_rm_path(Path::new(NOTEBOOK_ROOT), &req.notebook_uuid, &req.page_uuid);
        let bytes = match std::fs::read(&rm_path) {
            Ok(b) => b,
            Err(e) => {
                let _ = replier.send_message(
                    msg::BACKEND_ERROR,
                    &format!("read {} failed: {e}", rm_path.display()),
                );
                return;
            }
        };
        let mut rm = match RmFile::read(&bytes) {
            Ok(rm) => rm,
            Err(e) => {
                let _ = replier.send_message(
                    msg::BACKEND_ERROR,
                    &format!("parse {} failed: {e}", rm_path.display()),
                );
                return;
            }
        };

        // Count strokes to size the plan. We rewrite as N stages with one stroke each.
        let stroke_count = rm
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

        if stroke_count == 0 {
            let _ = replier.send_message(
                msg::BACKEND_ERROR,
                "page has no visible strokes — nothing to prepare",
            );
            return;
        }

        // Zero-pad layer names so xochitl's layer panel sorts them sensibly.
        let width = stroke_count.to_string().len();
        let stage_names: Vec<String> = (1..=stroke_count)
            .map(|i| format!("Stroke {i:0width$}", width = width))
            .collect();
        let cut_indices: Vec<usize> = (1..stroke_count).collect();

        let plan = ChapterPlan {
            stage_names,
            cut_indices,
            clock_base: 20_000, // distinct from APPLY_PLAN's 10_000 so re-runs don't collide
            author_byte: 1,
            // ALL stages visible by default — that's the whole point of review mode,
            // user toggles them off one by one to find their cut.
            start_with_stage1_only_visible: false,
        };

        if let Err(e) = apply_chapter_plan(&mut rm, &plan) {
            let _ = replier.send_message(
                msg::BACKEND_ERROR,
                &format!("prepare_review apply_chapter_plan failed: {e}"),
            );
            return;
        }

        if let Err(e) = backup_then_write(&rm_path, &rm) {
            let _ = replier.send_message(msg::BACKEND_ERROR, &e);
            return;
        }
        let out_bytes = rm.write();
        let reply = PrepareReviewReply {
            success: true,
            message: format!(
                "Wrote {} bytes; layer panel now has {} per-stroke layers (all visible)",
                out_bytes.len(),
                stroke_count
            ),
            stroke_count,
        };
        let json = serde_json::to_string(&reply).unwrap_or_else(|_| "{}".to_string());
        let _ = replier.send_message(msg::BACKEND_PREPARE_RESULT, &json);
    }

    fn handle_apply_layers(&self, replier: &BackendReplier<RmTimelineBackend>, payload: &str) {
        let req: ApplyLayersRequest = match serde_json::from_str(payload) {
            Ok(r) => r,
            Err(e) => {
                let _ = replier.send_message(
                    msg::BACKEND_ERROR,
                    &format!("apply_layers bad JSON: {e}"),
                );
                return;
            }
        };
        let rm_path = page_rm_path(Path::new(NOTEBOOK_ROOT), &req.notebook_uuid, &req.page_uuid);
        let bytes = match std::fs::read(&rm_path) {
            Ok(b) => b,
            Err(e) => {
                let _ = replier.send_message(
                    msg::BACKEND_ERROR,
                    &format!("read {} failed: {e}", rm_path.display()),
                );
                return;
            }
        };
        let mut rm = match RmFile::read(&bytes) {
            Ok(rm) => rm,
            Err(e) => {
                let _ = replier.send_message(
                    msg::BACKEND_ERROR,
                    &format!("parse {} failed: {e}", rm_path.display()),
                );
                return;
            }
        };

        let layer_specs: Vec<LayerSpec> = req
            .layers
            .into_iter()
            .map(|l| LayerSpec {
                name: l.name,
                visible: l.visible,
                ranges: l.ranges.into_iter().map(|r| (r[0], r[1])).collect(),
            })
            .collect();
        let assignment = LayerAssignment {
            layers: layer_specs,
            clock_base: 10_000,
            author_byte: 1,
        };

        let report = match apply_layer_assignment(&mut rm, &assignment) {
            Ok(r) => r,
            Err(e) => {
                let _ = replier.send_message(
                    msg::BACKEND_ERROR,
                    &format!("apply_layer_assignment failed: {e}"),
                );
                return;
            }
        };

        if let Err(e) = backup_then_write(&rm_path, &rm) {
            let _ = replier.send_message(msg::BACKEND_ERROR, &e);
            return;
        }
        let out_bytes = rm.write();
        let reply = ApplyLayersReply {
            success: true,
            message: format!(
                "Wrote {} bytes ({} layers, {} strokes reassigned, {} unassigned)",
                out_bytes.len(),
                report.layers_created,
                report.strokes_reassigned,
                report.strokes_unassigned
            ),
            layers_created: report.layers_created,
            strokes_reassigned: report.strokes_reassigned,
            strokes_unassigned: report.strokes_unassigned,
        };
        let json = serde_json::to_string(&reply).unwrap_or_else(|_| "{}".to_string());
        let _ = replier.send_message(msg::BACKEND_LAYERS_RESULT, &json);
    }

    fn handle_get_strokes(&self, replier: &BackendReplier<RmTimelineBackend>, payload: &str) {
        let req: PageRequest = match serde_json::from_str(payload) {
            Ok(r) => r,
            Err(e) => {
                let _ = replier.send_message(
                    msg::BACKEND_ERROR,
                    &format!("get_strokes bad JSON: {e}"),
                );
                return;
            }
        };
        let rm_path = page_rm_path(Path::new(NOTEBOOK_ROOT), &req.notebook_uuid, &req.page_uuid);
        let bytes = match std::fs::read(&rm_path) {
            Ok(b) => b,
            Err(e) => {
                let _ = replier.send_message(
                    msg::BACKEND_ERROR,
                    &format!("read {} failed: {e}", rm_path.display()),
                );
                return;
            }
        };
        let rm = match RmFile::read(&bytes) {
            Ok(rm) => rm,
            Err(e) => {
                let _ = replier.send_message(
                    msg::BACKEND_ERROR,
                    &format!("parse {} failed: {e}", rm_path.display()),
                );
                return;
            }
        };

        let payload = build_strokes_payload(&rm);
        let json = serde_json::to_string(&payload).unwrap_or_else(|_| "{}".to_string());
        let _ = replier.send_message(msg::BACKEND_STROKES_RESULT, &json);
    }

    fn handle_restore_backup(&self, replier: &BackendReplier<RmTimelineBackend>, payload: &str) {
        let req: PageRequest = match serde_json::from_str(payload) {
            Ok(r) => r,
            Err(e) => {
                let _ = replier.send_message(
                    msg::BACKEND_ERROR,
                    &format!("restore_backup bad JSON: {e}"),
                );
                return;
            }
        };
        let rm_path = page_rm_path(Path::new(NOTEBOOK_ROOT), &req.notebook_uuid, &req.page_uuid);
        let backup_path = backup_path_for(&rm_path);
        if !backup_path.exists() {
            let _ = replier.send_message(
                msg::BACKEND_ERROR,
                &format!("no backup at {}", backup_path.display()),
            );
            return;
        }
        if let Err(e) = std::fs::copy(&backup_path, &rm_path) {
            let _ = replier.send_message(
                msg::BACKEND_ERROR,
                &format!("restore copy failed: {e}"),
            );
            return;
        }
        let reply = RestoreReply {
            success: true,
            message: format!("Restored from {}", backup_path.display()),
        };
        let json = serde_json::to_string(&reply).unwrap_or_else(|_| "{}".to_string());
        let _ = replier.send_message(msg::BACKEND_RESTORE_RESULT, &json);
    }
}

/// Per-stroke geometry sent in the `STROKES_RESULT` payload.
#[derive(Debug, Clone, Serialize)]
struct StrokeOut {
    /// Stable item id pair (author, clock) — used by QML to correlate strokes
    /// with cut decisions.
    item_id: (u8, u64),
    /// CRDT id of the layer this stroke is currently a child of. QML uses this
    /// to initialise the layer plan from the file's existing structure.
    parent: (u8, u64),
    /// PenColor enum value (0=Black, 1=Gray, ..., 9=Highlight, ...). Frontend
    /// can colour-code per stroke.
    color: u32,
    /// Pen enum value (0=Brush, 2=Ballpoint, 4=Fineliner, 5=Highlighter, ...).
    tool: u32,
    /// Flattened `[x, y, x, y, ...]` coordinates in page coordinates. The v6
    /// Line v2 convention has `x` centred on the page; QML adds `page_width/2`
    /// before drawing.
    points: Vec<f32>,
}

/// Existing layer info sent alongside the strokes so the QML frontend can
/// pre-fill its layer plan from the file's current state.
#[derive(Debug, Clone, Serialize)]
struct LayerOut {
    node_id: (u8, u64),
    name: String,
    visible: bool,
}

/// Top-level payload of `STROKES_RESULT`.
#[derive(Debug, Clone, Serialize)]
struct StrokesPayload {
    layers: Vec<LayerOut>,
    strokes: Vec<StrokeOut>,
}


fn build_strokes_payload(rm: &RmFile) -> StrokesPayload {
    // Surface only LIVE layers: TreeNodeBlocks whose node_id is referenced as
    // the `value` of a non-tombstoned root-child SceneGroupItemBlock. The
    // chapter editor tombstones-in-place (leaving orphan TreeNodeBlocks behind)
    // so xochitl's CRDT cache merge stays correct; if we surfaced orphans here,
    // the QML side would re-feed them into the next Apply and the layer count
    // would double on every cycle.
    let live_node_ids = live_layer_node_ids(rm);
    let mut layers = Vec::new();
    for block in &rm.blocks {
        let Block::Opaque(o) = block;
        if o.block_type != rm_blocks::BLOCK_TYPE_TREE_NODE {
            continue;
        }
        let Ok(tn) = rm_blocks::TreeNodeBlock::parse(o) else { continue };
        if tn.node_id == rm_blocks::ROOT_NODE_ID {
            continue;
        }
        if !live_node_ids.contains(&tn.node_id) {
            continue;
        }
        layers.push(LayerOut {
            node_id: (tn.node_id.part1, tn.node_id.part2),
            name: tn.label.value.clone(),
            visible: tn.visible.value,
        });
    }

    let mut strokes = Vec::new();
    for block in &rm.blocks {
        let Block::Opaque(o) = block;
        if o.block_type != rm_blocks::BLOCK_TYPE_SCENE_LINE_ITEM {
            continue;
        }
        let Ok(line_block) = SceneLineItemBlock::parse(o) else { continue };
        if line_block.is_tombstoned() {
            continue;
        }
        let Ok(Some(geometry)) = line_block.parse_line() else { continue };
        let mut flat = Vec::with_capacity(geometry.points.len() * 2);
        for p in &geometry.points {
            flat.push(p.x);
            flat.push(p.y);
        }
        strokes.push(StrokeOut {
            item_id: (line_block.item_id.part1, line_block.item_id.part2),
            parent: (line_block.parent_id.part1, line_block.parent_id.part2),
            color: geometry.color,
            tool: geometry.tool,
            points: flat,
        });
    }

    StrokesPayload { layers, strokes }
}

fn backup_path_for(rm_path: &Path) -> PathBuf {
    rm_path.with_extension("rm.rmtimeline.bak")
}

/// Ensure a `.rmtimeline.bak` exists alongside `rm_path` (created from the
/// current on-disk file if not), then serialise `rm` and overwrite `rm_path`.
/// Used by both `APPLY_PLAN` and `PREPARE_REVIEW` so the backup always
/// captures the pre-tool state, not an intermediate edit.
fn backup_then_write(rm_path: &Path, rm: &RmFile) -> Result<(), String> {
    let backup_path = backup_path_for(rm_path);
    if !backup_path.exists() {
        std::fs::copy(rm_path, &backup_path)
            .map_err(|e| format!("backup {} failed: {e}", backup_path.display()))?;
    }
    let out_bytes = rm.write();
    std::fs::write(rm_path, &out_bytes)
        .map_err(|e| format!("write {} failed: {e}", rm_path.display()))?;
    Ok(())
}

/// Walk `root`, return all documents (not folders, not deleted). One entry per
/// `*.metadata` file whose JSON has `"type": "DocumentType"` and not `"deleted": true`.
fn list_notebooks(root: &Path) -> std::io::Result<Vec<NotebookSummary>> {
    let mut out = Vec::new();
    for entry in std::fs::read_dir(root)? {
        let entry = entry?;
        let path = entry.path();
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else { continue };
        if !name.ends_with(".metadata") {
            continue;
        }
        let uuid = name.trim_end_matches(".metadata").to_string();
        let bytes = match std::fs::read(&path) {
            Ok(b) => b,
            Err(_) => continue,
        };
        let meta: serde_json::Value = match serde_json::from_slice(&bytes) {
            Ok(v) => v,
            Err(_) => continue,
        };
        if meta.get("type").and_then(|v| v.as_str()) != Some("DocumentType") {
            continue;
        }
        if meta.get("deleted").and_then(|v| v.as_bool()).unwrap_or(false) {
            continue;
        }
        let visible_name = meta
            .get("visibleName")
            .and_then(|v| v.as_str())
            .unwrap_or("(unnamed)")
            .to_string();

        // page count: from the .content JSON's cPages.pages array.
        let content_path = root.join(format!("{uuid}.content"));
        let page_count = match std::fs::read(&content_path) {
            Ok(b) => match serde_json::from_slice::<serde_json::Value>(&b) {
                Ok(c) => c
                    .pointer("/cPages/pages")
                    .and_then(|v| v.as_array())
                    .map(|a| a.len())
                    .or_else(|| {
                        c.get("pages").and_then(|v| v.as_array()).map(|a| a.len())
                    })
                    .unwrap_or(0),
                Err(_) => 0,
            },
            Err(_) => 0,
        };

        out.push(NotebookSummary { uuid, name: visible_name, page_count });
    }
    out.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    Ok(out)
}

/// For a given notebook, walk its `.content` file's page list, then for each
/// page open the `.rm` to count visible strokes and named (non-root) layers.
fn list_pages(root: &Path, notebook_uuid: &str) -> std::io::Result<Vec<PageSummary>> {
    let content_path = root.join(format!("{notebook_uuid}.content"));
    let content_bytes = std::fs::read(&content_path)?;
    let content: serde_json::Value = serde_json::from_slice(&content_bytes)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;

    // Page ids live at /cPages/pages[*]/id (firmware 3.x). Older firmwares used /pages
    // as a flat list of UUID strings — handle both.
    let page_uuids: Vec<String> = content
        .pointer("/cPages/pages")
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|p| p.get("id").and_then(|v| v.as_str()).map(String::from))
                .collect()
        })
        .or_else(|| {
            content.get("pages").and_then(|v| v.as_array()).map(|arr| {
                arr.iter().filter_map(|v| v.as_str().map(String::from)).collect()
            })
        })
        .unwrap_or_default();

    let mut out = Vec::with_capacity(page_uuids.len());
    for (idx, page_uuid) in page_uuids.iter().enumerate() {
        let rm_path = page_rm_path(root, notebook_uuid, page_uuid);
        let (stroke_count, layer_count) = match count_strokes_and_layers(&rm_path) {
            Ok(t) => t,
            Err(_) => (0, 0),
        };
        let thumbnail_path = root
            .join(format!("{notebook_uuid}.thumbnails"))
            .join(format!("{page_uuid}.png"))
            .to_string_lossy()
            .into_owned();
        out.push(PageSummary {
            page_uuid: page_uuid.clone(),
            page_number: idx + 1,
            stroke_count,
            layer_count,
            thumbnail_path,
        });
    }
    Ok(out)
}

fn count_strokes_and_layers(rm_path: &Path) -> std::io::Result<(usize, usize)> {
    let bytes = std::fs::read(rm_path)?;
    let rm = RmFile::read(&bytes)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, format!("{e}")))?;
    let mut strokes = 0usize;
    for block in &rm.blocks {
        let Block::Opaque(o) = block;
        if o.block_type == rm_blocks::BLOCK_TYPE_SCENE_LINE_ITEM {
            if let Ok(line) = SceneLineItemBlock::parse(o) {
                if !line.is_tombstoned() {
                    strokes += 1;
                }
            }
        }
    }
    // Layer count = number of LIVE root-child SceneGroupItemBlocks. Orphaned
    // TreeNodeBlocks left over from prior Apply cycles don't count — see the
    // note in build_strokes_payload.
    let layers = live_layer_node_ids(&rm).len();
    Ok((strokes, layers))
}

/// CRDT ids of layers that are currently placed under root by a non-tombstoned
/// SceneGroupItemBlock. This is the set xochitl shows in its layer panel.
fn live_layer_node_ids(rm: &RmFile) -> HashSet<rm_blocks::CrdtId> {
    let mut live = HashSet::new();
    for block in &rm.blocks {
        let Block::Opaque(o) = block;
        if o.block_type != rm_blocks::BLOCK_TYPE_SCENE_GROUP_ITEM {
            continue;
        }
        let Ok(g) = SceneGroupItemBlock::parse(o) else { continue };
        if g.parent_id != rm_blocks::ROOT_NODE_ID || g.is_tombstoned() {
            continue;
        }
        if let Some(v) = g.value {
            live.insert(v);
        }
    }
    live
}

fn page_rm_path(root: &Path, notebook_uuid: &str, page_uuid: &str) -> PathBuf {
    root.join(notebook_uuid).join(format!("{page_uuid}.rm"))
}

#[tokio::main]
async fn main() {
    AppLoad::new(RmTimelineBackend)
        .expect("create AppLoad client")
        .run()
        .await
        .expect("run AppLoad client");
}
