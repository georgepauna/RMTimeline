# RMTimeline

A tool to **slice a finished reMarkable note into presentation reveal stages, retroactively.**

Motivating use case: draft a whole presentation freehand on the tablet, then use this tool to chop the stroke stream into chapters (build animations / reveals). Solves "I forgot to make layers before I started drawing." Output is a layered `.rm` file the user presents from on the tablet itself, toggling layer visibility per stage.

This file is the entrypoint for any new session. It captures decisions reached so far, the current open questions, and where to start.

---

## Status

**v0 functional and visually complete (May 2026).** Full chapter editor running on rMPP — open AppLoad → RMTimeline → notebook grid → page list → detail screen with **in-app stroke rendering**, a finger-sized scrubber (90px round handle, 28px track, ±1/±10 stepper buttons) that reveals strokes chronologically, and "Use scrub @ K" to record cut points. Tap Apply, close the app, open the notebook in xochitl, present from the layered output. Backup-restore included.

Phase 0 fully passed earlier (rmscene v0.8.0 round-trips rMPP-produced `.rm` files byte-exact, writing renamed layers + visibility-toggled layers back to the device works, concurrent writes are honored on next document open). Architecture from this file is validated end-to-end on real hardware.

Validation artifacts live under `tools/phase0/`:
- `inspect_and_roundtrip.py` — parse + write_blocks round-trip check
- `modify_layers.py` — rename layers + toggle visibility (step 3)
- `modify_layers_step4.py` — second-iteration rename + re-toggle (step 4)

Test fixture: `RMT2` notebook (UUID `5f7a0f74-146d-4297-a223-0e4de1b0754d`), 3 pages with multi-layer + multi-color content. Pulled into `fixtures/` (git-ignored).

**`remarkable_lines` Rust crate validated and rejected** (July 2023, read-only, fails to parse rMPP files). Diagnostic preserved at `tools/phase0-rust/`.

