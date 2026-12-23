"""Sign the exact release archives with a dedicated Ed25519 update key."""
import hashlib
import json
import os
from pathlib import Path
import re
import subprocess
import tempfile
import tomllib

root = Path(__file__).resolve().parent.parent
version = tomllib.loads((root / "Cargo.toml").read_text())["package"]["version"]
if os.environ["GITHUB_REF_NAME"] != "v" + version:
    raise ValueError("Tag must match the Cargo version")
if not re.fullmatch(r"\d+\.\d+\.\d+(-[a-zA-Z0-9.-]+)?", version):
    raise ValueError("Unexpected version format")
names = ("linux-x86_64.tar.gz", "macos-arm64.zip", "macos-x86_64.zip", "windows-x86_64.zip")
packages = {}
for name in names:
    file = root / "dist" / ("nodrelio-" + name)
    size = file.stat().st_size
    if not 0 < size <= 128 * 1024 * 1024 or file.is_symlink():
        raise ValueError("Invalid update archive")
    with file.open("rb") as data:
        digest = hashlib.file_digest(data, "sha256").hexdigest()
    packages[file.name] = {"size": size, "sha256": digest}

payload = json.dumps({"app": "NodRelio", "version": version, "packages": packages},
                     separators=(",", ":"), sort_keys=True)
with tempfile.TemporaryDirectory() as tmp:
    key = Path(tmp) / "key.pem"
    data = Path(tmp) / "data"
    key.write_text(os.environ.pop("NODRELIO_UPDATE_SIGNING_KEY"))
    data.write_bytes(payload.encode())
    public = subprocess.check_output(["openssl", "pkey", "-in", key, "-pubout", "-outform", "DER"])
    expected = (root / "update-key.hex").read_text().strip()
    if public.hex() != "302a300506032b6570032100" + expected:
        raise ValueError("Signing key does not match the expected Ed25519 public key")
    signature = subprocess.check_output(["openssl", "pkeyutl", "-sign", "-rawin", "-inkey", key, "-in", data])
(root / "dist/updates.json").write_text(json.dumps({"payload":payload, "signature":signature.hex()}))
