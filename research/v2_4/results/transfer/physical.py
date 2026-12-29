"""Read layout evidence for single labels columns, no timing fields."""

import pyarrow.parquet as pq
from shared import P, check


def layout(path, sz, sched):
    meta = pq.ParquetFile(path).metadata
    check(
        meta.num_rows == len(sz) and meta.num_row_groups > 0, "unsupported reader input"
    )
    (index,) = [
        i
        for i in range(meta.num_columns)
        if meta.row_group(0).column(i).path_in_schema == "labels"
    ]
    groups = []
    for i in range(meta.num_row_groups):
        group = meta.row_group(i)
        col = group.column(index)
        groups.append(
            dict(
                rows=group.num_rows,
                codec=col.compression,
                offset_index=col.has_offset_index,
                compressed=col.total_compressed_size,
                decoded=col.total_uncompressed_size,
            )
        )
    return dict(
        footer=meta.serialized_size,
        groups=groups,
        readers={
            p: partition(groups, sz, sched[p]["stages"]["parquet_read"]["weights"])
            for p in P
        },
    )


def partition(groups, sz, splits):
    # A group may be touched by multiple readers when there is a page index.
    # Keep the byte totals exact for the payload. Never assume uniform row size.
    tasks = []
    first = 0
    end = 0
    j = 0
    group_end = groups[0]["rows"]
    for n in splits or [len(sz)]:
        end += n
        while first >= group_end:
            j += 1
            group_end += groups[j]["rows"]
        start = j
        prefix = first - (group_end - groups[j]["rows"])
        while end > group_end:
            j += 1
            group_end += groups[j]["rows"]
        tasks.append(
            dict(
                rows=n,
                bytes=sum(sz[first:end]),
                start=start,
                groups=j - start + 1,
                skip=prefix,
                tail=group_end - end,
            )
        )
        first = end
    check(first == len(sz) and j == len(groups) - 1, "reader coverage")
    return tasks
