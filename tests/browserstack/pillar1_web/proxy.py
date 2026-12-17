"""Stdlib loopback HTTP reverse proxy for BrowserStack Local (`bs-local.com` -> `127.0.0.1`).

`EvolveServer::is_loopback_host` (`src/evolve/server.rs`) intentionally returns `403 Forbidden`
for non-loopback `Host` headers such as `bs-local.com:<port>` to prevent DNS-rebinding attacks.
This test-harness reverse proxy listens on `127.0.0.1:<ephemeral>` and rewrites `Host`
(plus `Origin` and `Referer` when present) to `127.0.0.1:<upstream_port>` while stripping
hop-by-hop headers and preserving `x-selfware-session`.
"""

from __future__ import annotations

import http.client
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import threading
from typing import Any, Optional, Tuple
import urllib.parse

HOP_BY_HOP_HEADERS = frozenset(
    {
        "connection",
        "keep-alive",
        "proxy-authenticate",
        "proxy-authorization",
        "te",
        "trailers",
        "transfer-encoding",
        "upgrade",
        "proxy-connection",
    }
)


def rewrite_loopback_headers(
    headers: Any,
    *,
    upstream_host: str,
    upstream_port: int,
) -> list[Tuple[str, str]]:
    """Rewrite `Host`, `Origin`, and `Referer` to loopback and strip hop-by-hop headers."""
    upstream_netloc = f"{upstream_host}:{upstream_port}"
    upstream_origin = f"http://{upstream_netloc}"
    out: list[Tuple[str, str]] = [("Host", upstream_netloc)]

    items = headers.items() if hasattr(headers, "items") else list(headers)
    for raw_name, raw_val in items:
        lower = raw_name.lower()
        if lower == "host" or lower in HOP_BY_HOP_HEADERS:
            continue
        if lower == "origin":
            out.append(("Origin", upstream_origin))
            continue
        if lower == "referer":
            parsed = urllib.parse.urlsplit(raw_val)
            rewritten = urllib.parse.urlunsplit(
                ("http", upstream_netloc, parsed.path or "/", parsed.query, parsed.fragment)
            )
            out.append(("Referer", rewritten))
            continue
        out.append((raw_name, raw_val))
    return out


class _LoopbackThreadingHTTPServer(ThreadingHTTPServer):
    allow_reuse_address = True
    daemon_threads = True

    def __init__(
        self,
        server_address: Tuple[str, int],
        handler_cls: type[BaseHTTPRequestHandler],
        upstream_host: str,
        upstream_port: int,
        timeout_secs: float,
    ) -> None:
        self.upstream_host = upstream_host
        self.upstream_port = upstream_port
        self.timeout_secs = timeout_secs
        super().__init__(server_address, handler_cls)


class _ReverseProxyHandler(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"

    def log_message(self, format: str, *args: Any) -> None:  # noqa: A002
        # Suppress noisy stderr logging during unit test runs.
        return

    def _forward(self) -> None:
        srv: _LoopbackThreadingHTTPServer = self.server  # type: ignore[assignment]
        content_len = int(self.headers.get("Content-Length") or 0)
        body: Optional[bytes] = self.rfile.read(content_len) if content_len > 0 else None

        forward_headers = rewrite_loopback_headers(
            self.headers,
            upstream_host=srv.upstream_host,
            upstream_port=srv.upstream_port,
        )
        # Forward explicit key-value dict preserving header casing.
        header_map = {k: v for k, v in forward_headers}

        conn: Optional[http.client.HTTPConnection] = None
        try:
            conn = http.client.HTTPConnection(
                srv.upstream_host,
                srv.upstream_port,
                timeout=srv.timeout_secs,
            )
            conn.request(self.command, self.path, body=body, headers=header_map)
            resp = conn.getresponse()
            resp_body = b"" if self.command == "HEAD" or resp.status in (204, 304) else resp.read()

            self.send_response(resp.status, resp.reason)
            saw_len = False
            for k, v in resp.getheaders():
                lk = k.lower()
                if lk in HOP_BY_HOP_HEADERS:
                    continue
                if lk == "content-length":
                    saw_len = True
                self.send_header(k, v)
            if not saw_len and self.command != "HEAD" and resp.status not in (204, 304):
                self.send_header("Content-Length", str(len(resp_body)))
            self.send_header("Connection", "close")
            self.end_headers()
            if resp_body:
                self.wfile.write(resp_body)
        except OSError as exc:
            err_payload = f'{{"error":"upstream_proxy_error","detail":{exc!r}}}'.encode("utf-8")
            self.send_response(502)
            self.send_header("Content-Type", "application/json")
            self.send_header("Content-Length", str(len(err_payload)))
            self.send_header("Connection", "close")
            self.end_headers()
            self.wfile.write(err_payload)
        finally:
            if conn is not None:
                conn.close()

    def do_GET(self) -> None:
        self._forward()

    def do_HEAD(self) -> None:
        self._forward()

    def do_POST(self) -> None:
        self._forward()

    def do_PUT(self) -> None:
        self._forward()

    def do_DELETE(self) -> None:
        self._forward()

    def do_OPTIONS(self) -> None:
        self._forward()

    def do_PATCH(self) -> None:
        self._forward()


class LoopbackHostProxy:
    """Managed loopback reverse proxy mapping `bs-local.com` traffic to `127.0.0.1:<port>`."""

    def __init__(
        self,
        upstream_port: int,
        *,
        upstream_host: str = "127.0.0.1",
        bind_host: str = "127.0.0.1",
        bind_port: int = 0,
        timeout_secs: float = 30.0,
    ) -> None:
        if upstream_port <= 0 or upstream_port > 65535:
            raise ValueError(f"upstream_port out of range: {upstream_port}")
        self.upstream_host = upstream_host
        self.upstream_port = upstream_port
        self.bind_host = bind_host
        self.bind_port = bind_port
        self.timeout_secs = timeout_secs
        self._server: Optional[_LoopbackThreadingHTTPServer] = None
        self._thread: Optional[threading.Thread] = None

    @property
    def port(self) -> int:
        if self._server is None:
            raise RuntimeError("Proxy is not started")
        return int(self._server.server_address[1])

    @property
    def proxy_url(self) -> str:
        return f"http://{self.bind_host}:{self.port}"

    @property
    def bs_local_url(self) -> str:
        return f"http://bs-local.com:{self.port}"

    def start(self) -> "LoopbackHostProxy":
        if self._server is not None:
            return self
        self._server = _LoopbackThreadingHTTPServer(
            (self.bind_host, self.bind_port),
            _ReverseProxyHandler,
            upstream_host=self.upstream_host,
            upstream_port=self.upstream_port,
            timeout_secs=self.timeout_secs,
        )
        self._thread = threading.Thread(
            target=self._server.serve_forever,
            name=f"selfware-loopback-proxy-{self.upstream_port}",
            daemon=True,
        )
        self._thread.start()
        return self

    def close(self) -> None:
        srv = self._server
        thr = self._thread
        self._server = None
        self._thread = None
        if srv is not None:
            srv.shutdown()
            srv.server_close()
        if thr is not None and thr.is_alive():
            thr.join(timeout=2.0)

    def __enter__(self) -> "LoopbackHostProxy":
        return self.start()

    def __exit__(self, exc_type: Any, exc: Any, tb: Any) -> None:
        self.close()
