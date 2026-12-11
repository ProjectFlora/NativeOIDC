import base64
import binascii
import hashlib
import re
import sys

B64 = re.compile(r"[A-Za-z0-9+/=]+$")
# Non-greedy: a file may hold several blocks (a secret with multiple keys).
ARMOR = re.compile(
    r"-----BEGIN PGP (?:PUBLIC|SECRET|PRIVATE) KEY BLOCK-----(.*?)\n"
    r"-----END PGP (?:PUBLIC|SECRET|PRIVATE) KEY BLOCK-----",
    re.S)


def fail(message):
    print("check-gpg-keyserver: %s" % message, file=sys.stderr)
    sys.exit(1)


def crc24(data):
    crc = 0xB704CE
    for byte in data:
        crc ^= byte << 16
        for _ in range(8):
            crc <<= 1
            if crc & 0x1000000:
                crc &= 0x00FFFFFF
                crc ^= 0x864CFB
    return crc & 0xFFFFFF


def pad(s):
    s = s.rstrip("=")
    return s + "=" * (-len(s) % 4)


def _decode_lines(lines):
    try:
        return base64.b64decode(pad("".join(lines)), validate=True)
    except (binascii.Error, ValueError):
        return None


def _looks_like_footer(line):
    # RFC 9580 section 6.1: '=' + 4 base64 chars; the RFC 4880 form is
    # 4 chars + '=='. Real data lines end at a 4-char boundary, so a short
    # final line of this shape is a footer (when it is not, the fallback
    # below decodes every line as payload).
    if line.startswith("="):
        return len(line) <= 6
    return len(line) == 6 and line.endswith("==")


def _check_footer(data, footer):
    # RFC 9580 section 6.1: the footer is optional and a missing or
    # disagreeing one MUST NOT reject the object, so this only warns.
    # The packet parse (and, for key server responses, the key server's
    # own data) is the real validation.
    try:
        crc = base64.b64decode(pad(footer.lstrip("=")), validate=True)
    except (binascii.Error, ValueError):
        print("note: the armor CRC24 footer is malformed; continuing anyway", file=sys.stderr)
        return
    if len(crc) != 3 or crc24(data) != int.from_bytes(crc, "big"):
        print("note: the armor CRC24 footer does not match the data; continuing anyway "
              "(RFC 9580 section 6.1: a mismatched footer must not reject a key)", file=sys.stderr)


def decode_block(text):
    """Decode one armored block (or a raw base64 blob) to bytes.

    Returns None when the base64 payload cannot be recovered.
    """
    lines = [line.strip() for line in text.splitlines()
             if line.strip() and B64.fullmatch(line.strip())]
    if not lines:
        return None
    if len(lines) >= 2 and _looks_like_footer(lines[-1]):
        payload_lines = lines[:-1]
    else:
        payload_lines = lines
    data = _decode_lines(payload_lines)
    if data is None and len(payload_lines) != len(lines):
        # The "footer" did not yield a decodable payload; it may have been
        # a short final data line instead.
        data = _decode_lines(lines)
    if data is None:
        return None
    if len(payload_lines) != len(lines):
        _check_footer(data, lines[-1])
    return data


def key_blocks(text):
    blocks = ARMOR.findall(text)
    if blocks:
        return blocks
    stripped = "".join(text.split())
    if stripped and B64.fullmatch(stripped):
        return [text]
    return []


def _reject_truncated_packet(tag):
    # The data ends in the middle of a packet (its header or body). For a
    # primary key packet (tag 5/6) that is corruption the gate must reject:
    # a valid key earlier in the same block must not let the run through.
    # Other packet types (subkeys, signatures, user ids) only end the parse:
    # they are not part of the gate's verdict.
    if tag in (5, 6):
        fail("a primary key packet is truncated; check the key material for corruption")


