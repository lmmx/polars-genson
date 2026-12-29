"""Deterministic Layer 1 static structural work-class inventory.

Simulates the exact flat interned path of pinned genson-core 7b97888
(genson-core/src/genson_rs/interned.rs & tape.rs) in one static pass over the
JSON rows — zero wall timings, zero realized worker assignments.

Explicitly splits:
- Structural/value bytes vs high-IPC ASCII whitespace bytes (tape.rs:185)
- Allocating escaped keys (interned.rs:664-670) vs scanner-only escaped values (interned.rs:613)
- Positional-cache hits vs FxHashMap misses for keys & objects (interned.rs:182-260)
- WIDE=16 linear member probes vs position_maps FxHashMap inserts (interned.rs:594,678)
- Serial gap_r_m HashSet dedup & 100-row chunk allocations (schema.rs:568-586)
- Distinct local states (per block) and distinct merged root schemas
- Out-of-support nested list/array work (n_list_items > 0 -> OUT_OF_SUPPORT)
"""

import hashlib
import math
from pathlib import Path

import polars as pl

WIDE = 16
P_LIST = (1, 2, 3, 4)


def _scan_row_exact(line: str):
    """Exact single-pass JSON tokenizer matching tape.rs + interned.rs semantics.

    Returns (row_meta, tokens_or_nested_flag):
      - ws_bytes: ASCII whitespace bytes outside strings
      - val_plain_bytes: bytes inside unescaped string values (excluding quotes)
      - val_esc_bytes: bytes inside escaped string values (excluding quotes)
      - val_esc_count: count of backslash escapes inside string values
      - key_plain_bytes: bytes inside unescaped object keys
      - key_esc_visits: count of escaped object keys (each allocates via unescape())
      - key_esc_bytes: raw bytes inside escaped object keys
      - n_scalars: count of scalar values (null/bool/number/string)
      - n_numbers: count of number tokens
      - n_list_items: count of list items encountered (>0 triggers OUT_OF_SUPPORT)
      - n_nested_objs: count of non-root objects encountered (>0 triggers OUT_OF_SUPPORT)
      - members: list of (unescaped_key, value_type_tag) for flat root object
    """
    b = line.encode("utf-8")
    n = len(b)
    i = 0
    ws_bytes = 0
    val_plain_bytes = 0
    val_esc_bytes = 0
    val_esc_count = 0
    key_plain_bytes = 0
    key_esc_visits = 0
    key_esc_bytes = 0
    n_scalars = 0
    n_numbers = 0
    n_list_items = 0
    n_nested_objs = 0
    members = []

    def skip_ws(pos: int) -> int:
        nonlocal ws_bytes
        while pos < n and b[pos] in (0x20, 0x09, 0x0A, 0x0D):
            pos += 1
            ws_bytes += 1
        return pos

    def read_str(pos: int):
        # pos points to opening '"'
        start = pos + 1
        pos = start
        esc = 0
        while pos < n:
            ch = b[pos]
            if ch == 0x22:  # '"'
                return pos + 1, start, pos, esc
            if ch == 0x5C:  # '\\'
                esc += 1
                pos += 2
                continue
            pos += 1
        raise ValueError("unterminated string")

    def decode_key(start: int, end: int, esc: int) -> str:
        raw = b[start:end].decode("utf-8")
        if esc == 0:
            return raw
        # Decode JSON string escapes identically to serde/unescape
        import json

        return json.loads('"' + raw + '"')

    def read_value(pos: int, depth: int):
        nonlocal val_plain_bytes, val_esc_bytes, val_esc_count
        nonlocal n_scalars, n_numbers, n_list_items, n_nested_objs
        nonlocal key_plain_bytes, key_esc_visits, key_esc_bytes
        pos = skip_ws(pos)
        ch = b[pos]
        if ch == 0x22:  # string
            end_pos, s0, s1, esc = read_str(pos)
            n_scalars += 1
            if esc > 0:
                val_esc_bytes += s1 - s0
                val_esc_count += esc
            else:
                val_plain_bytes += s1 - s0
            return end_pos, "S"
        if ch == 0x7B:  # '{'
            if depth > 0:
                n_nested_objs += 1
            pos = skip_ws(pos + 1)
            obj_m = []
            if pos < n and b[pos] == 0x7D:
                return pos + 1, ("O", ())
            while True:
                pos = skip_ws(pos)
                pos, k0, k1, kesc = read_str(pos)
                if kesc > 0:
                    key_esc_visits += 1
                    key_esc_bytes += k1 - k0
                else:
                    key_plain_bytes += k1 - k0
                key_str = decode_key(k0, k1, kesc)
                pos = skip_ws(pos)
                if b[pos] != 0x3A:  # ':'
                    raise ValueError("expected :")
                pos, vtag = read_value(pos + 1, depth + 1)
                obj_m.append((key_str, vtag))
                pos = skip_ws(pos)
                if b[pos] == 0x2C:  # ','
                    pos += 1
                    continue
                if b[pos] == 0x7D:  # '}'
                    pos += 1
                    break
                raise ValueError("expected , or }")
            return pos, ("O", tuple(obj_m))
        if ch == 0x5B:  # '['
            pos = skip_ws(pos + 1)
            items = []
            if pos < n and b[pos] == 0x5D:
                return pos + 1, ("L", ())
            while True:
                pos, vtag = read_value(pos, depth + 1)
                n_list_items += 1
                items.append(vtag)
                pos = skip_ws(pos)
                if b[pos] == 0x2C:
                    pos += 1
                    continue
                if b[pos] == 0x5D:
                    pos += 1
                    break
                raise ValueError("expected , or ]")
            return pos, ("L", tuple(set(items)))
        if ch == 0x74:  # true
            n_scalars += 1
            return pos + 4, "B"
        if ch == 0x66:  # false
            n_scalars += 1
            return pos + 5, "B"
        if ch == 0x6E:  # null
            n_scalars += 1
            return pos + 4, "N"
        # number
        start = pos
        is_float = False
        while pos < n and b[pos] not in (0x20, 0x09, 0x0A, 0x0D, 0x2C, 0x7D, 0x5D):
            if b[pos] in (0x2E, 0x65, 0x45):  # . e E
                is_float = True
            pos += 1
        n_scalars += 1
        n_numbers += 1
        return pos, ("F" if is_float else "I")

    end_pos, root = read_value(i, 0)
    end_pos = skip_ws(end_pos)
    if end_pos != n:
        raise ValueError(f"trailing bytes at {end_pos}/{n}")
    if isinstance(root, tuple) and root[0] == "O":
        members = list(root[1])

    struct_bytes = (
        n - ws_bytes - val_plain_bytes - val_esc_bytes - key_plain_bytes - key_esc_bytes
    )
    return {
        "bytes_total": n,
        "bytes_ws": ws_bytes,
        "bytes_struct": struct_bytes,
        "bytes_val_plain": val_plain_bytes,
        "bytes_val_esc": val_esc_bytes,
        "val_esc_count": val_esc_count,
        "bytes_key_plain": key_plain_bytes,
        "key_esc_visits": key_esc_visits,
        "bytes_key_esc": key_esc_bytes,
        "n_scalars": n_scalars,
        "n_numbers": n_numbers,
        "n_list_items": n_list_items,
        "n_nested_objs": n_nested_objs,
        "root": root,
        "members": members,
    }


