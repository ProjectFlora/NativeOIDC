"""Tests for scripts/ios-mock-oauth-provider.py and the shared module.

The iOS provider drives the iOS sample's mock mode, so a broken provider
would make a manual or CI run fail for reasons unrelated to the app. These
tests run the flow with a plain HTTP client standing in for the app.
"""

import base64
import hashlib
import http.client
import json
import os
import signal
import subprocess
import sys
import tempfile
import threading
import unittest
from urllib.parse import parse_qs, urlencode, urlsplit

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import importlib.util

# Import the provider module (the filename has dashes, so use importlib)
spec = importlib.util.spec_from_file_location(
    "ios_mock_oauth_provider",
    os.path.join(os.path.dirname(os.path.abspath(__file__)), "ios-mock-oauth-provider.py"),
)
provider_module = importlib.util.module_from_spec(spec)
spec.loader.exec_module(provider_module)

import mock_oauth_provider_common as common  # noqa: E402

SCRIPT = os.path.join(
    os.path.dirname(os.path.abspath(__file__)), "ios-mock-oauth-provider.py"
)
VERIFIER = "ios-smoke-verifier-0123456789-abcdefghijklmnopqrstuvwxyz"
CALLBACK = "nativeoidc-smoke://oauth/callback"


def challenge(verifier):
    digest = hashlib.sha256(verifier.encode("ascii")).digest()
    return base64.urlsafe_b64encode(digest).rstrip(b"=").decode("ascii")


def authorization_query(**overrides):
    parameters = {
        "client_id": "ios-smoke-client",
        "response_type": "code",
        "scope": "profile",
        "code_challenge_method": "S256",
        "code_challenge": challenge(VERIFIER),
        "state": "state-value",
        "redirect_uri": CALLBACK,
    }
    parameters.update(overrides)
    return urlencode({k: v for k, v in parameters.items() if v is not None})


def token_body(**overrides):
    parameters = {
        "grant_type": "authorization_code",
        "code": "mock-authorization-code",
        "client_id": "ios-smoke-client",
        "redirect_uri": CALLBACK,
        "code_verifier": VERIFIER,
    }
    parameters.update(overrides)
    return urlencode({k: v for k, v in parameters.items() if v is not None})


class SharedModuleTestCase(unittest.TestCase):
    def test_single_returns_none_for_missing(self):
        self.assertIsNone(common.single({}, "missing"))

    def test_single_returns_none_for_duplicated(self):
        self.assertIsNone(common.single({"a": ["1", "2"]}, "a"))

    def test_single_returns_value(self):
        self.assertEqual(common.single({"a": ["1"]}, "a"), "1")

    def test_s256(self):
        self.assertEqual(common.s256(VERIFIER), challenge(VERIFIER))

    def test_check_authorization_accepts_valid(self):
        parameters = parse_qs("client_id=test&response_type=code&scope=profile&code_challenge_method=S256&state=s&code_challenge=c&redirect_uri=http://example.com/callback")
        ok, error = common.check_authorization(parameters, "test", "profile")
        self.assertTrue(ok)
        self.assertIsNone(error)

    def test_check_authorization_rejects_wrong_client(self):
        parameters = parse_qs("client_id=wrong&response_type=code&scope=profile&code_challenge_method=S256&state=s&code_challenge=c&redirect_uri=http://example.com/callback")
        ok, error = common.check_authorization(parameters, "test", "profile")
        self.assertFalse(ok)
        self.assertEqual(error, "invalid client_id")

    def test_check_token_accepts_valid(self):
        parameters = parse_qs("grant_type=authorization_code&code=c&client_id=test&redirect_uri=http://example.com/callback&code_verifier=" + VERIFIER)
        authorization = {"redirect_uri": "http://example.com/callback", "challenge": challenge(VERIFIER)}
        ok, error = common.check_token(parameters, authorization, "test", "c", challenge(VERIFIER))
        self.assertTrue(ok)
        self.assertIsNone(error)

    def test_check_token_rejects_wrong_verifier(self):
        parameters = parse_qs("grant_type=authorization_code&code=c&client_id=test&redirect_uri=http://example.com/callback&code_verifier=wrong")
        authorization = {"redirect_uri": "http://example.com/callback", "challenge": challenge(VERIFIER)}
        ok, error = common.check_token(parameters, authorization, "test", "c", challenge(VERIFIER))
        self.assertFalse(ok)
        self.assertEqual(error, "invalid code_verifier")


