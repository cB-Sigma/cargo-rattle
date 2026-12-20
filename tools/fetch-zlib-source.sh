#!/bin/sh
# Fetches the sources of upstream's verified zlib into a folder, for examples/zlib-demo.
# Only that example and the ported code it links to are checked out, at the commit that the pinned toolchain was built from.
#
#   sh tools/fetch-zlib-source.sh FOLDER && export RATTLE_SRC=FOLDER
set -eu

commit=3237c1496bb7566637d2bacf51c67d8c984d4e56
folder=${1:?usage: fetch-zlib-source.sh FOLDER}

if [ "$(git -C "$folder" rev-parse HEAD 2> /dev/null)" = "$commit" ]; then
  echo "upstream's zlib sources are already in $folder"
  exit 0
fi
mkdir -p "$folder"
git -C "$folder" init -q
git -C "$folder" remote add origin https://github.com/anthropics/rattle
git -C "$folder" sparse-checkout set rattle/examples/zlib rattle/third_party
git -C "$folder" fetch -q --depth 1 --filter=blob:none origin "$commit"
git -C "$folder" checkout -q FETCH_HEAD
echo "upstream's zlib sources are in $folder"
