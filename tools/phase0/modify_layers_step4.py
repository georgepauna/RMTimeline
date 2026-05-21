"""Phase 0 step 4: re-modify the previously-modified .rm to test concurrent-write.

Flips 'RMT-Stage2-HIDDEN' (currently hidden on device) back to visible and renames
it to 'RMT-Stage2-RESTORED'. The deployment for this step does NOT stop xochitl
- the point of step 4 is to confirm xochitl picks up disk changes on next
document open without needing a service restart.

Usage:
    .venv\\Scripts\\python.exe tools\\phase0\\modify_layers_step4.py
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

        new_group = replace(
            block.group,
            label=LwwValue(timestamp=bump_clock(block.group.label.timestamp), value=new_label),
            visible=LwwValue(timestamp=bump_clock(block.group.visible.timestamp), value=new_visible),
        )
        blocks[i] = replace(block, group=new_group)
        print(
            f"  Modified TreeNodeBlock[{i}]: "
            f"{current!r} -> label={new_label!r} visible={new_visible}"
        )

    buf = io.BytesIO()
    write_blocks(buf, blocks)
    out_path.parent.mkdir(parents=True, exist_ok=True)
    out_path.write_bytes(buf.getvalue())
    print(f"\nWrote {out_path} ({out_path.stat().st_size} bytes)")


if __name__ == "__main__":
    # source: the file already pushed to device in step 3
    fixture_dir = Path("fixtures/modified/5f7a0f74-146d-4297-a223-0e4de1b0754d")
    page_rm = fixture_dir / "7fd53912-63b2-4eb8-9b34-91576d2e8ff0.rm"
    out_path = page_rm  # overwrite in place; the device file is the "deployed" version

    modifications = {
        "RMT-Stage2-HIDDEN": {"new_label": "RMT-Stage2-RESTORED", "new_visible": True},
    }
    print(f"Source: {page_rm}")
    print(f"Modifications: {modifications}")
    print()
    modify(page_rm, modifications, out_path)
