#!/usr/bin/env python3
"""P8 extraction script: partition a staged source corpus into regions/spans.

Mirrors the Rust partitioner in `crates/mm-knowledge-frame/src/source.rs`
exactly for ids, titles, and membership, so the in-process index and the
out-of-process extraction agree. Offsets are character offsets here (the
Rust side records byte offsets); ids and text are what the parity test
compares.

Usage: knowledge_extract.py <source_dir> <out_json>
Prints only counts to stdout; the JSON artifact is referenced by path.
"""

import hashlib
import json
import pathlib
import sys


def slugify(title):
    out = []
    last_dash = True
    for char in title.lower():
        if char.isalnum():
            out.append(char)
            last_dash = False
        elif not last_dash:
            out.append("-")
            last_dash = True
    slug = "".join(out).strip("-")
    return slug[:60] if slug else "section"


def short(text):
    return hashlib.sha256(text.encode("utf-8")).hexdigest()[:8]


def region_id(doc_id, title, used):
    slug = slugify(title)
    used[slug] = used.get(slug, 0) + 1
    if used[slug] == 1:
        return "region:%s#%s" % (doc_id, slug)
    return "region:%s#%s-%d" % (doc_id, slug, used[slug])


def partition(doc_id, text, regions, spans):
    used = {}
    state = {"current": None, "para": [], "start": 0}

    def flush(end):
        if not state["para"]:
            return
        body = " ".join(state["para"])
        state["para"] = []
        if state["current"] is None:
            rid = region_id(doc_id, "(preamble)", used)
            regions.append(
                {
                    "id": rid,
                    "doc": doc_id,
                    "title": "(preamble)",
                    "ordinal": len(regions),
                    "span_ids": [],
                }
            )
            state["current"] = len(regions) - 1
        region = regions[state["current"]]
        ordinal = len(region["span_ids"])
        sid = "span:%s#%d.%d.%s" % (doc_id, region["ordinal"], ordinal, short(body))
        spans.append(
            {
                "id": sid,
                "doc": doc_id,
                "region_id": region["id"],
                "ordinal": ordinal,
                "start": state["start"],
                "end": end,
                "text": body,
            }
        )
        region["span_ids"].append(sid)

    offset = 0
    for line in text.split("\n"):
        line_start = offset
        offset += len(line) + 1
        trimmed = line.strip()
        if trimmed.startswith("#"):
            flush(line_start)
            title = trimmed.lstrip("#").strip() or "(untitled)"
            regions.append(
                {
                    "id": region_id(doc_id, title, used),
                    "doc": doc_id,
                    "title": title,
                    "ordinal": len(regions),
                    "span_ids": [],
                }
            )
            state["current"] = len(regions) - 1
            continue
        if not trimmed:
            flush(line_start)
            continue
        if not state["para"]:
            state["start"] = line_start
        state["para"].append(trimmed)
    flush(offset)


def main():
    source = pathlib.Path(sys.argv[1])
    target = pathlib.Path(sys.argv[2])
    regions = []
    spans = []
    manifest = source / "manifest.json"
    if manifest.exists():
        names = json.loads(manifest.read_text(encoding="utf-8"))["docs"]
        docs = [source / name for name in names]
    else:
        docs = sorted(source.glob("*.md"))
    for doc in docs:
        partition(doc.name, doc.read_text(encoding="utf-8"), regions, spans)
    target.parent.mkdir(parents=True, exist_ok=True)
    target.write_text(
        json.dumps(
            {
                "source_id": source.name,
                "doc_count": len(docs),
                "regions": regions,
                "spans": spans,
            },
            sort_keys=True,
        ),
        encoding="utf-8",
    )
    print("regions=%d spans=%d" % (len(regions), len(spans)))


if __name__ == "__main__":
    main()
