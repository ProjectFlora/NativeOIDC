#!/usr/bin/env bash
# Verifies that the public part of the release signing key resolves at the
# key server before any release package is built.
#
# Maven Central's sync validation fetches the signing key's public key from
# a key server; v0.6.0's upload was rejected because the freshly created key
# was not there yet (#131). This check fails the run, before any build job
# starts, if the public key is not resolvable by fingerprint.
#
# It covers every *primary* key in GPG_PRIVATE_KEY. The parser handles a
# secret key block (a GPG_PRIVATE_KEY secret almost always is one) and a
# public key block alike: a secret key packet (type 5) embeds the full public
# key packet (RFC 9580 section 5.5.3), and a version 4 fingerprint is
# computed over that public part only, so the parser recovers the public part
# from the secret packet and fingerprints it. A key server lookup by primary
# fingerprint returns the whole key block, subkeys included, and
# keys.openpgp.org does not resolve subkey fingerprints on the
# by-fingerprint endpoint, so subkeys are deliberately not checked.
#
# Fail-safe: a primary key that cannot be fingerprinted (an unsupported key
# version, a secret packet whose fields do not parse, or a packet truncated
# in its header or body) fails the gate rather than being skipped: its
# publication cannot be verified, so it must not let the run through on the
# strength of another key in the same secret. A secret holding only public
# key material also fails: it cannot sign, so the run would break at the
# Maven signing step, after a full build.
#
# GPG_PRIVATE_KEY is required. This differs from
# check-android-maven-bundle.sh, which skips its signature checks when
# the signing key is unset: this check runs on every release dispatch
# (candidate and publish), and a missing secret would break the Maven
# Central publication, so it fails loudly instead of skipping.
#
# The key material is never echoed; only fingerprints are.
#
# Environment:
#   GPG_PRIVATE_KEY        the ASCII-armored private signing key (required);
#                          one or more keys, or a single raw base64 key
#   KEYSERVER_BASE_URL     default https://keys.openpgp.org
#   KEYSERVER_ATTEMPTS     total attempts per key, default 3
#   KEYSERVER_RETRY_DELAY  seconds between attempts, default 30
#   KEYSERVER_TIMEOUT      per-request timeout in seconds, default 30

set -euo pipefail

