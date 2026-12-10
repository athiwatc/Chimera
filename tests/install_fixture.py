"""Run the documented Unix install and upgrade against local release assets."""
import hashlib
import json
import os
from pathlib import Path
import platform
import shutil
import subprocess
import sys
import tempfile

binary = Path(sys.argv[1])
platform_name = {"Linux": "Linux-X64", "Darwin": "macOS-ARM64"}[platform.system()]
archive = "chimera-" + platform_name + ".tar.gz"
with tempfile.TemporaryDirectory() as tmp:
    root = Path(tmp).resolve()
    assets = root / "assets"
    assets.mkdir()
    dist = root / "contents"
    dist.mkdir()
    shutil.copy2(binary, dist / "chimera")
    shutil.copy2("README.md", dist)
    subprocess.run(["tar", "-czf", assets/archive, "-C", dist, "."], check=True)
    checksum = hashlib.sha256((assets/archive).read_bytes()).hexdigest()
    checksum_file = assets/(archive+".sha256")
    checksum_file.write_text(f"{checksum}  {archive}\n")
    commands = root/"commands"
    commands.mkdir()
    # Replace the download transport only. Exercise the guide verbatim.
    curl = commands/"curl"
    curl.write_text('#!/bin/sh\nwhile [ "$#" -gt 0 ]; do case "$1" in https://*) name=${1##*/};; -o) cp "$FIXTURE_ASSETS/$name" "$2"; exit;; esac; shift; done\nexit 1\n')
    curl.chmod(0o700)
    env = dict(os.environ, HOME=str(root), FIXTURE_ASSETS=str(assets),
               PATH=str(commands)+os.pathsep+os.environ["PATH"])
    guide = Path("docs/releases.md").read_text().split("```bash\n")[1].split("```")[0]
    def install(version, success):
        result = subprocess.run(["bash", "-c", guide.replace("VERSION=v0.1.0", "VERSION="+version)],
                                cwd=root, env=env, capture_output=True)
        assert (result.returncode == 0) == success, result.stderr
    install("v0.1.0", True)
    live = root/".local/bin/chimera"
    project = root/"checkout"
    project.mkdir()
    subprocess.run([live,"register","--agent","opencode","--project",project],env=env,check=True)
    registration = project/"opencode.json"
    original = registration.read_bytes()
    command = json.loads(original)["mcp"]["servers"]["chimera"]["command"][0]
    assert Path(command) == live
    install("v0.1.0",False)
    install("v0.1.1",True)
    checksum_file.write_text(f"{'0'*64}  {archive}\n")
    install("v0.1.2",False)
    assert registration.read_bytes()==original and Path(command).is_file()