class ProviderTestCase(unittest.TestCase):
    def setUp(self):
        self.provider = provider_module.OAuthProvider(("127.0.0.1", 0), provider_module.OAuthHandler)
        self.thread = threading.Thread(target=self.provider.serve_forever, daemon=True)
        self.thread.start()

    def tearDown(self):
        self.provider.shutdown()
        self.provider.server_close()

    def request(self, method, path, body=None, headers=None):
        connection = http.client.HTTPConnection("127.0.0.1", self.provider.server_port, timeout=5)
        try:
            connection.request(method, path, body=body, headers=headers or {})
            response = connection.getresponse()
            return response.status, dict(response.getheaders()), response.read()
        finally:
            connection.close()

    def authorize(self, query=None):
        return self.request(
            "GET",
            "/authorize?" + (query or authorization_query()),
        )

    def token(self, body=None):
        return self.request(
            "POST",
            "/token",
            body=body or token_body(),
            headers={"Content-Type": "application/x-www-form-urlencoded"},
        )

    def test_completes_the_flow(self):
        status, headers, _ = self.authorize()
        self.assertEqual(status, 302)
        location = urlsplit(headers["Location"])
        self.assertEqual(
            f"{location.scheme}://{location.netloc}{location.path}", CALLBACK
        )
        self.assertEqual(
            parse_qs(location.query),
            {"code": ["mock-authorization-code"], "state": ["state-value"]},
        )

        status, headers, body = self.token()
        self.assertEqual(status, 200)
        self.assertEqual(json.loads(body)["access_token"], "mock-access-token")
        self.assertEqual(headers["Content-Type"], "application/json")
        self.assertEqual(headers["Cache-Control"], "no-store")

    def test_unrelated_requests_are_not_errors(self):
        status, _, _ = self.request("GET", "/favicon.ico")
        self.assertEqual(status, 404)

    def test_rejects_authorization_requests_for_other_redirects_or_clients(self):
        cases = [
            authorization_query(redirect_uri="http://localhost:49152/oauth/callback"),
            authorization_query(redirect_uri="http://127.0.0.1/oauth/callback"),
            authorization_query(redirect_uri="http://127.0.0.1:49152/other"),
            authorization_query(redirect_uri="https://127.0.0.1:49152/oauth/callback"),
            authorization_query(client_id="other"),
            authorization_query(code_challenge_method="plain"),
            authorization_query(state=None),
        ]
        for query in cases:
            with self.subTest(query=query):
                status, _, _ = self.authorize(query)
                self.assertEqual(status, 400)

    def test_rejects_token_requests_that_do_not_match_the_authorization(self):
        self.assertEqual(self.authorize()[0], 302)
        for body in [
            token_body(code_verifier="wrong-verifier-0123456789-abcdefghijklmnopqrstuvwxyz"),
            token_body(code="other"),
            token_body(redirect_uri="http://127.0.0.1:49153/oauth/callback"),
            token_body(client_id="other"),
            token_body(grant_type="refresh_token"),
        ]:
            with self.subTest(body=body):
                self.assertEqual(self.token(body)[0], 400)

    def test_rejects_a_token_request_before_authorization(self):
        self.assertEqual(self.token()[0], 400)


class CommandLineTestCase(unittest.TestCase):
    def test_starts_and_reports_the_port(self):
        with tempfile.TemporaryDirectory() as directory:
            port_file = os.path.join(directory, "port.txt")
            process = subprocess.Popen(
                [sys.executable, SCRIPT, "--port-file", port_file],
                stdout=subprocess.PIPE,
                stderr=subprocess.PIPE,
                text=True,
            )
            self.addCleanup(self.stop, process)
            line = process.stdout.readline().strip()
            self.assertTrue(line.startswith("mock OAuth provider listening on 127.0.0.1:"))
            _, port = line.split(":", 1)
            port = int(port.strip())

            # The provider should keep running until stopped
            self.assertIsNone(process.poll())
            self.stop(process)

    @staticmethod
    def stop(process):
        if process.poll() is None:
            process.terminate()
            try:
                process.wait(timeout=5)
            except subprocess.TimeoutExpired:
                process.kill()
                process.wait(timeout=5)
        process.communicate()


if __name__ == "__main__":
    unittest.main()
