#!/usr/bin/env bash
# Print one version's section of CHANGELOG.md, the text of its release.
set -euo pipefail

version=${1:-}
# a release candidate and a smoke build describe the version they lead to.
version=${version%%-*}
[[ "$version" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]] || {
    echo "usage: notes.sh VERSION" >&2
    exit 2
}
changelog="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)/CHANGELOG.md"

notes="$(awk -v heading="## $version" '
    /^## / { inside = ($0 == heading); next }
    inside
' "$changelog")"
[[ -n "${notes//[[:space:]]/}" ]] || {
    echo "CHANGELOG.md has no section for $version" >&2
    exit 1
}
# the command substitution took the trailing blank lines, this the leading.
printf '%s\n' "$notes" | sed '/./,$!d'
