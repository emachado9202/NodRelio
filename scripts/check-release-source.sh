#!/usr/bin/env bash
# Fetch origin/main before calling this from a local checkout.
set -euo pipefail
commit=$(git rev-parse --verify 'HEAD^{commit}')
if [[ -n "${GITHUB_ACTIONS:-}" ]]; then
  [[ "$GITHUB_REF" == refs/tags/v* && "$commit" == "$GITHUB_SHA" ]] || {
    echo "Expected a version tag pointing at the checked-out commit." >&2
    exit 1
  }
fi

# A merged topic branch is reachable from main, but its intermediate commits
# may never have been tested as main. Only accept main's first-parent history.
if ! git rev-list --first-parent refs/remotes/origin/main | grep -Fx "$commit" >/dev/null; then
  echo "Release a commit from main after the pull request has merged." >&2
  exit 1
fi
if [[ -n "$(git status --porcelain)" ]]; then
  echo "Release builds require a clean checkout." >&2
  exit 1
fi
