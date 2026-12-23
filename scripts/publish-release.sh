#!/usr/bin/env bash
# Attach the verified packages to the draft for this tag, compare digests and publish it.
set -euo pipefail
base="repos/$GITHUB_REPOSITORY/releases"
id=$(gh api "$base" | jq -er --arg tag "$GITHUB_REF_NAME" --arg sha "$GITHUB_SHA" '
  [.[] | select(.draft and .tag_name == $tag and .target_commitish == $sha)]
  | if length == 1 then .[0].id else error("Create one draft for the tagged commit, then rerun this job") end')
gh release upload "$GITHUB_REF_NAME" --repo "$GITHUB_REPOSITORY" --clobber \
  dist/nodrelio-macos-{arm64,x86_64}.zip dist/nodrelio-windows-x86_64.zip \
  dist/nodrelio-linux-x86_64.tar.gz dist/SHA256SUMS dist/updates.json
gh api "$base/$id" >"$RUNNER_TEMP/nodrelio-draft.json"
python3 - "$RUNNER_TEMP/nodrelio-draft.json" <<'PY'
import hashlib, json, pathlib, sys
assets = json.loads(pathlib.Path(sys.argv[1]).read_text())["assets"]
expected = {p.name: "sha256:" + hashlib.sha256(p.read_bytes()).hexdigest() for p in pathlib.Path("dist").iterdir() if p.is_file()}
if len(expected) != 6 or {a["name"]:a["digest"] for a in assets} != expected:
    raise SystemExit("Release assets do not match the verified files")
PY
gh api -X PATCH "$base/$id" -F draft=false --jq .html_url
