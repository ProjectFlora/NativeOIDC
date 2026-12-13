#!/usr/bin/env bash
# Checks that every action the workflows and the shared composite actions use
# is pinned to a full commit SHA (docs/ci-toolchains.md, "Action pinning").
#
# A tag such as @v7 can be moved upstream, so a tag pin runs whatever code
# the tag points to on the day of the run (#320). The policy covers every
# workflow under .github/workflows/ and every composite action under
# .github/actions/; dependency-audit.yml was the one workflow left on a tag
# pin (#336), and this check makes sure a tag pin cannot come back through a
# new workflow.
#
# What is checked: every `uses:` reference at YAML key position (an optional
# leading "- " is allowed, so both step forms match). A reference is allowed
# when it
#   * resolves in this repository: the self-repo forms "$/..." and "./...",
#     which run at the commit being executed, or
#   * names an action at a 40-character hex commit SHA, "owner/repo@<sha>",
#     with an optional trailing comment (the release it corresponds to).
# Anything else (a tag, a branch, a short SHA, a missing ref) fails the check.
# Comment lines are not scanned: a "uses:" inside prose is not a step. A
# YAML scalar may be quoted ("owner/repo@<sha>" or 'owner/repo@<sha>'); the
# quoted scalar is the whole reference and a comment may only follow the
# closing quote, so "owner/repo@<sha> # v1" inside the quotes is not a pin.
# Composite actions are scanned under both metadata filenames GitHub
# accepts, action.yml and action.yaml.
#
# The trailing version comment is not enforced: dtolnay/rust-toolchain is
# pinned without one (its versioned refs are toolchain names), so the check
# verifies the immutable part of the pin only. Dependabot keeps the SHA and
# its comment together (.github/dependabot.yml).
#
# Usage: check-action-pinning.sh [repo-root]
#   repo-root  defaults to the repository the script lives in.

set -euo pipefail

if [[ $# -gt 1 ]]; then
    echo "Usage: $0 [repo-root]" >&2
    exit 2
fi

script_dir="$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)"
repo_root="${1:-$(cd -- "$script_dir/.." && pwd)}"

workflows_dir="$repo_root/.github/workflows"
actions_dir="$repo_root/.github/actions"

# `uses:` at key position: leading whitespace, an optional "- " step dash,
# then "uses:" and a non-empty value.
uses_pattern='^[[:space:]]*(-[[:space:]]*)?uses:[[:space:]]*[^[:space:]].*$'
# A fully quoted value with an optional comment after the closing quote.
quoted_double_regex='^"([^"]*)"[[:space:]]*(#.*)?$'
quoted_single_regex="^'([^']*)'[[:space:]]*(#.*)?$"

files=0
references=0
status=0

while IFS= read -r file; do
    files=$((files + 1))
    while IFS=: read -r line_no content; do
        references=$((references + 1))
        value="${content#*uses:}"
        value="${value#"${value%%[![:space:]]*}"}"
        value="${value%"${value##*[![:space:]]}"}"
        value="${value%$'\r'}"
        # A quoted scalar is the whole reference; a comment may only follow
        # the closing quote. An unquoted reference ends at the first
        # whitespace, which starts the trailing comment (the release it
        # corresponds to).
        if [[ "$value" =~ $quoted_double_regex ]]; then
            ref="${BASH_REMATCH[1]}"
        elif [[ "$value" =~ $quoted_single_regex ]]; then
            ref="${BASH_REMATCH[1]}"
        else
            ref="${value%%[[:space:]]*}"
        fi
        case "$ref" in
            '$/'* | './'*)
                # Self-repo reference: resolves at the commit being executed.
                ;;
            *)
                if [[ ! "$ref" =~ ^[^@[:space:]]+@[0-9a-f]{40}$ ]]; then
                    echo "ERROR: $file:$line_no: \"$value\" is not pinned to a full commit SHA" >&2
                    status=1
                fi
                ;;
        esac
    done < <(grep -nE "$uses_pattern" "$file" || true)
done < <(
    {
        [[ -d "$workflows_dir" ]] && find "$workflows_dir" -maxdepth 1 -type f \( -name '*.yml' -o -name '*.yaml' \)
        [[ -d "$actions_dir" ]] && find "$actions_dir" -mindepth 2 -maxdepth 2 -type f \( -name 'action.yml' -o -name 'action.yaml' \)
    } | sort || true
)

if [[ "$status" -ne 0 ]]; then
    echo >&2
    echo "Every action must be pinned to a full commit SHA with its release in a trailing" >&2
    echo "comment (docs/ci-toolchains.md, \"Action pinning\"). Resolve a tag with, for" >&2
    echo "example: gh api repos/actions/checkout/commits/v7.0.1 --jq .sha" >&2
    exit 1
fi

echo "Action pinning: $references reference(s) in $files file(s) are pinned to a commit SHA or resolve in this repository"
