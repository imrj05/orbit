#!/usr/bin/env python3
"""Generate and sign Orbit's Sparkle-style appcasts for the in-app updater.

Reads the release artifacts from a directory, signs each one, and writes one
`appcast-<os>-<arch>.xml` per platform/architecture that has a matching
artifact. The files are attached to the release as assets, where the app
fetches them through GitHub's `releases/latest/download/` alias.

The signature and format match what `crates/orbit-pi/src/updater.rs` verifies:
`sparkle:edSignature` is the base64 Ed25519 signature over the *artifact bytes*
(the same signing model Sparkle uses), not over the XML. When an ML-DSA key is
supplied, each enclosure also carries `orbit:mldsaSignature`: the base64
ML-DSA-65 signature over the same bytes. A build that trusts an ML-DSA key
requires that second signature, so sign releases with it once the matching
public key ships.

Usage:
    python3 scripts/appcast.py \
        --version 0.0.3 --tag v0.0.3 --repo imrj05/orbit-pi \
        --assets artifacts --out artifacts

Signing key:
    ORBIT_UPDATE_PRIVATE_KEY holds the base64 of an Ed25519 private key PEM.
    Generate one with `openssl genpkey -algorithm ed25519` (see
    `docs` in CONTRIBUTING.md → Releasing). Signing uses the `openssl` CLI, so
    no Python crypto dependency is needed.

    ORBIT_UPDATE_MLDSA_PRIVATE_KEY (or `--mldsa-key-file`) is the optional
    post-quantum key, base64 of an ML-DSA-65 PEM from
    `openssl genpkey -algorithm mldsa65`. Signing uses the same `openssl`
    invocation, which picks the algorithm from the key. It needs OpenSSL 3.5+
    and is skipped when unset, leaving the feed Ed25519-only.
"""

import argparse
import base64
import glob
import os
import re
import subprocess
import sys
import tempfile
from urllib.parse import quote
from xml.sax.saxutils import escape

# Feed name -> artifact globs, most specific first. macOS feeds prefer the
# arch-native archive and fall back to the universal one; Windows feeds only
# exist once an installer is built.
FEEDS = {
    "macos-aarch64": ["*-arm64.tar.gz", "*-universal.tar.gz"],
    "macos-x86_64": ["*-universal.tar.gz", "*-x86_64.tar.gz"],
    "linux-aarch64": ["orbit-pi-*-aarch64-unknown-linux-gnu.tar.gz"],
    "linux-x86_64": ["orbit-pi-*-x86_64-unknown-linux-gnu.tar.gz"],
    "windows-aarch64": ["Orbit-Pi-*-aarch64-Setup.exe"],
    "windows-x86_64": ["Orbit-Pi-*-x86_64-Setup.exe"],
}

RSS_HEADER = (
    '<?xml version="1.0" standalone="yes"?>\n'
    '<rss xmlns:sparkle="http://www.andymatuschak.org/xml-namespaces/sparkle" '
    'xmlns:orbit="https://orbit.dev/updater" '
    'version="2.0">\n'
    "  <channel>\n"
    "    <title>Orbit Pi</title>\n"
)
RSS_FOOTER = "  </channel>\n</rss>\n"

ITEM_RE = re.compile(r"<item>.*?</item>", re.DOTALL)
VERSION_RE = re.compile(r"<sparkle:shortVersionString>(.*?)</sparkle:shortVersionString>")
MAX_ITEMS = 20


def private_key_file(cli_path, env_name, label, flag):
    """Materialize a signing key, preferring an explicit path over the env."""
    if cli_path:
        return cli_path, None
    encoded = os.environ.get(env_name, "").strip()
    if not encoded:
        sys.exit(
            f"error: no {label} signing key. Set {env_name} (base64 of the PEM) "
            f"or pass {flag}."
        )
    handle = tempfile.NamedTemporaryFile("wb", suffix=".pem", delete=False)
    try:
        handle.write(base64.b64decode(encoded))
    except Exception as error:  # noqa: BLE001 - report and exit
        sys.exit(f"error: {env_name} is not base64: {error}")
    finally:
        handle.close()
    return handle.name, handle.name


def optional_key_file(cli_path, env_name, label, flag):
    """A key that may be absent: `None` keeps the feed on Ed25519 alone."""
    if cli_path or os.environ.get(env_name, "").strip():
        return private_key_file(cli_path, env_name, label, flag)
    return None, None


