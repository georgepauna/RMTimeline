"""Phase 0 step 3: modify a .rm to rename layers and toggle visibility, then write back.

Reads page 2 of the RMT2 fixture (which has strokes in two named layers, 'Bottom'
and 'Top'), renames them and hides 'Top'. Writes to fixtures/modified/.

Usage:
    .venv\\Scripts\\python.exe tools\\phase0\\modify_layers.py
"""
from __future__ import annotations

import io
from dataclasses import replace
from pathlib import Path

from rmscene import (
    CrdtId,
    LwwValue,
    TreeNodeBlock,
    read_blocks,
    write_blocks,
)


def bump_clock(ts: CrdtId, by: int = 100) -> CrdtId:
    """Bump the Lamport clock so our write wins LWW resolution."""
    return CrdtId(ts.part1 if ts.part1 > 0 else 1, ts.part2 + by)


def modify(rm_path: Path, modifications: dict, out_path: Path) -> None:
    raw = rm_path.read_bytes()
    blocks = list(read_blocks(io.BytesIO(raw)))

    for i, block in enumerate(blocks):
        if not isinstance(block, TreeNodeBlock):
            continue
        current = block.group.label.value
        if current not in modifications:
            continue
        mod = modifications[current]
        new_label = mod.get("new_label", current)
        new_visible = mod.get("new_visible", block.group.visible.value)

        new_label_lww = LwwValue(
            timestamp=bump_clock(block.group.label.timestamp),
            value=new_label,
        )
        new_visible_lww = LwwValue(
            timestamp=bump_clock(block.group.visible.timestamp),
            value=new_visible,
        )
        new_group = replace(
            block.group,
            label=new_label_lww,
            visible=new_visible_lww,
        )
        blocks[i] = replace(block, group=new_group)
        print(
            f"  Modified TreeNodeBlock[{i}]: "
            f"label={current!r} -> {new_label!r}, "
            f"visible={block.group.visible.value} -> {new_visible}"
        )

    buf = io.BytesIO()
    write_blocks(buf, blocks)
    out_path.parent.mkdir(parents=True, exist_ok=True)
    out_path.write_bytes(buf.getvalue())
    print(f"\nWrote {out_path} ({out_path.stat().st_size} bytes)")


def verify(out_path: Path) -> None:
    blocks = list(read_blocks(io.BytesIO(out_path.read_bytes())))
    print(f"\nRe-read {len(blocks)} blocks from modified file. TreeNodeBlocks:")
    for i, b in enumerate(blocks):
        if isinstance(b, TreeNodeBlock):
            print(
                f"  [{i:3}] label={b.group.label.value!r} "
                f"visible={b.group.visible.value} "
                f"label_ts={b.group.label.timestamp} "
                f"visible_ts={b.group.visible.timestamp}"
            )


if __name__ == "__main__":
    fixture_dir = Path("fixtures/5f7a0f74-146d-4297-a223-0e4de1b0754d")
    page_rm = fixture_dir / "7fd53912-63b2-4eb8-9b34-91576d2e8ff0.rm"
    out_dir = Path("fixtures/modified") / fixture_dir.name
    out_path = out_dir / page_rm.name

    modifications = {
        "Bottom": {"new_label": "RMT-Stage1-VISIBLE", "new_visible": True},
        "Top": {"new_label": "RMT-Stage2-HIDDEN", "new_visible": False},
    }
    print(f"Source: {page_rm}")
    print(f"Target: {out_path}")
    print(f"Modifications:")
    for src, mod in modifications.items():
        print(f"  {src!r}: {mod}")
    print()

    modify(page_rm, modifications, out_path)
    verify(out_path)