def _simulate_block(parsed_rows):
    """Exact RowStates interning simulation for one parallel chunk (interned.rs)."""
    keys = []
    key_ids = {}
    row_objects = {}
    last_keys = []
    last_obj = None

    c = {
        "rows": len(parsed_rows),
        "bytes_total": 0,
        "bytes_ws": 0,
        "bytes_struct": 0,
        "bytes_val_plain": 0,
        "bytes_val_esc": 0,
        "val_esc_count": 0,
        "bytes_key_plain": 0,
        "key_esc_visits": 0,
        "bytes_key_esc": 0,
        "n_scalars": 0,
        "n_numbers": 0,
        "n_list_items": 0,
        "n_nested_objs": 0,
        "key_pos_hits": 0,
        "key_hash_hits": 0,
        "key_inserts": 0,
        "obj_pos_hits": 0,
        "obj_hash_hits": 0,
        "obj_new": 0,
        "linear_probes": 0,
        "wide_map_inserts": 0,
        "wide_objects": 0,
    }

    for row in parsed_rows:
        for k in (
            "bytes_total",
            "bytes_ws",
            "bytes_struct",
            "bytes_val_plain",
            "bytes_val_esc",
            "val_esc_count",
            "bytes_key_plain",
            "key_esc_visits",
            "bytes_key_esc",
            "n_scalars",
            "n_numbers",
            "n_list_items",
            "n_nested_objs",
        ):
            c[k] += row[k]

        members = row["members"]
        k_len = len(members)
        if k_len > WIDE:
            c["wide_objects"] += 1
            # First WIDE members do linear probes, then all k_len inserted into position_maps
            c["linear_probes"] += WIDE * (WIDE - 1) // 2
            c["wide_map_inserts"] += k_len
        else:
            c["linear_probes"] += k_len * (k_len - 1) // 2

        sig = []
        for idx, (ktext, vtag) in enumerate(members):
            # Positional key cache check (interned.rs:226-237)
            if idx < len(last_keys) and keys[last_keys[idx]] == ktext:
                kid = last_keys[idx]
                c["key_pos_hits"] += 1
            else:
                kid = key_ids.get(ktext)
                if kid is not None:
                    c["key_hash_hits"] += 1
                else:
                    kid = len(keys)
                    keys.append(ktext)
                    key_ids[ktext] = kid
                    c["key_inserts"] += 1
                if idx < len(last_keys):
                    last_keys[idx] = kid
                else:
                    last_keys.append(kid)
            sig.append((kid, vtag))

        sig_t = tuple(sig)
        # Positional object cache check (interned.rs:182-203)
        if last_obj is not None and last_obj == sig_t:
            c["obj_pos_hits"] += 1
        else:
            if sig_t in row_objects:
                c["obj_hash_hits"] += 1
            else:
                row_objects[sig_t] = len(row_objects)
                c["obj_new"] += 1
            last_obj = sig_t

    c["distinct_keys"] = len(keys)
    c["distinct_objs"] = len(row_objects)
    # Estimated heap footprint per block: Vec<RowState> (16B/row) + RowStates tables
    c["est_block_alloc_bytes"] = (
        len(parsed_rows) * 16
        + len(keys) * 48
        + len(row_objects) * 128
        + sum(len(k) for k in keys)
    )
    return c


