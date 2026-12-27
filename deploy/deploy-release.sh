#!/usr/bin/env bash
set -euo pipefail

tag="${1:?release tag is required}"
archive_url="${2:?archive URL is required}"
checksum_url="${3:?checksum URL is required}"
archive="cybion-linux-x86_64.tar.gz"
version="${tag#v}"
data_dir="/root/.cybion"
installed_binary="$data_dir/bin/cybion"
release_dir="$data_dir/releases/$tag"
backup_dir="$data_dir/backups/cybion.before-${tag}-$(date -u +%Y%m%dT%H%M%SZ)"
backup_keep=3
release_keep=10
temporary_dir="$(mktemp -d)"
previous_binary="$backup_dir/cybion"

cleanup() {
  rm -rf "$temporary_dir"
}
trap cleanup EXIT

rollback() {
  if [ -f "$previous_binary" ]; then
    install -m 0755 "$previous_binary" "$installed_binary"
    systemctl restart cybion.service || true
  fi
}

curl --fail --location --retry 5 --retry-all-errors \
  --output "$temporary_dir/$archive" \
  "$archive_url"
curl --fail --location --retry 5 --retry-all-errors \
  --output "$temporary_dir/$archive.sha256" \
  "$checksum_url"

cd "$temporary_dir"
sha256sum --check "$archive.sha256"
mkdir package
tar -xzf "$archive" -C package
new_binary="$(find package -type f -name cybion -perm -u+x -print -quit)"
test -n "$new_binary"

install -d -m 0755 "$data_dir/bin" "$data_dir/releases" "$backup_dir" "$release_dir"
if [ -f "$installed_binary" ]; then
  install -m 0755 "$installed_binary" "$previous_binary"
fi
# Retention: free older snapshots before writing a fresh backup so a deploy
# never spikes disk usage past `backup_keep` copies of the user databases.
# `$backup_dir` was already created above, so it occupies slot 1 in `ls -1dt`.
if [ "$backup_keep" -gt 0 ]; then
  ls -1dt "$data_dir"/backups/cybion.before-*/ 2>/dev/null |
    tail -n "+$((backup_keep + 1))" |
    while IFS= read -r old_backup; do
      rm -rf "$old_backup"
    done
fi
# Keep consistent, private SQLite snapshots before a schema upgrade.
# Binary rollback deliberately does not restore these snapshots or discard newer history.
python3 - "$data_dir" "$backup_dir/databases" <<'PYBACKUP'
import os
from pathlib import Path
import sqlite3
import sys
root, backup = map(Path, sys.argv[1:])
backup.mkdir(parents=True, exist_ok=True, mode=0o700)
for source in sorted([*root.glob("*.sqlite3"), *root.joinpath("users").glob("*.sqlite3")]):
    target = backup / source.relative_to(root)
    target.parent.mkdir(parents=True, exist_ok=True, mode=0o700)
    with sqlite3.connect(f"file:{source}?mode=ro", uri=True, timeout=30) as src, sqlite3.connect(target) as dst:
        src.backup(dst)
    os.chmod(target, 0o600)
PYBACKUP
install -m 0755 "$new_binary" "$release_dir/cybion"
install -m 0755 "$release_dir/cybion" "$installed_binary"
ls -1dt "$data_dir"/releases/v*/ 2>/dev/null |
  tail -n "+$((release_keep + 1))" |
  while IFS= read -r old_release; do
    rm -rf "$old_release"
  done

if ! systemctl restart cybion.service; then
  rollback
  exit 1
fi

# Startup may migrate every user database (schema upgrades build indexes on
# large tables), so the health window must tolerate a slow first boot.
healthy=0
for _ in $(seq 1 600); do
  if config="$(curl --fail --silent --max-time 3 http://127.0.0.1:1858/api/config 2>/dev/null)" \
    && CONFIG="$config" EXPECTED_VERSION="$version" python3 -c '
import json
import os

config = json.loads(os.environ["CONFIG"])
if config.get("version") != os.environ["EXPECTED_VERSION"]:
    raise SystemExit(1)
' \
    && curl --fail --silent --max-time 3 http://127.0.0.1:1858/health >/dev/null; then
    healthy=1
    break
  fi
  sleep 2
done

if [ "$healthy" -ne 1 ]; then
  rollback
  systemctl --no-pager --full status cybion.service || true
  exit 1
fi

printf 'deployed=%s\n' "$version"
cat "$data_dir/run/started.json"
