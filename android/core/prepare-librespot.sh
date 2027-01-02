#!/bin/sh
# Puts the librespot revision the desktop app pins, with the changes
# in the patches beside this, where Cargo.toml looks for it. Does nothing when it is there.
set -eu
cd "$(dirname "$0")"
rev=$(sed -n 's|^librespot-core = .*crmne/librespot", rev = "\([0-9a-f]*\)".*|\1|p' ../../Cargo.toml)
want="$rev $(cat librespot-*.patch | cksum)"
dir=vendor/librespot
[ "$(cat vendor/stamp 2>/dev/null)" = "$want" ] && exit 0
rm -rf vendor
mkdir -p "$dir"
git -C "$dir" init -q
git -C "$dir" fetch -q --depth 1 https://github.com/crmne/librespot "$rev"
git -C "$dir" checkout -q FETCH_HEAD
for patch in librespot-*.patch; do
    git -C "$dir" apply "../../$patch"
done
echo "$want" > vendor/stamp