def extract_inventory(rows: list[str], name: str = "") -> dict:
    """Extract deterministic structural work-class inventory across P in (1, 2, 3, 4)."""
    parsed = [_scan_row_exact(r) for r in rows]
    n = len(parsed)
    # Distinct root schemas globally (for merge & DAG work)
    global_roots = {r["root"] for r in parsed}
    n_list_items = sum(r["n_list_items"] for r in parsed)
    n_nested_objs = sum(r["n_nested_objs"] for r in parsed)
    out_of_support_reasons = []
    if n_list_items > 0:
        out_of_support_reasons.append(f"list_items={n_list_items}")
    if n_nested_objs > 0:
        out_of_support_reasons.append(f"nested_objs={n_nested_objs}")

    by_p = {}
    for p in P_LIST:
        width = max(1, math.ceil(n / (4 * p)))
        blocks = [
            _simulate_block(parsed[off : off + width]) for off in range(0, n, width)
        ]
        totals = {
            k: sum(b[k] for b in blocks)
            for k in blocks[0]
            if isinstance(blocks[0][k], int)
        }
        # Weight skew diagnostic (byte ratio max/mean)
        b_bytes = [b["bytes_total"] for b in blocks]
        by_p[str(p)] = {
            "n_blocks": len(blocks),
            "totals": totals,
            "blocks": blocks,
            "byte_max_over_mean": max(b_bytes) / (sum(b_bytes) / len(b_bytes)),
        }

    ordered_sha = hashlib.sha256("\n".join(rows).encode()).hexdigest()
    return {
        "name": name,
        "rows": n,
        "bytes": sum(r["bytes_total"] for r in parsed),
        "ordered_sha256": ordered_sha,
        "n_distinct_merged": len(global_roots),
        "n_chunks_100": math.ceil(n / 100),
        "n_list_items": n_list_items,
        "n_nested_objs": n_nested_objs,
        "out_of_support": bool(out_of_support_reasons),
        "out_of_support_reasons": out_of_support_reasons,
        "by_p": by_p,
    }


def extract_parquet(path: Path, col: str = "item", name: str = "") -> dict:
    rows = pl.read_parquet(path)[col].to_list()
    inv = extract_inventory(rows, name=name or path.stem)
    inv["file"] = path.name
    inv["file_sha256"] = hashlib.sha256(path.read_bytes()).hexdigest()
    return inv


if __name__ == "__main__":
    import json
    import sys

    p = Path(sys.argv[1])
    inv = extract_parquet(p)
    # Print compact summary
    t1 = inv["by_p"]["1"]["totals"]
    print(
        json.dumps(
            {
                "name": inv["name"],
                "rows": inv["rows"],
                "bytes": inv["bytes"],
                "distinct_merged": inv["n_distinct_merged"],
                "out_of_support": inv["out_of_support"],
                "1T_totals": t1,
            },
            indent=2,
        )
    )
