#!/usr/bin/env python3
import argparse
import json
import os
import sys
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from urllib.parse import urlencode, urlsplit, urlunsplit

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from mock_oauth_provider_common import single, parse_form_body, parse_query, check_authorization, check_token


class OAuthProvider(ThreadingHTTPServer):
    daemon_threads = True
    allow_reuse_address = True

    def __init__(self, address, handler):
        super().__init__(address, handler)
        self.authorization = None


class OAuthHandler(BaseHTTPRequestHandler):
    def do_GET(self):
        request = urlsplit(self.path)
        if request.path != "/authorize":
            self.respond(404, b"")
            return

        parameters = parse_query(request.query)
        ok, error = check_authorization(
            parameters,
            "ios-smoke-client",
            "profile",
            redirect_uri_check=lambda uri: (
                urlsplit(uri).scheme == "nativeoidc-smoke"
                and urlsplit(uri).netloc == "oauth"
                and urlsplit(uri).path == "/callback"
            ),
        )
        if not ok:
            self.respond(400, b"Invalid authorization request")
            return

        self.server.authorization = {
            "client_id": single(parameters, "client_id"),
            "redirect_uri": single(parameters, "redirect_uri"),
            "state": single(parameters, "state"),
            "challenge": single(parameters, "code_challenge"),
        }
        callback = urlsplit(single(parameters, "redirect_uri"))
        callback = callback._replace(
            query=urlencode({"code": "mock-authorization-code", "state": single(parameters, "state")})
        )
        self.respond(
            302,
            b"",
            {"Location": urlunsplit(callback)},
        )

    def do_POST(self):
        if self.path != "/token":
            self.respond(404, b"")
            return
        try:
            length = int(self.headers.get("Content-Length", "0"))
            if length < 0 or length > 16 * 1024:
                raise ValueError("invalid request size")
            body = self.rfile.read(length)
            parameters = parse_form_body(body)
        except (UnicodeDecodeError, ValueError):
            self.respond(400, b"Invalid token request")
            return

        authorization = self.server.authorization
        if authorization is None:
            self.respond(400, b"Invalid token request")
            return

        ok, error = check_token(
            parameters,
            authorization,
            "ios-smoke-client",
            "mock-authorization-code",
            authorization["challenge"],
        )
        if not ok:
            self.respond(400, b"Invalid token request")
            return

        self.respond(
            200,
            json.dumps(
                {
                    "access_token": "mock-access-token",
                    "token_type": "Bearer",
                    "expires_in": 3600,
                    "refresh_token": "mock-refresh-token",
                    "scope": "profile",
                }
            ).encode(),
            {"Content-Type": "application/json", "Cache-Control": "no-store"},
        )

    def respond(self, status, body, headers=None):
        self.send_response(status)
        for name, value in (headers or {}).items():
            self.send_header(name, value)
        self.send_header("Content-Length", str(len(body)))
        self.send_header("Connection", "close")
        self.end_headers()
        self.wfile.write(body)

    def log_message(self, format_string, *args):
        print(format_string % args, flush=True)


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--port-file", required=True)
    args = parser.parse_args()

    server = OAuthProvider(("127.0.0.1", 0), OAuthHandler)
    port_file = Path(args.port_file)
    port_file.parent.mkdir(parents=True, exist_ok=True)
    port_file.write_text(f"{server.server_port}\n", encoding="ascii")
    print(f"mock OAuth provider listening on 127.0.0.1:{server.server_port}", flush=True)
    server.serve_forever()


if __name__ == "__main__":
    main()
