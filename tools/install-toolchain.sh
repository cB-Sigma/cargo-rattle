#!/bin/sh
# Installs the Rattle toolchain that cargo-rattle is tested with into $RATTLE_HOME, or else ~/.rattle.
#
# The archive is rattleup's unofficial prebuilt compiler (https://github.com/mikamika06/rattleup), built from
# upstream commit 3237c1496. Each archive's SHA-256 is pinned here, so a replaced archive is refused.
# Needs x86-64 Linux with AVX2, curl, tar, and zstd or gzip.
set -eu

release=rattle-3237c1496
base=https://github.com/mikamika06/rattleup/releases/download/$release
if command -v zstd > /dev/null 2>&1; then
  file=rattle-x86_64-linux.tar.zst
  sha256=71fce15c5c67b74e81a5236d9e5d1a3018adb6ad7244cd82bafa6cd810b3d78f
  unpack() { zstd -dc "$1"; }
else
  file=rattle-x86_64-linux.tar.gz
  sha256=fd8940895869c128ae6f43b01366ef292168f139a247633582601b729179fcca
  unpack() { gzip -dc "$1"; }
fi
home=${RATTLE_HOME:-$HOME/.rattle}

# rattleup's own installer leaves the upstream commit there, and this script leaves the release's name.
commit=3237c1496bb7566637d2bacf51c67d8c984d4e56
if [ -x "$home/bin/rattle" ] && { [ "$(cat "$home/.cargo-rattle-release" 2> /dev/null)" = "$release" ] ||
  [ "$(cat "$home/UPSTREAM_COMMIT" 2> /dev/null)" = "$commit" ]; }; then
  echo "Rattle $release is already in $home"
  exit 0
fi
if [ -e "$home" ]; then
  echo "$home exists and isn't this release; move it away or set RATTLE_HOME" >&2
  exit 1
fi

parent=$(dirname "$home")
mkdir -p "$parent"
work=$(mktemp -d "$parent/.cargo-rattle.XXXXXX")
trap 'rm -r "$work"' EXIT

echo "Downloading $base/$file"
curl -fsSL --retry 3 -o "$work/$file" "$base/$file"
echo "$sha256  $work/$file" | sha256sum -c - > /dev/null
echo "sha256 $sha256 matches"

unpack "$work/$file" > "$work/archive.tar"
rm "$work/$file"
tar -xf "$work/archive.tar" -C "$work"
rm "$work/archive.tar"
echo "$release" > "$work/rattle-x86_64-linux/.cargo-rattle-release"
mv "$work/rattle-x86_64-linux" "$home"

"$home/bin/rattle" --help > /dev/null
echo "Rattle $release is in $home"
