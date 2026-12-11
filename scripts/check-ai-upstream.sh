#!/bin/bash
# Predict conflicts without modifying the current tree or moving any refs.
set -euo pipefail
base="${1:-enhanced}"
upstream="${2:-upstream/main}"
git rev-parse --verify "$base^{commit}"
git rev-parse --verify "$upstream^{commit}"
git log --oneline "$base..$upstream"
git merge-tree --write-tree "$base" "$upstream"
