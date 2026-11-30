#!/usr/bin/env bash
# Selective native-module build process (Cognitive Substrate Phase 3).
#
# Each `modules/<id>/` crate is independent (own `[workspace]`, own
# `--target-dir target/mm-modules/<id>`), so rebuilding one module never
# rebuilds the host or other modules. CI and developers share this script;
# Phase 6's `reload --rebuild` invokes `build <id>` server-side.
#
#   ./scripts/mm-plugin.sh list                    # discover modules/<id>/
#   ./scripts/mm-plugin.sh build <id> [--release]
#   ./scripts/mm-plugin.sh build-all [--release]
#   ./scripts/mm-plugin.sh rebuild <id> [--release]  # clean -p + build
#   ./scripts/mm-plugin.sh check <id> [--release]    # manifest/lib/ABI validation
#   ./scripts/mm-plugin.sh clean [<id>|--all]
set -euo pipefail

ROOT="$(git rev-parse --show-toplevel)"
MODULES_DIR="$ROOT/modules"
OUT_ROOT="$ROOT/target/mm-modules"
ID_RE='^[a-z0-9_]+$'

die() { echo "mm-plugin: $*" >&2; exit 1; }

valid_id() { [[ "$1" =~ $ID_RE ]]; }

manifest_field() { # <module-dir> <field>
  python3 -c 'import json,sys; print(json.load(open(sys.argv[1]))[sys.argv[2]])' "$1/manifest.json" "$2"
}

artifact_path() { # <id> <profile:debug|release>
  local id="$1" profile="$2"
  local lib
  lib="$(manifest_field "$MODULES_DIR/$id" library)"
  echo "$OUT_ROOT/$id/$profile/$lib"
}

stamp_build_info() { # <id> <profile>
  local id="$1" profile="$2"
  local dir="$OUT_ROOT/$id"
  local manifest="$MODULES_DIR/$id/manifest.json"
  local version abi rustc rev built
  version="$(manifest_field "$MODULES_DIR/$id" version)"
  abi="$(manifest_field "$MODULES_DIR/$id" abi_version)"
  rustc="$(rustc --version 2>/dev/null || echo unknown)"
  rev="$(git -C "$ROOT" rev-parse --short HEAD 2>/dev/null || echo unknown)"
  built="$(date -u +%FT%TZ)"
  mkdir -p "$dir"
  cp -f "$manifest" "$dir/manifest.json"
  OUT_DIR="$dir" MOD_ID="$id" MOD_VERSION="$version" MOD_ABI="$abi" \
    RUSTC_V="$rustc" PROFILE_V="$profile" GIT_REV="$rev" BUILT_AT="$built" \
    python3 <<'PY'
import json, os
info = {
    "id": os.environ["MOD_ID"],
    "version": os.environ["MOD_VERSION"],
    "abi_version": int(os.environ["MOD_ABI"]),
    "rustc": os.environ["RUSTC_V"],
    "profile": os.environ["PROFILE_V"],
    "git_rev": os.environ["GIT_REV"],
    "built_at": os.environ["BUILT_AT"],
}
with open(os.path.join(os.environ["OUT_DIR"], ".build-info.json"), "w") as f:
    json.dump(info, f, indent=2)
    f.write("\n")
PY
  echo "stamped $dir/.build-info.json"
}