def iter_packets(data):
    """Yield (tag, body) for each OpenPGP packet (RFC 9580 section 4.2).

    A packet that does not fit in the remaining data fails the gate when it
    is a primary key packet (see _reject_truncated_packet) and otherwise
    ends the parse."""
    i = 0
    n = len(data)
    while i < n:
        first = data[i]
        if not (first & 0x80):
            i += 1
            continue
        if first & 0x40:
            # New form: tag is bits 5..0, then the new partial/full length.
            tag = first & 0x3F
            i += 1
            if i >= n:
                _reject_truncated_packet(tag)
                return
            l0 = data[i]
            if l0 < 192:
                length = l0
                i += 1
            elif l0 < 224:
                if i + 1 >= n:
                    _reject_truncated_packet(tag)
                    return
                length = ((l0 - 192) << 8) + data[i + 1] + 192
                i += 2
            elif l0 == 255:
                if i + 4 > n:
                    _reject_truncated_packet(tag)
                    return
                length = int.from_bytes(data[i + 1:i + 5], "big")
                i += 5
            else:
                length = 0
                while i < n:
                    l = data[i]
                    if 224 <= l < 255:
                        length += 1 << (l & 0x1F)
                        i += 1
                    elif l < 192:
                        length += l
                        i += 1
                        break
                    elif l < 224:
                        if i + 1 >= n:
                            _reject_truncated_packet(tag)
                            return
                        length += ((l - 192) << 8) + data[i + 1] + 192
                        i += 2
                        break
                    else:
                        if i + 4 > n:
                            _reject_truncated_packet(tag)
                            return
                        length += int.from_bytes(data[i + 1:i + 5], "big")
                        i += 5
                        break
        else:
            # Legacy form: tag is bits 5..2, length type is bits 1..0.
            tag = (first >> 2) & 0x0F
            length_type = first & 0x03
            if length_type == 0:
                if i + 1 >= n:
                    _reject_truncated_packet(tag)
                    return
                length = data[i + 1]
                i += 2
            elif length_type == 1:
                length = int.from_bytes(data[i + 1:i + 3], "big")
                i += 3
            elif length_type == 2:
                length = int.from_bytes(data[i + 1:i + 5], "big")
                i += 5
            else:
                length = n - i - 1
                i += 1
        if i + length > n:
            _reject_truncated_packet(tag)
            return
        yield tag, data[i:i + length]
        i += length


def fingerprint_v4(body):
    return hashlib.sha1(b"\x99" + len(body).to_bytes(2, "big") + body).hexdigest().upper()


# Symmetric ciphers and their block sizes in octets (RFC 9580 section 9.3).
# The block size is the size of the IV in a passphrase-protected secret
# key packet.
CIPHER_BLOCK_SIZES = {
    1: 8,    # IDEA
    2: 8,    # TripleDES
    3: 8,    # CAST5
    4: 8,    # Blowfish
    7: 16,   # AES-128
    8: 16,   # AES-192
    9: 16,   # AES-256
    10: 16,  # Twofish
    11: 16,  # Camellia-128
    12: 16,  # Camellia-192
    13: 16,  # Camellia-256
}

# Size in octets of the type-specific fields of an S2K specifier, not
# counting the 1-octet S2K type (RFC 9580 section 3.7.1).
S2K_FIELD_SIZES = {
    0: 1,    # simple: 1-octet hash algorithm
    1: 8,    # salted: 8-octet salt
    3: 9,    # iterated and salted: 8-octet salt + 1-octet count code
}


def _mpi_end(data, i):
    """Return the index just past the MPI (RFC 9580 section 3.2) at data[i],
    or None when it is truncated. The 2-octet length is in bits; a
    non-minimal encoding (leading octet with a clear top bit) is tolerated
    because the section 3.2 minimal rule is a version 6 MUST only."""
    if i + 2 > len(data):
        return None
    bits = int.from_bytes(data[i:i + 2], "big")
    if bits == 0:
        return i + 2
    end = i + 2 + (bits + 7) // 8
    return end if end <= len(data) else None


def _mpi_run(data):
    """Count the consecutive MPIs spanning data exactly; None when any MPI is
    truncated. An MPI's bit count bounds its content, so a random octet
    stream usually fails this walk: a passing run is a strong structural
    signal that the octets really are secret key material."""
    count = 0
    i = 0
    while i < len(data):
        end = _mpi_end(data, i)
        if end is None:
            return None
        i = end
        count += 1
        if count > 256:
            return None
    return count