**`crates/rm-blocks` — built from scratch and proven end-to-end.** 39 unit tests passing. Modules:
- `tagged.rs` — varuint, TagType, CrdtId, LwwValue, TaggedReader/Writer (tagged-field encoding).
- `tree_node.rs` — TreeNodeBlock (layer label + visibility).
- `scene_line_item.rs` — SceneLineItemBlock (stroke parent_id, item_id, CRDT siblings, tombstones).
- `scene_tree.rs` — SceneTreeBlock (declares a tree node under a parent).
- `scene_group_item.rs` — SceneGroupItemBlock (places a tree node in a parent's child sequence).
- `chapter.rs` — `apply_chapter_plan(rm, plan)`: slices strokes into N stage layers with chained left_ids, hides originals.

Every deeply-parseable block across the RMT2 fixture (9 TreeNode + 15 SceneLineItem + 6 SceneTree + 6 SceneGroupItem = 36 total) round-trips byte-exact through our Rust code. Rust output is also parseable by rmscene without loss.

**End-to-end demonstrations on device** (verified by user, May 2026):
1. Rename + hide a single layer via Rust (`examples/rename_layer.rs`).
2. Slice page 2 into 3 stages via the chapter editor (`examples/make_chapters.rs`) — layer panel shows new stages, visibility toggling reveals strokes in the planned order.

**Next**:
1. Auto-suggest cut points from heuristics (spatial gaps between consecutive strokes, page breaks, speed shifts inferred from the `speed` field in stroke points).
2. Bootstrap rm-appload skeleton (Qt/QML frontend + Rust backend) on the rMPP.
3. Build the tap-yes/tap-no UI on top of the auto-suggested cuts.
4. Multi-page handling and Vellum packaging.

The Python phase-0 code (`tools/phase0/`) remains as the validation oracle — any Rust block-level work should be diffed against rmscene's output to confirm parity.

---

## Core decisions

### Scope: post-hoc chapter editor, not real-time replayer

- The tool ingests an `.rm` file, presents the strokes in drawing order along a scrubber, lets the user mark cut points, and exports the result.
- Originally framed as a stroke replayer; the design sharpened to a chapter editor when we realized the file already encodes stroke order — pre-authored "marker" templates would solve a problem that doesn't exist.
- The replay-style stroke-by-stroke preview is the *UI mechanism* for picking cuts, not the end product.

### The central format constraint

`.rm` files (v3, v5, v6) **do not store per-point or per-stroke wall-clock timestamps**. The v6 `timestamp` field on each `Line` is a CRDT logical ID (author byte + Lamport counter), not a time — rmscene marks it `# XXX unused` and current firmware writes a hardcoded value.

This matters less than feared because the chapter-editor scope only needs **stroke order**, which IS preserved (file order = drawing order for single-author pages; sort by CRDT `item_id` for safety).

### Target device: reMarkable Paper Pro (rMPP)

- **User has rMPP available daily**; rM2 only for occasional cross-device testing.
- **Audience: other rMPP users**, not just personal use. This forces packaging discipline.
- rMPP canvas: **1620 × 2160** (vs 1404 × 1872 on rM2). Same v6 `.rm` format, same xochitl layer model, same `/home/root/.local/share/remarkable/xochitl/` path. Color is the rMPP-specific wrinkle — see Format gotchas below.

### Output target: layered `.rm` written back to the device

One xochitl page with N named layers, one per stage. User presents by toggling layer visibility on the tablet itself. This closes the loop with the device they're already using.

Other output options considered and deferred: multi-page PDF/PPT, animated video. Layered `.rm` is the killer feature; others are easy follow-ups if needed.

### On-device architecture: XOVI + rm-appload + Vellum

The rMPP modern stack — **Toltec is dead on rMPP** (see [toltec discussion #910](https://github.com/toltec-dev/toltec/discussions/910); read-only root + `/etc` overlay-reset architecture broke Toltec's install model).

- **XOVI** ([asivery/xovi](https://github.com/asivery/xovi)) — LD_PRELOAD extension framework; foundation.
- **rm-appload** ([asivery/rm-appload](https://github.com/asivery/rm-appload)) — XOVI extension that lets your app appear in xochitl's launcher and run as a window inside xochitl. Apps live in `/home/root/xovi/exthome/appload/<app-id>/` with `manifest.json` + `resources.rcc` + optional `backend/entry` binary.
- **Vellum** ([vellum-dev/vellum](https://github.com/vellum-dev/vellum)) — package manager that replaced Toltec on rMPP. Install: `vellum add xovi rm-appload <your-app>`.
- **freeMarkable** ([wowitsjack/freeMarkable](https://github.com/wowitsjack/freeMarkable)) — host-side GUI installer, friendliest on-ramp for non-CLI users; has rMPP support as of Jan 2026.

**Key shift from rM2-era plans**: apps run *inside* xochitl, not over it. The `systemctl stop xochitl` pattern is obsolete on rMPP. xochitl keeps running; your app is a window inside it.

### Language: Rust + QML (recommended, not yet confirmed with user)

| Option | Verdict |
|---|---|
| **Rust + QML** ✓ | Single small static binary, ecosystem-native. Backend: [Lyr-7D1h/remarkable-lines](https://github.com/Lyr-7D1h/remarkable-lines) Rust crate. Likely needs fixes contributed back for v6/rMPP color. |
| C++ + QML | Most native to Qt. But no mature C++ v6 parser exists — would have to port rmscene logic ourselves. |
| Python + QML | rmscene is mature, but Python is not a first-class citizen on rMPP. Multi-MB bundled-interpreter install. Nobody else does this on the platform. |

A future session that's tempted to "just use Python because rmscene is mature" should resist — the packaging pain and audience cost are too high for a distribution-focused project.

---

## UX strategy

E Ink hates scrubbing but loves tap-to-advance. So:

- Tool **auto-suggests cut points** from heuristics over the stroke list: large spatial gaps between consecutive strokes, page transitions, big speed shifts (from the `speed` field), blank-space crossings.
- User taps through accept/reject for each candidate. Static page, two big tap targets — exactly what E Ink is good at.
- **xochitl is the renderer.** The tool never needs to draw strokes itself; it just picks cut points and writes the layered `.rm`. When the user opens the result in xochitl, it renders natively. This removes the hardest piece (on-device stroke rendering on E Ink) entirely.

---

## Phase 0 — load-bearing validation (do FIRST, before any UI)

The whole project rests on these working. Run them in order:

1. **Pull a real rMPP notebook** from the user's device — multi-layer with colored strokes if possible. The user has an rMPP daily; ask for or create a suitable test fixture.
2. **Round-trip parse**: on a laptop, parse the file with both `rmscene` v0.8.0 (Python — the oracle) AND `remarkable-lines` Rust crate (the target). Byte-diff against the original. Identify any data loss in either.
3. **Layered writeback**: modify a copy to add named layers with alternating visibility. Write back. Confirm rMPP xochitl shows the layers in its layer panel and that toggling visibility shows/hides the right strokes.
4. **Concurrent-write behavior**: with xochitl running, write to a notebook's `.rm`. Does xochitl pick up changes on next open, or overwrite them? Determines whether we need a "move the file out, edit, move it back" lock pattern.

**Failure-mode pivots:**
- `remarkable-lines` drops data → contribute fixes back, fork, or pivot to C++ + custom parser.
- xochitl doesn't honor written layers → pivot to multi-page output instead of layered output.
- xochitl overwrites concurrent writes → add a file-lock pattern.

Do not start UI work before phase 0 passes.

---

## reMarkable .rm format quick reference

### File layout per notebook on device

Location: `/home/root/.local/share/remarkable/xochitl/`. Each notebook is a UUID with sibling files:

- `<uuid>.metadata` — JSON: name, type, lastModified (epoch ms, document-level)
- `<uuid>.content` — JSON: page list with CRDT-fractional indices, templates
- `<uuid>.pagedata` — one line per page, template name
- `<uuid>/<page-uuid>.rm` — **the binary stroke data, one file per page**
- `<uuid>/<page-uuid>-metadata.json` — layer names + visibility per page
- `<uuid>.thumbnails/` — JPG per page

### v6 format (what rMPP writes)

Tagged-block container, CRDT-friendly. Block types: `MigrationInfoBlock`, `SceneTreeBlock`, `TreeNodeBlock`, `SceneGroupItemBlock`, `SceneLineItemBlock` (the strokes), `SceneGlyphItemBlock`, `RootTextBlock`, `AuthorIdsBlock`, `PageInfoBlock`, `SceneInfo`, etc. Unknown blocks should be preserved as opaque bytes for forward compatibility.

**SceneLineItemBlock subblock fields**: `tool` (Pen enum), `color` (PenColor enum), `thickness_scale`, `starting_length`, `points[]`, `timestamp: CrdtId` (unused), optional `move_id`, optional `color_rgba: uint32`.

### Format gotchas — six things every renderer gets wrong

1. **v6 has TWO Line versions with different point sizes.**
   - Line v1 (firmware 3.0 only): 24 bytes/point = 6 × float32 `(x, y, speed, direction, width, pressure)`.
   - Line v2 (firmware > 3.0, all current devices): **14 bytes/point** = float32 x, float32 y, uint16 speed, uint16 width, uint8 direction (0..255 ≈ 0..2π), uint8 pressure (0..255).
   - Dispatch on `block.current_version` inside SceneLineItemBlock, not file header.
2. **v6 Line v2 x-coordinates are CENTERED on the page**, not top-left. `x ∈ ~[-page_width/2, +page_width/2]`. Renderers must apply a half-width X offset or strokes appear shifted left.
3. **Read `color_rgba` (tag 8) FIRST, fall back to PenColor enum.** rMPP color palette exceeds the legacy enum; the optional `color_rgba` uint32 carries the true color. Highlighter with `color = HIGHLIGHT (9)` means "see color_rgba."
4. **Canvas dimensions vary**: rM1/rM2 1404 × 1872, rMPP **1620 × 2160**. Detect via SceneInfo.paper_size.
5. **Stroke order = file order**, for single-author pages (normal case). Sort by CRDT `item_id` (part1, part2 lex) for safety.
6. **Preserve unknown blocks as raw bytes.** reMarkable adds new block types between firmware releases.

### Pen enum (stable across v3/v5/v6)

`PAINTBRUSH_1=0, PENCIL_1=1, BALLPOINT_1=2, MARKER_1=3, FINELINER_1=4, HIGHLIGHTER_1=5, ERASER=6, MECHANICAL_PENCIL_1=7, ERASER_AREA=8, PAINTBRUSH_2=12, MECHANICAL_PENCIL_2=13, PENCIL_2=14, BALLPOINT_2=15, MARKER_2=16, FINELINER_2=17, HIGHLIGHTER_2=18, CALIGRAPHY=21, SHADER=23`

### PenColor enum

`BLACK=0, GRAY=1, WHITE=2, YELLOW=3, GREEN=4, PINK=5, BLUE=6, RED=7, GRAY_OVERLAP=8, HIGHLIGHT=9, GREEN_2=10, CYAN=11, MAGENTA=12, YELLOW_2=13`

---

## References

### Format specs + parsers
- **rmscene** (Python v6 parser, the reference implementation): https://github.com/ricklupton/rmscene
  - Key source files: `src/rmscene/scene_stream.py`, `src/rmscene/scene_items.py`, `src/rmscene/tagged_block_common.py`
  - v0.8.0 (April 2026) added color support including `color_rgba`
- **rmc** (Python .rm → SVG/PDF/Markdown): https://github.com/ricklupton/rmc
- **remarkable-lines** (Rust, claims v3-v6, less battle-tested): https://github.com/Lyr-7D1h/remarkable-lines
- **YakBarber/remarkable_file_format** (most complete v6 Kaitai spec): https://github.com/YakBarber/remarkable_file_format
- **matomatical/reMarkable-kaitai** (Kaitai for v3/v5/v6): https://github.com/matomatical/reMarkable-kaitai
- **plasma.ninja** (original v3 spec blog): https://plasma.ninja/blog/devices/remarkable/binary/format/2017/12/26/reMarkable-lines-file-format.html
- **felixr gist** (v3/v5 spec): https://gist.github.com/felixr/3b766811f5b4c6692aa15561bc25db1c

### rMPP ecosystem
- **XOVI**: https://github.com/asivery/xovi
- **rm-appload**: https://github.com/asivery/rm-appload
- **rm-xovi-extensions**: https://github.com/asivery/rm-xovi-extensions
- **rmpp-qtfb-shim**: https://github.com/asivery/rmpp-qtfb-shim
- **Vellum**: https://github.com/vellum-dev/vellum
- **Vellum CLI**: https://github.com/vellum-dev/vellum-cli
- **Vellum package index**: https://vellum.delivery/
- **freeMarkable**: https://github.com/wowitsjack/freeMarkable
- **remarkable.guide** (canonical hacking knowledge base): https://remarkable.guide
- **awesome-reMarkable** (project index): https://github.com/reHackable/awesome-reMarkable
- **rm-literm** (working rm-appload reference app, QtQuick): https://github.com/asivery/rm-literm

### Device + filesystem reference
- **remarkable.jms1.info filesystem**: https://remarkable.jms1.info/info/filesystem.html
- **reMarkable Developer Mode docs**: https://support.remarkable.com/s/article/Developer-mode
- **reMarkable SDK (cross-compile toolchain)**: https://developer.remarkable.com/documentation/sdk

### Defunct on rMPP — don't bother
- Toltec, Oxide, Draft — all rM1/rM2-era. Toltec discussion #910 confirms abandonment.

---

## Open decisions to resolve before phase 1

1. **Language confirmation**: user has not explicitly accepted Rust+QML. The recommendation stands but it's not locked.
2. **Phase 0 test fixture**: does the user have a real multi-layer colored notebook on their rMPP that we can use, or do we need to create one as the first hands-on step?
3. **Heuristic strategy for auto-suggesting cuts**: spatial gaps + page breaks + speed shifts seem natural; needs validation against real notebooks. Lower priority — concretize during phase 1.

---

## Discarded ideas (don't reopen without strong reason)

- **Pre-authored marker template** the user taps during drawing to flag chapter boundaries. The file already encodes stroke order; markers solve a problem that doesn't exist once the goal is post-hoc slicing.
- **Real-time wall-clock replay.** Not achievable from a stock `.rm`; no timestamps in the file. Stroke-order replay is what's available, and it's enough for the chapter-editor goal.
- **Toltec / Oxide / Draft for distribution.** Dead on rMPP.
- **Stop xochitl, take framebuffer, restart.** rM2-era; obsolete on rMPP where rm-appload runs apps inside xochitl.
- **Laptop-in-the-loop workflow.** User explicitly rejected — "only useful if running on device." Reopening this changes the product.
