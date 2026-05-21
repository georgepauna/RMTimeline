"""Phase 0 step 2: parse fixture .rm files with rmscene, report structure, and round-trip.

Usage:
    .venv\\Scripts\\python.exe tools\\phase0\\inspect_and_roundtrip.py [fixture_dir]

If fixture_dir omitted, defaults to fixtures/5f7a0f74-146d-4297-a223-0e4de1b0754d (RMT2).
"""
from __future__ import annotations

import io
import sys
from collections import Counter
from pathlib import Path

from rmscene import (
    AuthorIdsBlock,
    MigrationInfoBlock,
    PageInfoBlock,
    SceneGlyphItemBlock,
    SceneGroupItemBlock,
    SceneInfo,
    SceneLineItemBlock,
    SceneTreeBlock,
    TreeNodeBlock,
    UnreadableBlock,
    read_blocks,
    read_tree,
    write_blocks,
)


def _short(value, n=80):
    s = repr(value)
    return s if len(s) <= n else s[: n - 3] + "..."


def inspect_one(path: Path) -> dict:
    size = path.stat().st_size
    print(f"\n=== {path.name} ({size} bytes) ===")

    raw = path.read_bytes()
    blocks = list(read_blocks(io.BytesIO(raw)))

    type_counts = Counter(type(b).__name__ for b in blocks)
    print(f"Total blocks: {len(blocks)}")
    for tname, count in type_counts.most_common():
        print(f"  {tname}: {count}")

    print("\nBlocks:")
    for i, b in enumerate(blocks):
        tname = type(b).__name__
        print(f"  [{i:3}] {tname}: {_short(b, 200)}")

    # round-trip: write blocks back and compare to original
    buf = io.BytesIO()
    write_blocks(buf, blocks)
    rebuilt = buf.getvalue()

    if rebuilt == raw:
        print("\n  ROUND-TRIP: EXACT byte match ✓")
        roundtrip = "exact"
    else:
        # find first divergence
        n = min(len(raw), len(rebuilt))
        first_diff = None
        for i in range(n):
            if raw[i] != rebuilt[i]:
                first_diff = i
                break
        print(
            f"\n  ROUND-TRIP: DIVERGED — original={len(raw)}B, rebuilt={len(rebuilt)}B, "
            f"first diff at byte {first_diff}"
        )
        if first_diff is not None:
            lo = max(0, first_diff - 8)
            hi = min(n, first_diff + 16)
            orig_hex = raw[lo:hi].hex(" ")
            new_hex = rebuilt[lo:hi].hex(" ")
            print(f"    original [{lo}:{hi}]: {orig_hex}")
            print(f"    rebuilt  [{lo}:{hi}]: {new_hex}")
        roundtrip = "diverged"

    # also try the higher-level scene tree
    try:
        tree = read_tree(io.BytesIO(raw))
        print(f"\n  Scene tree root: {_short(tree.root, 200)}")
        # count items by type at the root + descendants
        def walk(node, depth=0):
            indent = "    " + "  " * depth
            label = getattr(getattr(node, "group", None), "label", None)
            label_val = getattr(label, "value", None) if label is not None else None
            visible = getattr(getattr(node, "group", None), "visible", None)
            visible_val = getattr(visible, "value", None) if visible is not None else None
            children = getattr(node, "children", None)
            items = getattr(node, "items", None)
            n_children = len(list(children)) if children is not None else 0
            n_items = len(list(items)) if items is not None else 0
            print(
                f"{indent}node: label={label_val!r} visible={visible_val} "
                f"children={n_children} items={n_items}"
            )
            if items:
                item_kinds = Counter(type(it.value).__name__ if hasattr(it, "value") else type(it).__name__ for it in items)
                for k, c in item_kinds.most_common():
                    print(f"{indent}  items[{k}]: {c}")
            if children:
                for ch in children:
                    walk(ch, depth + 1)
        if hasattr(tree, "root") and tree.root is not None:
            walk(tree.root)
    except Exception as e:
        print(f"  (read_tree failed: {type(e).__name__}: {e})")

    return {
        "name": path.name,
        "size_bytes": size,
        "block_count": len(blocks),
        "type_counts": dict(type_counts),
        "roundtrip": roundtrip,
    }


def main():
    fixture_dir = Path(sys.argv[1]) if len(sys.argv) > 1 else Path("fixtures/5f7a0f74-146d-4297-a223-0e4de1b0754d")
    rm_files = sorted(fixture_dir.glob("*.rm"))
    if not rm_files:
        print(f"No .rm files in {fixture_dir}", file=sys.stderr)
        return 1

    summaries = [inspect_one(p) for p in rm_files]

    print("\n" + "=" * 60)
    print("SUMMARY")
    print("=" * 60)
    for s in summaries:
        rt = "✓" if s["roundtrip"] == "exact" else "✗ diverged"
        print(f"  {s['name']}: {s['block_count']} blocks, round-trip {rt}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
