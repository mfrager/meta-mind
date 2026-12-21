#!/usr/bin/env python3
"""Smoke test all Talk protocol profiles over raw HTTP.

Starts a fake OpenAI-compatible model host and talkd with a temporary config
and graph, then sends raw HTTP requests to the canonical, native, OpenAI, and
VCHP surfaces. Checks status codes, stream endings, and final text.
"""

from __future__ import annotations

import json
import random
import re
import socket
import subprocess
import sys
import tempfile
import time
import urllib.error
import urllib.request
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
CONFIG = ROOT / "config" / "talk.toml"
TALKD = ROOT / "target" / "debug" / "talkd"

ULID_ALPHABET = "0123456789abcdefghjkmnpqrstvwxyz"


def ulid() -> str:
    millis = int(time.time() * 1000)
    time_part = ""
    for _ in range(10):
        time_part = ULID_ALPHABET[millis % 32] + time_part
        millis //= 32
    rand_part = "".join(random.choice(ULID_ALPHABET) for _ in range(16))
    return time_part + rand_part


def free_port() -> int:
    with socket.socket() as sock:
        sock.bind(("127.0.0.1", 0))
        return sock.getsockname()[1]


class FakeModelHandler(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.0"

    def do_POST(self) -> None:  # noqa: N802
        length = int(self.headers.get("Content-Length", "0"))
        if length:
            self.rfile.read(length)
        self.send_response(200)
        self.send_header("Content-Type", "text/event-stream")
        self.end_headers()
        chunks = [
            {
                "choices": [
                    {"delta": {"content": "protocol ok"}, "finish_reason": None}
                ]
            },
            {
                "choices": [{"delta": {}, "finish_reason": "stop"}],
                "usage": {"prompt_tokens": 3, "completion_tokens": 2},
            },
        ]
        for chunk in chunks:
            self.wfile.write(f"data: {json.dumps(chunk)}\n\n".encode("utf-8"))
            self.wfile.flush()
        self.wfile.write(b"data: [DONE]\n\n")
        self.wfile.flush()

    def log_message(self, *_args: object) -> None:
        return


def http_request(
    url: str,
    method: str = "GET",
    headers: dict[str, str] | None = None,
    body: dict | None = None,
    timeout: float = 15.0,
) -> tuple[int, dict[str, str], bytes]:
    data = None
    request_headers = dict(headers or {})
    if body is not None:
        data = json.dumps(body).encode("utf-8")
        request_headers["Content-Type"] = "application/json"
    request = urllib.request.Request(
        url, data=data, headers=request_headers, method=method
    )
    try:
        with urllib.request.urlopen(request, timeout=timeout) as response:
            return response.status, dict(response.headers), response.read()
    except urllib.error.HTTPError as error:
        return error.code, dict(error.headers), error.read()


def data_payloads(raw: bytes) -> list[str]:
    payloads = []
    for line in raw.decode("utf-8", "replace").splitlines():
        line = line.rstrip("\r")
        if line.startswith("data:"):
            payloads.append(line[5:].lstrip())
    return payloads


def parse_named_sse(raw: bytes) -> list[tuple[str, dict]]:
    events = []
    for frame in re.split(r"\r?\n\r?\n", raw.decode("utf-8", "replace")):
        name = None
        data_lines = []
        for line in frame.splitlines():
            line = line.rstrip("\r")
            if line.startswith("event:"):
                name = line[6:].strip()
            elif line.startswith("data:"):
                data_lines.append(line[5:].lstrip())
        if name:
            payload = "\n".join(data_lines)
            events.append((name, json.loads(payload) if payload else {}))
    return events


def check(condition: bool, message: str) -> None:
    if not condition:
        raise AssertionError(message)


def make_config(tmp: Path, fake_url: str, port: int) -> Path:
    text = CONFIG.read_text(encoding="utf-8")
    text = re.sub(r'(?m)^host = ".*"$', f'host = "{fake_url}"', text)
    text = re.sub(r"(?m)^port = \d+$", f"port = {port}", text)
    text = re.sub(r"(?m)^cache_ip = true$", "cache_ip = false", text)
    graph = (tmp / "graph").as_posix()
    text = re.sub(r'(?m)^graph_path = ".*"$', f'graph_path = "{graph}"', text)
    prompt = (ROOT / "talk" / "prompts" / "system.md").as_posix()
    text = re.sub(
        r'(?m)^path = "talk/prompts/system.md"$', f'path = "{prompt}"', text
    )
    path = tmp / "talk.toml"
    path.write_text(text, encoding="utf-8")
    return path


def wait_healthy(base: str, process: subprocess.Popen, log_path: Path) -> None:
    deadline = time.time() + 15.0
    while time.time() < deadline:
        if process.poll() is not None:
            log = log_path.read_text(encoding="utf-8", errors="replace")
            raise RuntimeError(f"talkd exited early:\n{log}")
        try:
            status, _headers, _body = http_request(f"{base}/healthz", timeout=1.0)
            if status == 200:
                return
        except OSError:
            pass
        time.sleep(0.1)
    log = log_path.read_text(encoding="utf-8", errors="replace")
    raise RuntimeError(f"talkd did not become healthy:\n{log}")


def main() -> int:
    if not TALKD.exists():
        print(f"missing {TALKD}; build it first with: cargo build -p talkd", file=sys.stderr)
        return 1

    server = ThreadingHTTPServer(("127.0.0.1", 0), FakeModelHandler)
    fake_url = f"http://127.0.0.1:{server.server_address[1]}"
    import threading

    thread = threading.Thread(target=server.serve_forever, daemon=True)
    thread.start()

    with tempfile.TemporaryDirectory(prefix="talk-protocol-") as raw_tmp:
        tmp = Path(raw_tmp)
        port = free_port()
        config_path = make_config(tmp, fake_url, port)
        base = f"http://127.0.0.1:{port}"
        log_path = tmp / "talkd.log"
        with log_path.open("w", encoding="utf-8") as log_file:
            process = subprocess.Popen(
                [str(TALKD), "--config", str(config_path)],
                cwd=str(ROOT),
                stdout=log_file,
                stderr=subprocess.STDOUT,
                text=True,
            )
        try:
            wait_healthy(base, process, log_path)

            # Canonical profile.
            canonical_id = ulid()
            status, _headers, raw = http_request(
                f"{base}/v1/chat/completions",
                method="POST",
                headers={"X-Talk-Protocol": "1"},
                body={
                    "protocol_version": "1",
                    "request_id": canonical_id,
                    "stream": True,
                    "messages": [{"role": "user", "content": "Say ok."}],
                },
            )
            check(status == 200, f"canonical status {status}: {raw!r}")
            events = parse_named_sse(raw)
            names = [name for name, _data in events]
            check(
                names[:1] == ["turn.started"]
                and names[-1:] == ["turn.completed"]
                and "text.delta" in names,
                f"canonical events: {names}",
            )
            check(events[-1][1].get("text") == "protocol ok", f"canonical text: {events[-1]}")
            check(events[-1][1].get("request_id") == canonical_id, "canonical request_id")

            # OpenAI profile.
            status, _headers, raw = http_request(
                f"{base}/v1/chat/completions",
                method="POST",
                body={
                    "model": "talk",
                    "stream": True,
                    "messages": [{"role": "user", "content": "Say ok."}],
                },
            )
            check(status == 200, f"openai status {status}: {raw!r}")
            payloads = data_payloads(raw)
            check(payloads[-1:] == ["[DONE]"], f"openai stream ending: {payloads[-1:]}")
            text = ""
            finish = None
            for payload in payloads[:-1]:
                chunk = json.loads(payload)
                choice = chunk["choices"][0]
                text += choice["delta"].get("content", "")
                if choice.get("finish_reason"):
                    finish = choice["finish_reason"]
            check(text == "protocol ok", f"openai text: {text!r}")
            check(finish == "stop", f"openai finish: {finish!r}")

            # VCHP profile.
            vchp_request = ulid()
            vchp_session = ulid()
            vchp_turn = ulid()
            status, _headers, raw = http_request(
                f"{base}/v1/chat/completions",
                method="POST",
                headers={"X-Voice-Protocol": "1"},
                body={
                    "protocol_version": "1",
                    "request_id": vchp_request,
                    "session_id": vchp_session,
                    "turn_id": vchp_turn,
                    "model": "ternary-bonsai-2-4b-mlx",
                    "stream": True,
                    "messages": [{"role": "user", "content": "Say ok."}],
                },
            )
            check(status == 200, f"vchp status {status}: {raw!r}")
            events = parse_named_sse(raw)
            names = [name for name, _data in events]
            check(
                names[0] == "response.started"
                and names[-1] == "response.completed"
                and "response.failed" not in names,
                f"vchp events: {names}",
            )
            check(
                not any(name.startswith("turn.") or name.startswith("tool.") for name in names),
                f"vchp event leak: {names}",
            )
            vchp_text = "".join(
                data.get("text", "")
                for name, data in events
                if name == "response.text.delta"
            )
            check(vchp_text == "protocol ok", f"vchp text: {vchp_text!r}")
            check(
                events[-1][1].get("response_id") == vchp_turn,
                f"vchp response_id: {events[-1]}",
            )

            # Native profile.
            status, _headers, raw = http_request(
                f"{base}/v1/sessions", method="POST"
            )
            check(status == 201, f"native create status {status}: {raw!r}")
            native_session = json.loads(raw)["session_id"]
            status, _headers, raw = http_request(
                f"{base}/v1/sessions/{native_session}/turns",
                method="POST",
                body={"message": "Say ok."},
            )
            check(status == 202, f"native turn status {status}: {raw!r}")
            started = json.loads(raw)
            status, _headers, raw = http_request(
                f"{base}{started['events_url']}"
            )
            check(status == 200, f"native events status {status}: {raw!r}")
            events = parse_named_sse(raw)
            names = [name for name, _data in events]
            check(
                names[0] == "turn.started"
                and names[-1] == "turn.completed"
                and "text.delta" in names,
                f"native events: {names}",
            )
            check(events[-1][1].get("text") == "protocol ok", f"native text: {events[-1]}")

            # Error envelope with retryability.
            error_id = ulid()
            status, _headers, raw = http_request(
                f"{base}/v1/chat/completions",
                method="POST",
                headers={"X-Voice-Protocol": "1"},
                body={
                    "protocol_version": "1",
                    "request_id": error_id,
                    "session_id": ulid(),
                    "turn_id": ulid(),
                    "model": "talk",
                    "stream": True,
                },
            )
            check(status == 400, f"error status {status}: {raw!r}")
            error = json.loads(raw)
            check(error["error"]["code"] == "invalid_request", f"error code: {error}")
            check(error["error"]["retryable"] is False, f"error retryable: {error}")
            check(error.get("request_id") == error_id, f"error request_id: {error}")

            print("protocol smoke: ok (canonical, native, openai, vchp)")
            return 0
        finally:
            if process.poll() is None:
                process.terminate()
                try:
                    process.wait(timeout=5)
                except subprocess.TimeoutExpired:
                    process.kill()
                    process.wait(timeout=5)
            server.shutdown()
            server.server_close()


if __name__ == "__main__":
    try:
        raise SystemExit(main())
    except AssertionError as error:
        print(f"protocol smoke failed: {error}", file=sys.stderr)
        raise SystemExit(1)
