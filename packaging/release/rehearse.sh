#!/usr/bin/env bash
# Lay out a pretend release and serve it on this computer only, to try an
# update end to end without publishing one. A build with `--features demo`
# asks it when WOOFER_UPDATE_PORT is set; release builds never do.
#
#   rehearse.sh VERSION PORT FILE...
#
# FILE is any release file built for VERSION, named as the workflow names it.
set -euo pipefail

(($# >= 3)) || {
    echo "usage: rehearse.sh VERSION PORT FILE..." >&2
    exit 2
}
version=$1
port=$2
shift 2
here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"

root="$(mktemp -d "${TMPDIR:-/tmp}/woofer-rehearsal.XXXXXXXX")"
trap 'rm -rf "$root"' EXIT
mkdir "$root/v$version"
cp "$@" "$root/v$version/"
bash "$here/checksums.sh" "$root/v$version" >/dev/null

python="$(command -v python3 || command -v python)"
"$python" - "$root" "$version" <<'PY'
import json, pathlib, sys

root, version = pathlib.Path(sys.argv[1]), sys.argv[2]
files = sorted((root / f"v{version}").iterdir())
listing = {
    "tag_name": f"v{version}",
    "body": "### Rehearsal\n\n- This release exists only on this computer.",
    "assets": [
        {"name": file.name, "size": file.stat().st_size, "state": "uploaded"}
        for file in files
    ],
}
(root / "latest.json").write_text(json.dumps(listing))
PY
echo "serving Woofer $version on 127.0.0.1:$port; stop it with Ctrl+C"
"$python" -m http.server "$port" --bind 127.0.0.1 --directory "$root"
