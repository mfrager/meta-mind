#!/usr/bin/env bash
# Talk run script: default TUI mode, server mode, and client mode.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
cd "$ROOT"

CONFIG="${TALK_CONFIG:-config/talk.toml}"
MODE="${1:-tui}"
if [[ $# -gt 0 ]]; then
  shift
fi

TALKD_BIN="$ROOT/target/debug/talkd"
TALK_CLI_BIN="$ROOT/target/debug/talk-cli"
DATA_DIR="$ROOT/data/talk"
LOG="$DATA_DIR/talkd.log"
LOCK="$DATA_DIR/server.lock"
TALKD_PID=""
CLIENT_PID=""

usage() {
  echo "usage: ./run-talk.sh [tui|server|client|check]" >&2
}

talk_url_from_config() {
  local bind port
  bind="$(awk -F'"' '/^[[:space:]]*bind[[:space:]]*=/{print $2; exit}' "$CONFIG" 2>/dev/null || true)"
  port="$(awk -F'=' '/^[[:space:]]*port[[:space:]]*=/{gsub(/[^0-9]/, "", $2); print $2; exit}' "$CONFIG" 2>/dev/null || true)"
  bind="${bind:-127.0.0.1}"
  port="${port:-8901}"
  if [[ "$bind" == *:* && "$bind" != \[* ]]; then
    bind="[$bind]"
  fi
  printf 'http://%s:%s\n' "$bind" "$port"
}

acquire_lock() {
  mkdir -p "$DATA_DIR"
  exec 9>"$LOCK"
  if ! flock -n 9; then
    echo "run-talk.sh: another Talk server already holds $LOCK" >&2
    exit 1
  fi
}

process_running() {
  local pid="$1" stat
  kill -0 "$pid" 2>/dev/null || return 1
  stat="$(ps -o stat= -p "$pid" 2>/dev/null || true)"
  [[ -n "$stat" && "$stat" != *Z* ]]
}

cleanup() {
  local status=$?
  trap - EXIT INT TERM HUP
  if [[ -n "${CLIENT_PID:-}" ]] && process_running "$CLIENT_PID"; then
    kill -TERM "$CLIENT_PID" 2>/dev/null || true
  fi
  if [[ -n "${TALKD_PID:-}" ]] && process_running "$TALKD_PID"; then
    kill -TERM "$TALKD_PID" 2>/dev/null || true
  fi
  if [[ -n "${CLIENT_PID:-}" ]]; then
    wait "$CLIENT_PID" 2>/dev/null || true
  fi
  if [[ -n "${TALKD_PID:-}" ]]; then
    wait "$TALKD_PID" 2>/dev/null || true
  fi
  exit "$status"
}

case "$MODE" in
  server)
    cargo build -p talkd
    acquire_lock
    exec "$TALKD_BIN" --config "$CONFIG" "$@"
    ;;
  client)
    cargo build -p talk-cli
    exec "$TALK_CLI_BIN" --config "$CONFIG" "$@"
    ;;
  check)
    cargo build -p talkd
    exec "$TALKD_BIN" --config "$CONFIG" --check "$@"
    ;;
  tui)
    cargo build -p talkd -p talk-cli
    if ! command -v curl >/dev/null 2>&1; then
      echo "run-talk.sh: curl is required for the health check" >&2
      exit 1
    fi
    if ! command -v flock >/dev/null 2>&1; then
      echo "run-talk.sh: flock is required for the server lock" >&2
      exit 1
    fi
    acquire_lock
    mkdir -p "$DATA_DIR"
    : >"$LOG"
    "$TALKD_BIN" --config "$CONFIG" >"$LOG" 2>&1 &
    TALKD_PID=$!
    trap cleanup EXIT
    trap 'exit 130' INT
    trap 'exit 143' TERM
    trap 'exit 129' HUP

    url="$(talk_url_from_config)"
    deadline=$((SECONDS + 15))
    healthy=0
    while (( SECONDS < deadline )); do
      if curl -fsS --max-time 1 "$url/healthz" >/dev/null 2>&1; then
        healthy=1
        break
      fi
      if ! process_running "$TALKD_PID"; then
        break
      fi
      sleep 0.2
    done
    if [[ "$healthy" != 1 ]]; then
      echo "run-talk.sh: talkd did not become healthy at $url/healthz" >&2
      echo "--- $LOG ---" >&2
      cat "$LOG" >&2 || true
      exit 1
    fi

    if [[ -t 0 ]]; then
      "$TALK_CLI_BIN" --config "$CONFIG" "$@" < /dev/tty &
    else
      "$TALK_CLI_BIN" --config "$CONFIG" "$@" &
    fi
    CLIENT_PID=$!
    client_status=0
    wait "$CLIENT_PID" || client_status=$?
    CLIENT_PID=""
    exit "$client_status"
    ;;
  *)
    usage
    exit 2
    ;;
esac
