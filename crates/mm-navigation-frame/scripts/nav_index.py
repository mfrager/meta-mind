#!/usr/bin/env python3
"""P9 index job: partition a space manifest into territories and WorkerCards.

Mirrors `src/space.rs` and `src/card.rs` exactly (parity is tested). The space
manifest is staged by the host; stdout carries counts only, and the map is
written to an artifact path so a large index never enters a command result.
"""

import hashlib
import json
import os
import sys

STOPWORDS = {
    "a", "an", "and", "are", "as", "at", "be", "been", "being", "by", "can",
    "could", "do", "does", "for", "from", "had", "has", "have", "how", "if",
    "in", "into", "is", "it", "its", "may", "must", "no", "not", "of", "on",
    "only", "or", "that", "the", "their", "them", "then", "there", "these",
    "they", "this", "those", "to", "under", "was", "were", "what", "when",
    "where", "which", "who", "whom", "whose", "why", "will", "with",
    "without", "would",
}

KIND_ORDER = ("section", "table", "page", "site")


def tokens(text):
    words = []
    current = []
    for char in text:
        if char.isalnum():
            current.append(char.lower())
        elif current:
            words.append("".join(current))
            current = []
    if current:
        words.append("".join(current))
    return words


def stem(word):
    for suffix in ("ing", "ed", "es", "s"):
        if len(word) > len(suffix) + 3 and word.endswith(suffix):
            return word[: -len(suffix)]
    return word


def content_words(text):
    words = []
    for word in tokens(text):
        if word in STOPWORDS:
            continue
        words.append(stem(word))
    out = []
    for word in words:
        if not out or out[-1] != word:
            out.append(word)
    return out


def sanitize(value):
    out = []
    last_dash = True
    for char in value:
        if char.isalnum():
            out.append(char)
            last_dash = False
        elif not last_dash:
            out.append("-")
            last_dash = True
    return "".join(out).strip("-")


def group_key(path, depth):
    base = path.split("#", 1)[0]
    segments = [segment for segment in base.split("/") if segment]
    return "/".join(segments[: max(int(depth), 1)])


def title_topics(titles):
    counts = {}
    for title in titles:
        for word in content_words(title):
            counts[word] = counts.get(word, 0) + 1
    ranked = sorted(counts.items(), key=lambda entry: (-entry[1], entry[0]))
    return [word for word, _ in ranked[:6]]


def title_entities(titles):
    found = set()
    for title in titles:
        words = []
        current = []
        for char in title:
            if char.isalnum():
                current.append(char)
            elif current:
                words.append("".join(current))
                current = []
        if current:
            words.append("".join(current))
        for token in tokens(title):
            starts_upper = any(
                word.lower() == token and word[:1].isupper() for word in words
            )
            if starts_upper or any(char.isdigit() for char in token):
                found.add(token)
    return sorted(found)[:8]


def describe(key, count, kinds, topics):
    kind_label = "/".join(kinds) if kinds else "items"
    if not topics:
        return "%s: %d %s" % (key, count, kind_label)
    return "%s: %d %s about %s" % (key, count, kind_label, ", ".join(topics[:4]))


def partition(space, max_size, max_depth):
    max_size = max(int(max_size), 1)
    items = list(space["items"])
    items.sort(key=lambda item: (group_key(item["path"], max_depth), item["path"], item["id"]))

    groups = []
    for item in items:
        key = group_key(item["path"], max_depth)
        if groups and groups[-1][0] == key:
            groups[-1][1].append(item)
        else:
            groups.append((key, [item]))

    territories = []
    for key, group_items in groups:
        part = 1
        chunk = []
        chunk_size = 0

        def flush(chunk, chunk_size, part):
            if not chunk:
                return part
            suffix = "" if part == 1 else "-part%d" % part
            territory_id = "territory:%s:%s%s" % (
                sanitize(space["space_id"]),
                sanitize(key),
                suffix,
            )
            titles = [item["title"] for item in chunk]
            kinds = sorted({item["kind"] for item in chunk})
            topics = title_topics(titles)
            entities = title_entities(titles)
            freshness = max((item["updated"] for item in chunk), default="")
            digest = "\n".join(
                "%s:%d" % (item["id"], len(item["text"])) for item in chunk
            )
            territories.append(
                {
                    "id": territory_id,
                    "ordinal": len(territories),
                    "key": key,
                    "item_ids": [item["id"] for item in chunk],
                    "size": chunk_size,
                    "depth": len([segment for segment in key.split("/") if segment]),
                    "freshness": freshness,
                    "content_types": kinds,
                    "topics": topics,
                    "entities": entities,
                    "description": describe(key, len(chunk), kinds, topics),
                    "content_hash": "sha256:" + hashlib.sha256(digest.encode("utf-8")).hexdigest(),
                    "oversized": len(chunk) == 1 and chunk_size > max_size,
                }
            )
            return part + 1

        for item in group_items:
            item_size = len(item["text"])
            if chunk and chunk_size + item_size > max_size:
                part = flush(chunk, chunk_size, part)
                chunk = []
                chunk_size = 0
            chunk.append(item)
            chunk_size += item_size
        part = flush(chunk, chunk_size, part)

    cards = [
        {
            "territory_id": territory["id"],
            "description": territory["description"],
            "content_types": territory["content_types"],
            "topics": territory["topics"],
            "searchable_entities": territory["entities"],
            "size": territory["size"],
            "freshness": territory["freshness"],
        }
        for territory in territories
    ]
    return territories, cards


def main(argv):
    if len(argv) != 5:
        print("usage: nav_index.py <space_dir> <artifact> <max_size> <max_depth>", file=sys.stderr)
        return 2
    space_dir, artifact_path, max_size, max_depth = argv[1:]
    with open(os.path.join(space_dir, "manifest.json"), encoding="utf-8") as handle:
        space = json.load(handle)
    territories, cards = partition(space, max_size, max_depth)
    dump = {
        "space_id": space["space_id"],
        "version": space["version"],
        "territories": territories,
        "cards": cards,
    }
    os.makedirs(os.path.dirname(artifact_path), exist_ok=True)
    with open(artifact_path, "w", encoding="utf-8") as handle:
        json.dump(dump, handle, separators=(",", ":"))
    print("territories=%d cards=%d" % (len(territories), len(cards)))
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))
