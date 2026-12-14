#!/usr/bin/env bash
set -euo pipefail

# Usage: scripts/check-macos-sample-flow.sh
#
# Builds the macOS sample (samples/macos) and runs its --run-flow self-test
# against the local mock provider: the success flow (the simulated browser
# opener fetches the authorization URL and follows the provider's redirect to
# the loopback callback) and the cancellation flow (the opener opens nothing
# and the run cancels). Passes when the self-test exits 0 and the provider
# result records one completed flow. The check is headless: no browser is
# opened (samples/macos/README.md, "CI verification").

repo_root=$(cd -- "$(dirname -- "$0")/.." && pwd)
cd "$repo_root"

work="$repo_root/target/samples/macos-flow-check"
provider_log="$work/provider.log"
provider_result="$work/provider-result.json"
provider_url_file="$work/provider-url.txt"
provider_pid=""

cleanup() {
    if [[ -n "$provider_pid" ]]; then
        kill "$provider_pid" >/dev/null 2>&1 || true
        wait "$provider_pid" 2>/dev/null || true
    fi
}
trap cleanup EXIT

echo "--- build the sample ---"
swift build --package-path samples/macos
binary="$repo_root/samples/macos/.build/debug/NativeOidcSample"
if [[ ! -x "$binary" ]]; then
    echo "sample binary not found: $binary" >&2
    exit 1
fi

echo "--- start the mock provider ---"
rm -rf "$work"
mkdir -p "$work"
python3 scripts/real_browser_mock_provider.py \
    --result-file "$provider_result" --timeout 120 \
    > "$provider_url_file" 2> "$provider_log" &
provider_pid=$!
for ((attempt = 0; attempt < 100; attempt++)); do
    if [[ -s "$provider_url_file" ]]; then
        break
    fi
    if ! kill -0 "$provider_pid" 2>/dev/null; then
        cat "$provider_log" >&2
        echo "mock provider exited before becoming ready" >&2
        exit 1
    fi
    sleep 0.1
done
if [[ ! -s "$provider_url_file" ]]; then
    cat "$provider_log" >&2
    echo "mock provider did not start" >&2
    exit 1
fi
base_url=$(<"$provider_url_file")
echo "mock provider: $base_url"

echo "--- run the sample self-test ---"
# The client ID is the provider's fixed one (real_browser_mock_provider.py);
# the sample's own default is only for interactive use.
if ! "$binary" --run-flow --mock-base-url "$base_url" --client-id real-browser-check; then
    echo "--- provider log ---" >&2
    cat "$provider_log" >&2
    exit 1
fi

echo "--- wait for the provider ---"
# The provider exits 0 right after it served the token request.
provider_status=0
wait "$provider_pid" || provider_status=$?
provider_pid=""
if ((provider_status != 0)); then
    echo "mock provider exited with status $provider_status" >&2
    cat "$provider_log" >&2
    cat "$provider_result" >&2 || true
    exit 1
fi

echo "--- check the provider result ---"
python3 - "$provider_result" <<'EOF'
import json
import sys
from urllib.parse import urlsplit

with open(sys.argv[1], encoding="utf-8") as handle:
    result = json.load(handle)

errors = []
if not result.get("final"):
    errors.append("the result is not final")
if not result.get("completed"):
    errors.append("the flow did not complete")
if result.get("errors"):
    errors.append(f"provider errors: {result['errors']}")
redirect = result.get("redirect_uri") or ""
parts = urlsplit(redirect)
if not (
    parts.scheme == "http"
    and parts.hostname == "127.0.0.1"
    and parts.port is not None
    and parts.path == "/oauth/callback"
):
    errors.append(f"redirect_uri is not a loopback callback: {redirect!r}")

if errors:
    for error in errors:
        print(error, file=sys.stderr)
    sys.exit(1)
print(f"provider result: completed, redirect_uri {redirect}")
EOF

echo "macOS sample authorization flow passed"
