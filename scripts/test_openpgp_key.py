"""Tests for scripts/openpgp_key.py.

The parser is the standard-library Python program that
check-gpg-keyserver.sh used to embed in a heredoc. These tests drive the
parser directly (as a subprocess), rather than through the shell script, so
the fingerprint computation and the accept/reject decisions are covered
without a keyserver round trip.
"""
import base64
import os
import subprocess
import tempfile
import unittest

PARSER = os.path.join(os.path.dirname(os.path.abspath(__file__)),
                      "openpgp_key.py")

# RFC 9580 appendix A.1: a version 4 Ed25519 key. The fingerprint is fixed
# by the RFC text, so any parser regression changes it.
RFC_ED25519_KEY = """-----BEGIN PGP PUBLIC KEY BLOCK-----

xjMEU/NfCxYJKwYBBAHaRw8BAQdAPwmJlL3ZFu1AUxl5NOSofIBzOhKA1i+AEJku
Q+47JAY=
-----END PGP PUBLIC KEY BLOCK-----
"""

RFC_ED25519_FPR = "C959BDBAFA32A2F89A153B678CFDE12197965A9A"

# A version 4 RSA public key (pgpy-generated), used as a distinct key for
# verify mismatch tests.
RSA_PUBLIC_KEY = """-----BEGIN PGP PUBLIC KEY BLOCK-----

xsBNBGr+k/IBCACyYF8Zu1d64vWaqKo/srYiuvGGnGHP/vVHKpxVf6/HrxQNhTi+
HhfYslVRg7Z9zAk3MkT8ym0iywF3AxeX9VxSgUpFkNEPh4kvan2JwNnOms20tQFh
qxUnE0lVso+lgCjk4KKMxJ8lY7bYolzO5iBB1WeYN9rbwlA+Mye0Y6CKqxth18oO
CCJ+5Lk8QrLSVyX6Kn0XLcOH5jjUQil6cxjrtZC4k3kKEP8VrPFA8TEk9cqsby/c
FmnybHLVkTMos6qqbzxDmXuHFji5yMTv3XykktQYBKux1WdhQ0x0qHhDSUEPtZhw
D6CtbuJhSl6Fz+VzyeExDp3ce1g9maLz1liLABEBAAE=
=xcov
-----END PGP PUBLIC KEY BLOCK-----
"""

RSA_FPR = "AEBD6A4F75879B7918B541DB2B43D0EE520CF7F5"

# The same RFC 9580 appendix A.1 key as a version 4 *secret* key packet
# (type 5): the RFC-fixed public part, followed by the secret key fields of
# section 5.5.3. The fingerprint of a secret key packet is that of its
# embedded public part, so it must yield the same RFC-fixed C959... either way.
A1_PUBLIC_PART = bytes.fromhex(
    "0453f35f0b16092b06010401da470f0101"
    "07403f098994bdd916ed4053197934e4a87c80733a1280d62f8010992e43ee3b2406")
A1_SECRET_D = bytes.fromhex(
    "1a8b1ff05ded48e18bf50166c664ab023ea70003d78d9e41f5758a91d850f8d2")


def _a1_secret_packet(tail):
    body = A1_PUBLIC_PART + tail
    return b"\xc5" + bytes([len(body)]) + body  # new format, tag 5, 1-octet length


def _a1_tail_unprotected():
    # S2K usage 0: [secret MPI][2-octet checksum of the secret material].
    # D starts with 0x1a, so its minimal bit count is 253.
    mpi = b"\x00\xfd" + A1_SECRET_D
    return b"\x00" + mpi + bytes((sum(mpi) % 65536).to_bytes(2, "big"))


def _a1_tail_corrupted():
    # A bit flipped in the secret material leaves the checksum stale.
    d = bytearray(A1_SECRET_D)
    d[5] ^= 1
    mpi = b"\x00\xfd" + bytes(d)
    good = b"\x00\xfd" + A1_SECRET_D
    return b"\x00" + mpi + bytes((sum(good) % 65536).to_bytes(2, "big"))


def _secret_armor(packet):
    b64 = base64.b64encode(packet).decode()
    lines = [b64[i:i + 64] for i in range(0, len(b64), 64)]
    return ("-----BEGIN PGP SECRET KEY BLOCK-----\n\n%s\n"
            "-----END PGP SECRET KEY BLOCK-----\n" % "\n".join(lines))


A1_SECRET_KEY = _secret_armor(_a1_secret_packet(_a1_tail_unprotected()))
A1_SECRET_KEY_CORRUPTED = _secret_armor(_a1_secret_packet(_a1_tail_corrupted()))


class ParserTests(unittest.TestCase):
    def run_parser(self, *args):
        return subprocess.run(["python3", PARSER, *args],
                              capture_output=True, text=True, timeout=60)

    def write_key(self, content):
        fd, path = tempfile.mkstemp(suffix=".asc")
        with os.fdopen(fd, "w") as f:
            f.write(content)
        self.addCleanup(os.unlink, path)
        return path

    def test_fprs_secret_key(self):
        key = self.write_key(A1_SECRET_KEY)
        r = self.run_parser("fprs", key)
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertIn(RFC_ED25519_FPR, r.stdout)

    def test_fprs_public_only(self):
        key = self.write_key(RFC_ED25519_KEY)
        r = self.run_parser("fprs", key)
        self.assertEqual(r.returncode, 1, r.stdout)
        self.assertIn("no secret key material", r.stderr)

    def test_fprs_corrupted(self):
        key = self.write_key(A1_SECRET_KEY_CORRUPTED)
        r = self.run_parser("fprs", key)
        self.assertEqual(r.returncode, 1, r.stdout)
        self.assertIn("could not be parsed", r.stderr)

    def test_verify_matching(self):
        key = self.write_key(RFC_ED25519_KEY)
        r = self.run_parser("verify", RFC_ED25519_FPR, key)
        self.assertEqual(r.returncode, 0, r.stdout)

    def test_verify_mismatch(self):
        key = self.write_key(RSA_PUBLIC_KEY)
        r = self.run_parser("verify", RFC_ED25519_FPR, key)
        self.assertEqual(r.returncode, 1, r.stdout)

    def test_verify_lowercase(self):
        # verify uppercases the fingerprint before comparing.
        key = self.write_key(RFC_ED25519_KEY)
        r = self.run_parser("verify", RFC_ED25519_FPR.lower(), key)
        self.assertEqual(r.returncode, 0, r.stdout)

    def test_usage(self):
        r = self.run_parser()
        self.assertEqual(r.returncode, 1, r.stdout)
        self.assertIn("usage", r.stderr)


if __name__ == "__main__":
    unittest.main()