def _public_material_end(body):
    """Locate the end of the algorithm-specific public key material of a
    version 4 key packet body (RFC 9580 sections 5.5.2.2 and 5.5.5).
    Returns the index in the body just past the material, or None when the
    material cannot be parsed (unknown algorithm, or an MPI whose declared
    bit count overruns the packet). In a secret key packet that index is
    where the S2K usage octet begins (section 5.5.3) and the tail is
    validated separately, so the material itself need not run to the end of
    the body; a public key packet's material does."""
    if len(body) < 7 or body[0] != 4:
        return None
    algo = body[5]
    mat = body[6:]
    if algo in (1, 2, 3):  # RSA: modulus, public exponent (5.5.5.2)
        end = _mpi_end(mat, 0)
        end = _mpi_end(mat, end) if end is not None else None
    elif algo in (16, 17):  # ElGamal (16) / DSA (17): p, q, g, y
        end = 0
        for _ in range(4):
            end = _mpi_end(mat, end)
            if end is None:
                break
    elif algo in (18, 19):  # ECDH / ECDSA: [1-octet len][curve OID][point MPI]
        if mat[0] in (0, 0xFF):  # reserved variable-length values
            return None
        end = 1 + mat[0]
        end = _mpi_end(mat, end) if end <= len(mat) else None
        if end is not None and algo == 18:  # ECDH appends [1-octet len][KDF]
            if end + 1 > len(mat) or mat[end] in (0, 0xFF):
                end = None
            else:
                end += 1 + mat[end]
                if end > len(mat):
                    end = None
    elif algo == 22:  # EdDSA: [1-octet len][curve OID][MPI: format + key]
        if mat[0] in (0, 0xFF):
            return None
        end = 1 + mat[0]
        if end + 2 > len(mat):
            end = None
        else:
            bits = int.from_bytes(mat[end:end + 2], "big")
            octets = (bits + 7) // 8 if bits else 0
            if octets < 2:  # a point is at least a format + 1 key octet
                end = None
            else:
                end += 2 + octets
                if end > len(mat):
                    end = None
    else:
        return None  # unknown or reserved public key algorithm
    if end is None or end <= 0 or end >= len(mat):
        # The material is empty, or ran all the way to the end of the body:
        # a secret key packet must have a non-empty tail after it.
        return None
    return 6 + end


def _secret_tail_ok(body, b):
    """Check the secret key fields (RFC 9580 section 5.5.3) of a version 4
    secret key packet from body[b], the S2K usage octet, to the end of the
    body. The fingerprint uses only the public part, so this is a sanity
    gate: a secret packet whose tail does not parse will not import cleanly
    in any implementation, and its public part is not trusted."""
    n = len(body)
    usage = body[b]
    if usage == 0:
        # Unprotected: [secret MPIs][2-octet checksum of the secret material].
        if n - b < 5:
            return False
        mpis = body[b + 1:-2]
        return _mpi_run(mpis) is not None and \
            sum(mpis) % 65536 == int.from_bytes(body[-2:], "big")
    if 1 <= usage <= 13:
        # Legacy form: the usage octet is the cipher (simple MD5 S2K).
        # [cipher][IV][CFB-encrypted (secret MPIs + 2-octet checksum)].
        iv = CIPHER_BLOCK_SIZES.get(usage)
        return iv is not None and n - b >= 1 + iv + 16
    if usage in (253, 254, 255) or 100 <= usage <= 110:
        # [cipher][S2K type][type-specific fields][IV][CFB-encrypted data].
        if n - b < 3:
            return False
        iv = CIPHER_BLOCK_SIZES.get(body[b + 1])
        if iv is None:
            return False
        if usage in (253, 254, 255):
            s2k = S2K_FIELD_SIZES.get(body[b + 2])
            if s2k is not None:
                return n - b >= 2 + 1 + s2k + iv + 16
        # Private/experimental S2K types (100-110) have a variable field
        # size; only the minimum can be checked.
        return n - b >= 2 + 1 + iv + 16
    return False