cmd_list() {
  local found=0
  for manifest in "$MODULES_DIR"/*/manifest.json; do
    [ -f "$manifest" ] || continue
    local dir id
    dir="$(basename "$(dirname "$manifest")")"
    id="$(python3 -c 'import json,sys; print(json.load(open(sys.argv[1]))["id"])' "$manifest")"
    if [ "$id" != "$dir" ]; then
      echo "mm-plugin: manifest id $id != directory $dir" >&2
      continue
    fi
    echo "$id"
    found=1
  done
  [ "$found" -eq 1 ] || die "no modules found in $MODULES_DIR"
}

cmd_build() { # <id> [--release]
  local id="${1:?usage: build <id> [--release]}"
  local profile="debug" extra=""
  if [ "${2:-}" = "--release" ]; then profile="release"; extra="--release"; fi
  valid_id "$id" || die "invalid module id: $id"
  [ -f "$MODULES_DIR/$id/Cargo.toml" ] || die "no such module: $id"
  [ -f "$MODULES_DIR/$id/manifest.json" ] || die "missing manifest.json for: $id"
  # shellcheck disable=SC2086
  cargo build --manifest-path "$MODULES_DIR/$id/Cargo.toml" \
    --target-dir "$OUT_ROOT/$id" $extra
  local artifact
  artifact="$(artifact_path "$id" "$profile")"
  [ -f "$artifact" ] || die "build produced no artifact at $artifact"
  stamp_build_info "$id" "$profile"
  echo "built $id ($profile): $artifact"
}

cmd_build_all() { # [--release]
  local extra="" profile="debug"
  if [ "${1:-}" = "--release" ]; then profile="release"; extra="--release"; fi
  local id
  while IFS= read -r id; do
    if [ -n "$extra" ]; then cmd_build "$id" --release; else cmd_build "$id"; fi
  done < <(cmd_list)
  echo "build-all ($profile) complete"
}

cmd_rebuild() { # <id> [--release]
  local id="${1:?usage: rebuild <id> [--release]}"
  local extra=""
  if [ "${2:-}" = "--release" ]; then extra="--release"; fi
  valid_id "$id" || die "invalid module id: $id"
  # Scoped to this module's target dir: never touches the host or siblings.
  cargo clean --manifest-path "$MODULES_DIR/$id/Cargo.toml" \
    --target-dir "$OUT_ROOT/$id" -p "mm-module-$id" 2>/dev/null \
    || rm -rf "$OUT_ROOT/$id/debug" "$OUT_ROOT/$id/release"
  if [ -n "$extra" ]; then cmd_build "$id" --release; else cmd_build "$id"; fi
}

cmd_check() { # <id> [--release]
  local id="${1:?usage: check <id> [--release]}"
  local profile="debug"
  if [ "${2:-}" = "--release" ]; then profile="release"; fi
  valid_id "$id" || die "invalid module id: $id"
  local dir="$MODULES_DIR/$id"
  [ -f "$dir/Cargo.toml" ] || die "missing Cargo.toml for: $id"
  [ -f "$dir/manifest.json" ] || die "missing manifest.json for: $id"
  grep -q 'crate-type *= *\["cdylib"\]' "$dir/Cargo.toml" \
    || die "$id: Cargo.toml must set [lib] crate-type = [\"cdylib\"]"
  grep -q 'rust-version' "$dir/Cargo.toml" \
    || die "$id: Cargo.toml must pin rust-version"
  python3 - "$dir" "$id" <<'PY'
import json, re, sys
d, mid = sys.argv[1], sys.argv[2]
manifest = json.load(open(f"{d}/manifest.json"))
assert manifest["id"] == mid, f"id {manifest['id']!r} != directory {mid!r}"
assert manifest["abi_version"] == 1, f"abi {manifest['abi_version']} != 1"
assert manifest["library"].strip(), "library must not be blank"
assert manifest["capabilities"], "at least one capability required"
for cap in manifest["capabilities"]:
    prefix, sep, verb = cap.partition(".")
    assert sep and prefix == mid and verb, f"capability {cap!r} must be `<id>.<verb>`"
assert manifest["graphs"], "at least one graph required"
for graph in manifest["graphs"]:
    assert graph.startswith("urn:mm:graph:") and len(graph) > len("urn:mm:graph:"), f"bad graph {graph!r}"
print(f"manifest ok: {mid} ({len(manifest['capabilities'])} capabilities)")
PY
  local artifact
  artifact="$(artifact_path "$id" "$profile")"
  [ -f "$artifact" ] || die "$id: missing $profile artifact at $artifact (run build first)"
  if command -v nm >/dev/null 2>&1; then
    if nm -D --defined-only "$artifact" 2>/dev/null | grep -q mm_plugin_entry; then
      echo "symbol ok: mm_plugin_entry exported"
    else
      die "$id: $artifact does not export mm_plugin_entry"
    fi
  else
    echo "warning: nm not found; skipping symbol check" >&2
  fi
  echo "check ok: $id ($profile)"
}

cmd_clean() { # [<id>|--all]
  local target="${1:---all}"
  if [ "$target" = "--all" ]; then
    rm -rf "$OUT_ROOT"
    echo "cleaned $OUT_ROOT"
  else
    valid_id "$target" || die "invalid module id: $target"
    rm -rf "$OUT_ROOT/$target"
    echo "cleaned $OUT_ROOT/$target"
  fi
}

usage() {
  sed -n '2,/^set /p' "$0" | sed 's/^# \{0,1\}//'
  exit "${1:-0}"
}

cmd="${1:-help}"
case "$cmd" in
  list) cmd_list;;
  build) shift; cmd_build "$@";;
  build-all) shift; cmd_build_all "$@";;
  rebuild) shift; cmd_rebuild "$@";;
  check) shift; cmd_check "$@";;
  clean) shift; cmd_clean "$@";;
  help|-h|--help) usage 0;;
  *) die "unknown command: $cmd (try: list build build-all rebuild check clean)";;
esac
