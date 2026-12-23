#!/usr/bin/env bash
set -euo pipefail
check="$PWD/scripts/check-release-source.sh"
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
cd "$work"
git init -q -b main
git config user.name "Release test"
git config user.email "test@example.invalid"
git config commit.gpgsign false
git commit -qm base --allow-empty
base=$(git rev-parse HEAD)
git update-ref refs/remotes/origin/main "$base"
export GITHUB_ACTIONS=true GITHUB_REF=refs/tags/v1.0.0 GITHUB_SHA="$base"

reject() {
  if bash "$check" 2>/dev/null; then
    echo "Unexpectedly accepted $1" >&2
    exit 1
  fi
}

bash "$check"
GITHUB_REF=refs/heads/main reject "a branch event"
git switch -qc topic
git commit -qm topic --allow-empty
topic=$(git rev-parse HEAD)
GITHUB_SHA="$topic" reject "an unmerged commit"
git switch -q main
git merge -q --no-ff -m merge topic
git update-ref refs/remotes/origin/main HEAD
reject "a mismatched event SHA"
GITHUB_SHA=$(git rev-parse HEAD)
bash "$check"
git switch -q --detach "$topic"
GITHUB_SHA="$topic" reject "a merged side commit"
git switch -q --detach "$base"
GITHUB_SHA="$base" bash "$check"
touch untracked
GITHUB_SHA="$base" reject "a dirty checkout"
