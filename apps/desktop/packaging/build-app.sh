#!/usr/bin/env bash
# Builds Wavesync and assembles a signed Wavesync.app for this Mac.
set -euo pipefail

usage() {
  cat <<'USAGE'
Usage: build-app.sh [--skip-build] [--debug-binary PATH] [--out DIRECTORY]

  --skip-build         package the existing target/release/desktop-gpui
  --debug-binary PATH  package PATH instead, without building
  --out DIRECTORY      where to put Wavesync.app (default: apps/desktop/target)

Signs with $APPLE_SIGNING_IDENTITY, or ad-hoc when it is unset.
$APP_VERSION sets the version; the default is the one in Cargo.toml.
USAGE
}

packaging="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
desktop="$(dirname "$packaging")"
binary="$desktop/target/release/desktop-gpui"
out="$desktop/target"
build=1
stand_in=0

while (($#)); do
  case "$1" in
    --skip-build) build=0 ;;
    --debug-binary)
      binary="${2:?--debug-binary needs a path}"
      build=0
      stand_in=1
      shift
      ;;
    --out)
      out="${2:?--out needs a directory}"
      shift
      ;;
    -h | --help)
      usage
      exit 0
      ;;
    *)
      usage >&2
      exit 2
      ;;
  esac
  shift
done

python3 -c 'import sys; sys.exit(sys.version_info < (3, 10))' || {
  echo "bundle.py needs python3 3.10 or newer on PATH" >&2
  exit 1
}

if ((build)); then
  (cd "$desktop" && WAVESYNC_CHANNEL=stable cargo build --locked --release --target-dir "$desktop/target")
fi
[[ -f "$binary" ]] || {
  echo "No executable at $binary" >&2
  exit 1
}

mkdir -p "$out"
app="$(cd "$out" && pwd)/Wavesync.app"

PYTHONPATH="$packaging" python3 -B - "$binary" "$app" "$stand_in" <<'PY'
import os
import platform
import plistlib
import shutil
import sys
import tomllib
from pathlib import Path

import bundle

binary, app, stand_in = Path(sys.argv[1]), Path(sys.argv[2]), sys.argv[3] == "1"
arch = "aarch64" if platform.machine() == "arm64" else "x86_64"
config = bundle.load_config("stable", f"{arch}-apple-darwin")
macos = config["bundle"]["macOS"]
cargo = tomllib.loads((bundle.PACKAGING.parent / "Cargo.toml").read_text())
version = os.environ.get("APP_VERSION") or cargo["package"]["version"]

contents = app / "Contents"
resources = contents / "Resources"
if app.exists():
    shutil.rmtree(app)
resources.mkdir(parents=True)

bundle.copy_executable(binary, contents / "MacOS" / config["mainBinaryName"])
for source in macos["frameworks"]:
    source = bundle.PACKAGING / source
    bundle.copy_entry(source, contents / "Frameworks" / source.name)
for source, destination in config["bundle"]["resources"].items():
    bundle.copy_entry(bundle.PACKAGING / source, resources / destination)
for destination, name in macos["files"].items():
    source = bundle.resolve_macos_file(name, binary)
    if source is None:
        message = f"{name} not found; the Rust build creates it"
        if not stand_in:
            sys.exit(message)
        print(f"warning: {message}. Local speech models won't run.", file=sys.stderr)
        continue
    bundle.copy_entry(source, contents / destination)
bundle.copy_entry(bundle.REPO / "LICENSE", resources / "LICENSE.txt")

(contents / "PkgInfo").write_bytes(b"APPL????")
info = bundle.build_macos_info_plist(config, version)
(contents / "Info.plist").write_bytes(plistlib.dumps(info))
PY

# No hardened runtime: only notarization needs it, and without a Team ID its library validation
# stops the app from loading its own cloudsync.dylib.
identity="${APPLE_SIGNING_IDENTITY:--}"
if [[ "$identity" == "-" ]]; then
  echo "warning: signing ad-hoc because APPLE_SIGNING_IDENTITY is unset; macOS will ask for permissions again after each rebuild" >&2
fi
for library in "$app"/Contents/Frameworks/*.dylib; do
  codesign --force --sign "$identity" "$library"
done
codesign --force --sign "$identity" --entitlements "$packaging/Entitlements.plist" "$app"

plutil -lint "$app/Contents/Info.plist"
codesign --verify --deep --strict --verbose=2 "$app"
echo "Built $app"