if [[ $# -ne 0 ]]; then
    echo "Usage: $0" >&2
    echo "The signing key is taken from the GPG_PRIVATE_KEY environment variable." >&2
    exit 2
fi

KEYSERVER_BASE_URL="${KEYSERVER_BASE_URL:-https://keys.openpgp.org}"
KEYSERVER_ATTEMPTS="${KEYSERVER_ATTEMPTS:-3}"
KEYSERVER_RETRY_DELAY="${KEYSERVER_RETRY_DELAY:-30}"
KEYSERVER_TIMEOUT="${KEYSERVER_TIMEOUT:-30}"

for value in "$KEYSERVER_ATTEMPTS" "$KEYSERVER_RETRY_DELAY" "$KEYSERVER_TIMEOUT"; do
    if [[ ! "$value" =~ ^[0-9]+$ ]]; then
        echo "KEYSERVER_ATTEMPTS, KEYSERVER_RETRY_DELAY and KEYSERVER_TIMEOUT must be non-negative integers" >&2
        exit 2
    fi
done

if [[ -z "${GPG_PRIVATE_KEY:-}" ]]; then
    cat >&2 <<'EOF'
GPG_PRIVATE_KEY is not set.

This check verifies that the release signing key's public key is resolvable
at the key server; Maven Central's sync validation fetches it from there,
and its absence rejected v0.6.0's upload (#131). The Release workflow
injects the repository secret of the same name.

Set the GPG_PRIVATE_KEY repository secret to the ASCII-armored private key
and re-dispatch the run.
EOF
    exit 1
fi

workdir=$(mktemp -d)
trap 'rm -rf "$workdir"' EXIT
key_file="$workdir/key"
printf '%s\n' "$GPG_PRIVATE_KEY" > "$key_file"
chmod 600 "$key_file"

# The parser is standard-library Python so the check runs on any machine
# with python3 (no GnuPG dependency). Fingerprint: RFC 9580 section 5.5.4.2
# (v4: SHA-1 of 0x99 + 2-octet body length + body). A secret key packet
# (type 5) embeds the public key packet, so its public part is recovered by
# parsing the algorithm-specific material (section 5.5.5) and validating the
# secret tail (section 5.5.3); the fingerprint then uses that public part.
script_dir="$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)"

fprs_file="$workdir/fprs"
python3 "$script_dir/openpgp_key.py" fprs "$key_file" > "$fprs_file" || exit 1

# One line per key: the fingerprint and its outcome (ok / mismatch /
# missing), so the step summary reports each key's actual result.
results_file="$workdir/results"
: > "$results_file"

url_base="${KEYSERVER_BASE_URL%/}/vks/v1/by-fingerprint"
status=0
for fpr in $(cat "$fprs_file"); do
    url="$url_base/$fpr"
    echo "Checking $fpr at $url"
    resolved=""
    attempt=1
    while :; do
        code=$(curl -sS -o "$workdir/response" -w '%{http_code}' \
            --max-time "$KEYSERVER_TIMEOUT" "$url" 2> "$workdir/curl.err") || code=000
        if [[ "$code" == "000" ]]; then
            echo "curl failed: $(tail -n 1 "$workdir/curl.err")" >&2
        fi
        if [[ "$code" == "200" ]]; then
            # A 200 is definitive: the block must actually carry the key we
            # asked for. A key server that answers a fingerprint lookup with
            # a different key will not fix itself on a retry.
            if python3 "$script_dir/openpgp_key.py" verify "$fpr" "$workdir/response"; then
                resolved=ok
            else
                echo "ERROR: $url answered 200 but its key block is not $fpr" >&2
            fi
            break
        fi
        echo "HTTP $code; key not resolvable" >&2
        if [[ "$attempt" -ge "$KEYSERVER_ATTEMPTS" ]]; then
            break
        fi
        echo "Retrying in ${KEYSERVER_RETRY_DELAY}s (attempt $attempt of $KEYSERVER_ATTEMPTS)" >&2
        sleep "$KEYSERVER_RETRY_DELAY"
        attempt=$((attempt + 1))
    done
    if [[ -n "$resolved" ]]; then
        echo "Resolved $fpr"
        printf '%s\t%s\n' "$fpr" ok >> "$results_file"
    else
        status=1
        if [[ "$code" == "200" ]]; then
            outcome=mismatch
        else
            outcome=missing
        fi
        printf '%s\t%s\n' "$fpr" "$outcome" >> "$results_file"
        cat >&2 <<EOF
ERROR: public key $fpr does not resolve at $url after $KEYSERVER_ATTEMPTS attempt(s).

The release signing key's public part must be published before the run can
proceed; Maven Central's sync validation fetches it from the key server
(its absence rejected v0.6.0's upload, #131).

To publish the public key:
  1. Upload the ASCII-armored public key at https://keys.openpgp.org/upload
     (export it locally with: gpg --armor --export $fpr)
  2. Wait for the pool to propagate (minutes to hours), then confirm:
       curl -s -o /dev/null -w '%{http_code}\n' $url
     expecting 200
  3. Re-dispatch the release run.
EOF
    fi
done

if [[ -n "${GITHUB_STEP_SUMMARY:-}" ]]; then
    {
        echo "### Key server"
        echo
        if [[ "$status" -eq 0 ]]; then
            echo "Every signing key in GPG_PRIVATE_KEY resolves at ${KEYSERVER_BASE_URL}:"
        else
            echo "**Not every signing key resolves at ${KEYSERVER_BASE_URL}; the run is failing before any build.** To publish the missing key: upload its ASCII-armored public part at https://keys.openpgp.org/upload, then re-dispatch the run."
        fi
        echo
        while IFS=$'\t' read -r fpr outcome; do
            case "$outcome" in
                ok)
                    echo "- ✅ \`$fpr\` resolves"
                    ;;
                mismatch)
                    echo "- ❌ \`$fpr\` — the key server answered 200 but its block is not this key"
                    ;;
                *)
                    echo "- ❌ \`$fpr\` — not resolvable after ${KEYSERVER_ATTEMPTS} attempt(s)"
                    ;;
            esac
        done < "$results_file"
    } >> "$GITHUB_STEP_SUMMARY"
fi

if [[ "$status" -ne 0 ]]; then
    echo "Key server check failed: not every signing key resolves at ${KEYSERVER_BASE_URL}" >&2
    exit 1
fi

echo "Every signing key in GPG_PRIVATE_KEY resolves at ${KEYSERVER_BASE_URL}"