def key_fingerprint(tag, body):
    """Return (fingerprint, problem) for a key packet (RFC 9580 section
    5.5.4.2). For a secret key or secret subkey packet (tag 5/7) the
    fingerprint is that of the embedded public part: key servers serve that
    part and consumers verify signatures against it. problem is None when
    the fingerprint is computable, else a human-readable reason."""
    if not body or body[0] != 4:
        return None, None
    if tag in (6, 14):
        return fingerprint_v4(body), None
    if tag in (5, 7):
        end = _public_material_end(body)
        if end is None:
            return None, "its public key material could not be parsed " \
                "(algorithm %d)" % body[5]
        if not _secret_tail_ok(body, end):
            return None, "its secret key protection fields could not be " \
                "parsed (S2K usage octet %d)" % body[end]
        return fingerprint_v4(body[:end]), None
    return None, None


def primary_fingerprints(path):
    """Return the version 4 primary key fingerprints of the key material.

    A primary key this check cannot fingerprint (an unsupported version, a
    secret packet whose fields do not parse, or a truncated packet) fails
    the gate: its publication cannot be verified, and a key whose
    publication cannot be verified must not let the run through (a v4 key
    in the same secret cannot stand in for it). Subkeys are deliberately not
    checked, so their problems only merit a note. The material must also
    carry secret key material (a secret key or secret subkey packet): a
    public-only secret cannot sign, so the run would fail only at the Maven
    signing step, after a full build."""
    try:
        text = open(path, encoding="utf-8", errors="replace").read()
    except OSError as error:
        fail("cannot read the key material: %s" % error)
    blocks = key_blocks(text)
    if not blocks:
        fail("no PGP key block in GPG_PRIVATE_KEY (expected an ASCII-armored key, or a single raw base64 key)")
    fprs = []
    saw_secret = False
    for block in blocks:
        data = decode_block(block)
        if data is None:
            fail("the key material is not valid base64/OpenPGP data; the secret value may be corrupted")
        for tag, body in iter_packets(data):
            if tag not in (5, 6, 7, 14) or not body:
                continue
            if tag in (5, 7):
                saw_secret = True
            if body[0] != 4:
                if tag in (5, 6):
                    fail("a version %d primary key is in GPG_PRIVATE_KEY, but this check "
                         "supports version 4 keys only; remove it from the secret if it is "
                         "not the release signing key, or verify its publication manually"
                         % body[0])
                print("note: a version %d subkey is not checked directly (this check "
                      "supports version 4 keys only)" % body[0], file=sys.stderr)
                continue
            fpr, problem = key_fingerprint(tag, body)
            if problem is not None:
                if tag in (5, 6):
                    fail("a primary key packet is malformed (%s); its fingerprint cannot be "
                         "derived, so its publication cannot be verified; check the secret "
                         "for corruption" % problem)
                print("note: a subkey packet is malformed (%s); it is not checked directly"
                      % problem, file=sys.stderr)
                continue
            if tag in (5, 6):
                if fpr not in fprs:
                    fprs.append(fpr)
            else:
                print("note: subkey %s is not checked directly; a lookup by the primary "
                      "fingerprint returns it" % fpr, file=sys.stderr)
    if not fprs:
        fail("no version-4 primary key packet found in GPG_PRIVATE_KEY")
    if not saw_secret:
        fail("GPG_PRIVATE_KEY contains no secret key material (only public key packets); "
             "release signing requires the secret key, so the run would fail at the "
             "Maven signing step. Set the repository secret to the ASCII-armored "
             "secret key block (export it with: gpg --armor --export-secret-keys <fpr>)")
    return fprs


def contains_fingerprint(path, fpr):
    try:
        text = open(path, encoding="utf-8", errors="replace").read()
    except OSError:
        return False
    for block in key_blocks(text):
        data = decode_block(block)
        if data is None:
            continue
        for tag, body in iter_packets(data):
            if tag == 6 and body and body[0] == 4 and fingerprint_v4(body) == fpr:
                return True
    return False


def main():
    if len(sys.argv) == 3 and sys.argv[1] == "fprs":
        for fpr in primary_fingerprints(sys.argv[2]):
            print(fpr)
    elif len(sys.argv) == 4 and sys.argv[1] == "verify":
        sys.exit(0 if contains_fingerprint(sys.argv[3], sys.argv[2].upper()) else 1)
    else:
        fail("usage: parse_key.py fprs KEYFILE | verify FPR KEYFILE")


main()
