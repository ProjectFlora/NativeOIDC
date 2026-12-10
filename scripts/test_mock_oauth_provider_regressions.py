"""HTTP regression tests for behaviors the shared request checks must keep.

Both Python mock OAuth providers use scripts/mock_oauth_provider_common.py.
These tests drive each provider over HTTP and pin behaviors that the move to
the shared module once lost:

* An authorization request with a bare query field (no `=`) is still
  accepted, because the query is parsed leniently.
* A token request whose verifier decodes to non-ASCII text is answered with
  HTTP 400 instead of failing inside the handler.
* The desktop (real-browser) provider serves the token only once.
"""

import base64
import hashlib
import http.client
import importlib.util
import os
import sys
import threading
import unittest
from urllib.parse import urlencode

SCRIPTS = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, SCRIPTS)
import real_browser_mock_provider as desktop  # noqa: E402

_spec = importlib.util.spec_from_file_location(
    "ios_mock_oauth_provider", os.path.join(SCRIPTS, "ios-mock-oauth-provider.py")
)
ios = importlib.util.module_from_spec(_spec)
_spec.loader.exec_module(ios)

VERIFIER = "regression-verifier-0123456789-abcdefghijklmnopqrstuvwxyz"
# Percent-encoded UTF-8 for "é": the body itself is ASCII, the decoded
# verifier is not.
NON_ASCII_VERIFIER_FIELD = "code_verifier=%C3%A9" + "a" * 43


def challenge(verifier):
    digest = hashlib.sha256(verifier.encode("ascii")).digest()
    return base64.urlsafe_b64encode(digest).rstrip(b"=").decode("ascii")


class RegressionMixin:
    """Shared cases; subclasses start a provider and describe its client."""

    client_id = None
    scope = "profile"
    callback = None
    code = None

    def request(self, method, path, body=None, headers=None):
        connection = http.client.HTTPConnection("127.0.0.1", self.port, timeout=5)
        try:
            connection.request(method, path, body=body, headers=headers or {})
            response = connection.getresponse()
            return response.status, dict(response.getheaders()), response.read()
        finally:
            connection.close()

    def authorization_query(self):
        return urlencode(
            {
                "client_id": self.client_id,
                "response_type": "code",
                "scope": self.scope,
                "code_challenge_method": "S256",
                "code_challenge": challenge(VERIFIER),
                "state": "state-value",
                "redirect_uri": self.callback,
            }
        )

    def token_fields(self):
        return urlencode(
            {
                "grant_type": "authorization_code",
                "code": self.code,
                "client_id": self.client_id,
                "redirect_uri": self.callback,
            }
        )

    def token(self, body):
        return self.request(
            "POST",
            "/token",
            body=body,
            headers={"Content-Type": "application/x-www-form-urlencoded"},
        )

    def test_accepts_an_authorization_request_with_a_bare_query_field(self):
        status, headers, _ = self.request(
            "GET", "/authorize?" + self.authorization_query() + "&bare"
        )
        self.assertEqual(status, 302)
        self.assertTrue(headers["Location"].startswith(self.callback + "?"))

    def test_rejects_a_token_request_with_a_non_ascii_verifier(self):
        self.assertEqual(
            self.request("GET", "/authorize?" + self.authorization_query())[0], 302
        )
        status, _, _ = self.token(self.token_fields() + "&" + NON_ASCII_VERIFIER_FIELD)
        self.assertEqual(status, 400)


class IosProviderRegressionTestCase(RegressionMixin, unittest.TestCase):
    client_id = "ios-smoke-client"
    callback = "nativeoidc-smoke://oauth/callback"
    code = "mock-authorization-code"

    def setUp(self):
        self.provider = ios.OAuthProvider(("127.0.0.1", 0), ios.OAuthHandler)
        self.port = self.provider.server_port
        threading.Thread(target=self.provider.serve_forever, daemon=True).start()

    def tearDown(self):
        self.provider.shutdown()
        self.provider.server_close()


class DesktopProviderRegressionTestCase(RegressionMixin, unittest.TestCase):
    client_id = desktop.CLIENT_ID
    scope = desktop.SCOPE
    callback = "http://127.0.0.1:49152/oauth/callback"
    code = desktop.AUTHORIZATION_CODE

    def setUp(self):
        self.provider = desktop.Provider()
        self.port = self.provider.server_port
        threading.Thread(target=self.provider.serve_forever, daemon=True).start()

    def tearDown(self):
        self.provider.shutdown()
        self.provider.server_close()

    def test_rejects_a_second_token_exchange_after_the_first_completes(self):
        self.assertEqual(
            self.request("GET", "/authorize?" + self.authorization_query())[0], 302
        )
        body = self.token_fields() + "&" + urlencode({"code_verifier": VERIFIER})
        self.assertEqual(self.token(body)[0], 200)
        self.assertTrue(self.provider.completed.wait(timeout=5))

        status, _, _ = self.token(body)
        self.assertEqual(status, 400)


if __name__ == "__main__":
    unittest.main()
