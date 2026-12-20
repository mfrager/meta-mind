#!/usr/bin/env python3
"""Live test of the configured LLM host and the Talk facade.

Reads host, model, and Talk server address from config/talk.toml.
Prints exact usage stats and wall-clock timing for each request.
"""

from __future__ import annotations

import json
import socket
import sys
import time
import tomllib
import urllib.error
import urllib.parse
import urllib.request
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
CONFIG = ROOT / "config" / "talk.toml"


def load_config() -> dict:
    with CONFIG.open("rb") as handle:
        return tomllib.load(handle)


def api_base(host: str) -> str:
    host = host.rstrip("/")
    if host.endswith("/v1"):
        return host
    return host + "/v1"


def resolve_dns(host: str) -> tuple[str, float]:
    """Resolve the host once and return the IP address and elapsed seconds."""
    parsed = urllib.parse.urlsplit(host)
    hostname = parsed.hostname or ""
    port = parsed.port or (443 if parsed.scheme == "https" else 80)
    started = time.perf_counter_ns()
    infos = socket.getaddrinfo(hostname, port, type=socket.SOCK_STREAM)
    elapsed = (time.perf_counter_ns() - started) / 1e9
    address = infos[0][4][0]
    return address, elapsed


def post_json(url: str, body: dict, timeout: float) -> tuple[int, dict, float]:
    """POST JSON and return HTTP status, parsed JSON, and whole wall time."""
    request = urllib.request.Request(
        url,
        data=json.dumps(body).encode("utf-8"),
        headers={"Content-Type": "application/json"},
        method="POST",
    )
    started = time.perf_counter_ns()
    try:
        with urllib.request.urlopen(request, timeout=timeout) as response:
            status = response.status
            raw = response.read()
    except urllib.error.HTTPError as error:
        status = error.code
        raw = error.read()
    total = (time.perf_counter_ns() - started) / 1e9
    try:
        payload = json.loads(raw)
    except json.JSONDecodeError:
        payload = {"_raw": raw.decode("utf-8", "replace")}
    return status, payload, total


def report(label: str, status: int, payload: dict, total_s: float) -> None:
    print(f"=== {label} ===")
    print(f"status: {status}")
    print(f"wall_ms: {total_s * 1000:.3f}")
    print(f"wall_s: {total_s:.6f}")
    if "usage" in payload:
        print("usage:", json.dumps(payload["usage"], sort_keys=True))
    else:
        print("usage: <absent>")
    if "model" in payload:
        print("model:", payload["model"])
    if "id" in payload:
        print("id:", payload["id"])
    if "choices" in payload:
        choice = payload["choices"][0] if payload["choices"] else {}
        message = choice.get("message", {})
        print("finish_reason:", choice.get("finish_reason"))
        print("reply:", json.dumps(message.get("content", "")))
    if "error" in payload:
        print("error:", json.dumps(payload["error"], sort_keys=True))
    print()


def main() -> int:
    script_started = time.perf_counter_ns()
    config = load_config()
    host = config["llm"]["openai"]["host"]
    model = config["llm"]["model"]
    bind = config["server"]["bind"]
    port = config["server"]["port"]

    prompt = "Reply with exactly one word: pong"
    body = {
        "model": model,
        "messages": [{"role": "user", "content": prompt}],
        "stream": False,
        "max_tokens": 16,
        "temperature": 0,
    }
    timeout = float(config["llm"].get("idle_timeout_seconds", 60)) + 30

    print(f"config: {CONFIG}")
    print(f"direct host: {host}")
    print(f"direct model: {model}")
    print(f"talk url: http://{bind}:{port}")
    print()

    failures = 0

    address, dns_s = resolve_dns(host)
    print(f"dns_resolve_ms: {dns_s * 1000:.3f}")
    print(f"dns_resolved_ip: {address}")
    print()

    try:
        status, payload, total_s = post_json(
            api_base(host) + "/chat/completions", body, timeout
        )
        report("direct live LLM by host name", status, payload, total_s)
        if status != 200:
            failures += 1
    except Exception as error:  # noqa: BLE001 - report every live failure
        print("=== direct live LLM by host name ===")
        print("error:", repr(error))
        print()
        failures += 1

    parsed_host = urllib.parse.urlsplit(host)
    ip_host = f"{parsed_host.scheme}://{address}:{parsed_host.port or 80}"
    try:
        status, payload, total_s = post_json(
            api_base(ip_host) + "/chat/completions", body, timeout
        )
        report("direct live LLM by IP", status, payload, total_s)
        if status != 200:
            failures += 1
    except Exception as error:  # noqa: BLE001 - report every live failure
        print("=== direct live LLM by IP ===")
        print("error:", repr(error))
        print()
        failures += 1

    talk_body = {
        "model": "talk",
        "messages": [{"role": "user", "content": prompt}],
        "stream": False,
    }
    try:
        status, payload, total_s = post_json(
            f"http://{bind}:{port}/v1/chat/completions", talk_body, timeout
        )
        report("Talk facade", status, payload, total_s)
        if status != 200:
            failures += 1
    except Exception as error:  # noqa: BLE001 - report every live failure
        print("=== Talk facade ===")
        print("error:", repr(error))
        print()
        failures += 1

    script_s = (time.perf_counter_ns() - script_started) / 1e9
    print(f"whole_script_ms: {script_s * 1000:.3f}")
    print(f"whole_script_s: {script_s:.6f}")
    return 1 if failures else 0


if __name__ == "__main__":
    sys.exit(main())
