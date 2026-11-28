#!/usr/bin/env python3
"""Released schemas are append-only so migration tests cannot rewrite history."""
import os
import subprocess

base = os.environ.get("SCHEMA_BASE_SHA") or "HEAD^"
if set(base) == {"0"}:
    base = "HEAD^"
changed = subprocess.check_output(
    ["git", "diff", "--name-only", "--diff-filter=DMRT", base, "HEAD", "--",
     "tests/fixtures/user-schema/*.sql"], text=True
).strip()
if changed:
    raise SystemExit("Released schema fixtures must not be modified or deleted; add a new version:\n" + changed)
print("Released schema fixtures are unchanged.")
