"""Select CI jobs from the files changed by a pull request or push."""
import json
import os
from pathlib import Path
import subprocess

LINUX = "linux-x86_64"
WINDOWS = "windows-x86_64"
MACS = {"macos-arm64", "macos-x86_64"}
RUNNERS = {
    LINUX: "ubuntu-24.04",
    WINDOWS: "windows-latest",
    "macos-arm64": "macos-15",
    "macos-x86_64": "macos-15-intel",
}
DESKTOP = set(RUNNERS)
ALL = DESKTOP | {"server", "website", "release_tools"}

# Check shared inputs in every component that consumes them.
SPECIAL = {
    "website/mark.svg": {"website", LINUX},
    "docs/home.png": {"website"},
    ".github/workflows/pages.yml": {"website"},
    "assets/NodRelio.desktop": {LINUX},
    "src/launcher.rs": {LINUX},
    "assets/NodRelio.ico": {WINDOWS},
    "assets/NodRelio.icns": MACS,
    "assets/NodRelio.entitlements": MACS,
    "scripts/verify-icons.py": DESKTOP | {"release_tools"},
    "scripts/icons.cjs": DESKTOP,
    "package.sh": DESKTOP | {"release_tools"},
    "update-key.hex": DESKTOP | {"release_tools"},
    "Cargo.toml": DESKTOP,
    "Cargo.lock": DESKTOP,
    "build.rs": DESKTOP,
    ".github/dependabot.yml": set(),
    ".gitignore": set(),
    "LICENSE": set(),
}


def scope(path):
    if path in SPECIAL:
        return SPECIAL[path]
    if path.startswith("docs/") or path.endswith(".md"):
        return set()
    if path.startswith("server/"):
        return {"server"}
    if path.startswith("website/"):
        return {"website"}
    if path.startswith(("src/", "assets/", "locales/")):
        return DESKTOP
    if path in {
        "scripts/apple-release.sh", "scripts/check-release-source.sh",
        "scripts/test-release-source.sh", "scripts/release-assets.sh",
        "scripts/verify-macs.sh", "scripts/sign-updates.py",
    }:
        return {"release_tools"}
    # CI changes, shared tooling and unknown paths require the full suite.
    return ALL


def select(event, ref, base):
    if event == "workflow_dispatch" or ref.startswith("refs/tags/") or not base or not base.strip("0"):
        return ALL
    # HEAD is the tested merge commit for a PR. Compare both ends of moves,
    # including deleted files, without API pagination or filename quoting.
    diff = subprocess.check_output(
        ["git", "diff", "--no-renames", "--name-only", "-z", base, "HEAD", "--"]
    )
    selected = set()
    for path in diff.split(b"\0"):
        if path:
            selected.update(scope(os.fsdecode(path)))
    return selected


def main():
    event = os.environ["GITHUB_EVENT_NAME"]
    ref = os.environ["GITHUB_REF"]
    selected = select(event, ref, os.environ.get("BASE_SHA"))
    matrix = [{"os": os_name, "platform": platform}
              for platform, os_name in RUNNERS.items() if platform in selected]
    # Pages already runs the website tests and build on pushes to main.
    pages = event == "push" and ref == "refs/heads/main"
    outputs = {
        "matrix": matrix,
        "desktop": bool(matrix),
        "server": "server" in selected,
        "website": "website" in selected and not pages,
        "release_tools": "release_tools" in selected,
    }
    with Path(os.environ["GITHUB_OUTPUT"]).open("a") as out:
        for name, value in outputs.items():
            print(f"{name}={json.dumps(value)}", file=out)
    summary = ", ".join(sorted(selected)) or "metadata only"
    if pages and "website" in selected:
        summary += " (website handled by Pages on site changes)"
    print("Selected checks:", summary)
    with Path(os.environ["GITHUB_STEP_SUMMARY"]).open("a") as out:
        print(f"**Selected checks**  {summary}", file=out)


if __name__ == "__main__":
    main()