def sign(key_file, artifact):
    """Base64 signature over the artifact's exact bytes.

    `openssl pkeyutl` picks the algorithm from the key, so this signs Ed25519
    and ML-DSA releases alike.
    """
    with tempfile.TemporaryDirectory() as tmp:
        signature = os.path.join(tmp, "sig")
        try:
            subprocess.run(
                [
                    "openssl", "pkeyutl", "-sign", "-rawin",
                    "-inkey", key_file, "-in", artifact, "-out", signature,
                ],
                check=True,
                capture_output=True,
            )
        except FileNotFoundError:
            sys.exit("error: `openssl` is required to sign appcasts")
        except subprocess.CalledProcessError as error:
            sys.exit(error.stderr.decode().strip() or "error: openssl signing failed")
        with open(signature, "rb") as fh:
            return base64.b64encode(fh.read()).decode()


def pick_artifact(assets, globs):
    for pattern in globs:
        matches = sorted(glob.glob(os.path.join(assets, pattern)))
        if matches:
            return matches[0]
    return None


def item_xml(version, url, length, signature, notes=None, mldsa_signature=None):
    url = escape(url, {'"': "&quot;"})
    description = (
        f"      <description>{escape(notes)}</description>\n" if notes else ""
    )
    enclosure = (
        f'      <enclosure url="{url}" length="{length}" '
        f'type="application/octet-stream" sparkle:edSignature="{signature}"'
    )
    if mldsa_signature:
        enclosure += f' orbit:mldsaSignature="{mldsa_signature}"'
    return (
        "    <item>\n"
        f"      <title>{escape(version)}</title>\n"
        f"      <sparkle:shortVersionString>{escape(version)}</sparkle:shortVersionString>\n"
        f"{description}"
        f"{enclosure} />\n"
        "    </item>\n"
    )


def merge(existing_path, new_item, version):
    """Newest first, dropping any earlier entry for the same version."""
    previous = []
    if os.path.exists(existing_path):
        with open(existing_path, encoding="utf-8") as fh:
            for block in ITEM_RE.findall(fh.read()):
                match = VERSION_RE.search(block)
                if match and match.group(1) == version:
                    continue
                previous.append(block.rstrip("\n") + "\n")
    return new_item + "".join(previous[: MAX_ITEMS - 1])


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--version", required=True)
    parser.add_argument("--tag", required=True)
    parser.add_argument("--repo", required=True, help="owner/name")
    parser.add_argument("--assets", default="artifacts")
    parser.add_argument("--out", default="artifacts")
    parser.add_argument("--key-file", help="Ed25519 private key PEM")
    parser.add_argument(
        "--mldsa-key-file",
        help="ML-DSA-65 private key PEM; omit to leave the feed Ed25519-only",
    )
    parser.add_argument(
        "--notes-file",
        help="Release notes to embed as each item's <description> (the "
        "update modal renders them as the changelog)",
    )
    args = parser.parse_args()

    notes = None
    if args.notes_file and os.path.exists(args.notes_file):
        with open(args.notes_file, encoding="utf-8") as fh:
            notes = fh.read().strip() or None
        if notes is None:
            print(f"  note  {args.notes_file} is empty; appcasts ship without notes")

    key_file, cleanup = private_key_file(
        args.key_file, "ORBIT_UPDATE_PRIVATE_KEY", "Ed25519", "--key-file"
    )
    mldsa_key, mldsa_cleanup = optional_key_file(
        args.mldsa_key_file,
        "ORBIT_UPDATE_MLDSA_PRIVATE_KEY",
        "ML-DSA",
        "--mldsa-key-file",
    )
    os.makedirs(args.out, exist_ok=True)
    wrote = skipped = 0

    try:
        for feed, globs in FEEDS.items():
            artifact = pick_artifact(args.assets, globs)
            if artifact is None:
                print(f"  skip  {feed}: no artifact matching {globs}")
                skipped += 1
                continue
            length = os.path.getsize(artifact)
            name = os.path.basename(artifact)
            url = f"https://github.com/{args.repo}/releases/download/{args.tag}/{quote(name)}"
            signature = sign(key_file, artifact)
            mldsa_signature = sign(mldsa_key, artifact) if mldsa_key else None

            path = os.path.join(args.out, f"appcast-{feed}.xml")
            body = merge(
                path,
                item_xml(
                    args.version, url, length, signature, notes, mldsa_signature
                ),
                args.version,
            )
            with open(path, "w", encoding="utf-8") as fh:
                fh.write(RSS_HEADER + body + RSS_FOOTER)
            print(f"  wrote {path}  ({name}, {length} bytes)")
            wrote += 1
    finally:
        if cleanup:
            os.unlink(cleanup)
        if mldsa_cleanup:
            os.unlink(mldsa_cleanup)

    print(f"{wrote} appcast(s) written, {skipped} skipped")
    if wrote == 0:
        sys.exit("error: no artifacts matched any feed")


if __name__ == "__main__":
    main()
