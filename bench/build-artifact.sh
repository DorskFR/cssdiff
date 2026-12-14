#!/usr/bin/env bash
set -euo pipefail
target=$1
name=$2
dist=${DIST:-dist}
cargo build --release --locked --target "$target"
mkdir -p "$dist"
cp "${CARGO_TARGET_DIR:-target}/$target/release/cssdiff" "$dist/$name"
"$dist/$name" --version
case $target in
*-linux-gnu)
  glibc=$(objdump -T "$dist/$name" | grep -o 'GLIBC_[0-9.]*' | sed 's/GLIBC_//' | sort -uV | tail -1)
  echo "needs glibc $glibc"
  if [ -n "${GLIBC_MAX:-}" ] && [ "$(printf '%s\n%s\n' "$glibc" "$GLIBC_MAX" | sort -V | tail -1)" != "$GLIBC_MAX" ]; then
    echo "$name needs glibc $glibc, over $GLIBC_MAX" >&2
    exit 1
  fi
  ;;
*-linux-musl)
  if objdump -p "$dist/$name" | grep -q NEEDED; then
    echo "$name is not static" >&2
    exit 1
  fi
  ;;
esac
