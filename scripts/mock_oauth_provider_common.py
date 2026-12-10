r"""Shared request validation for the Python mock OAuth providers.

Both `ios-mock-oauth-provider.py` and `real_browser_mock_provider.py`
validate the same authorization and token requests. This module holds the
checks that are identical in both, so each provider keeps only its own
callback model, lifecycle, and result recording.

The module is imported by both providers, which run directly as
`python3 scripts/<name>.py` (and `python scripts\<name>.py` on Windows).
"""

import base64
import hashlib
from urllib.parse import parse_qs


def single(parameters, name):
    """Return the single value for `name`, or None if absent or duplicated."""
    values = parameters.get(name, [])
    return values[0] if len(values) == 1 else None


def parse_form_body(body):
    """Parse an ASCII form body with a 16 KiB limit and strict parsing.

    Returns the parsed parameters, or raises ValueError/UnicodeDecodeError.
    """
    if isinstance(body, str):
        body = body.encode("ascii")
    if len(body) > 16 * 1024:
        raise ValueError("request body too large")
    return parse_qs(body.decode("ascii"), keep_blank_values=True, strict_parsing=True)


def parse_query(query):
    """Parse a URL query string leniently.

    Unlike the token-body parser, this keeps blank values and tolerates
    fields without a value separator, matching the original behavior.
    """
    return parse_qs(query, keep_blank_values=True)


def s256(verifier):
    """Return the S256 challenge for a PKCE verifier."""
    digest = hashlib.sha256(verifier.encode("ascii")).digest()
    return base64.urlsafe_b64encode(digest).rstrip(b"=").decode("ascii")


def check_authorization(parameters, client_id, scope, redirect_uri_check=None):
    """Check the authorization request parameters.

    Returns (ok, error_message). The `redirect_uri_check` is an optional
    callable that takes the redirect URI and returns True if it is valid.
    """
    if single(parameters, "client_id") != client_id:
        return False, "invalid client_id"
    if single(parameters, "response_type") != "code":
        return False, "invalid response_type"
    if single(parameters, "scope") != scope:
        return False, "invalid scope"
    if single(parameters, "code_challenge_method") != "S256":
        return False, "invalid code_challenge_method"
    if not single(parameters, "state"):
        return False, "missing state"
    if not single(parameters, "code_challenge"):
        return False, "missing code_challenge"
    redirect_uri = single(parameters, "redirect_uri")
    if not redirect_uri:
        return False, "missing redirect_uri"
    if redirect_uri_check is not None and not redirect_uri_check(redirect_uri):
        return False, "invalid redirect_uri"
    return True, None


def check_token(parameters, authorization, client_id, code, expected_challenge):
    """Check the token request parameters against the stored authorization.

    Returns (ok, error_message).
    """
    if single(parameters, "grant_type") != "authorization_code":
        return False, "invalid grant_type"
    if single(parameters, "code") != code:
        return False, "invalid code"
    if single(parameters, "client_id") != client_id:
        return False, "invalid client_id"
    if single(parameters, "redirect_uri") != authorization.get("redirect_uri"):
        return False, "invalid redirect_uri"
    verifier = single(parameters, "code_verifier")
    if not verifier:
        return False, "missing code_verifier"
    try:
        verifier.encode("ascii")
    except UnicodeEncodeError:
        return False, "invalid code_verifier"
    if s256(verifier) != expected_challenge:
        return False, "invalid code_verifier"
    return True, None
