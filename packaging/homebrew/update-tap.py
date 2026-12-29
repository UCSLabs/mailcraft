#!/usr/bin/env python3
"""Render MailCraft's Homebrew tap recipes for one release.

Reads a SHA256SUMS.txt (the file the release workflow publishes beside the
artifacts) and its SHA256SUMS.txt.sig (the release's ed25519 signature over it,
by one of the keys the native updater carries), verifies the signature, pulls
the digests of the macOS disk image and of the CLI zip out of the signed list,
renders Casks/mailcraft.rb and Formula/mailcraft-cli.rb from the templates in
this folder, and writes them into the tap at the repository root. The native
updater believes a release only by its signature (docs/releasing.md); the tap
believes it the same way, so a substituted release file cannot reach users
through the tap with a matching (unsigned) checksum.

Idempotent: running it twice for the same version leaves the files unchanged the
second time. The release workflow runs it and then checks `git diff --quiet` on
the two recipes, committing only when a recipe actually changed, so a re-run or
a re-publish never makes an empty commit.

A version older than what the recipes already hold is refused (the tap points
at the newest release; an older one would strand installs behind it); pass
--allow-downgrade to render one anyway. The release's signature is verified
either way; the flag only waives the version comparison.

The placeholders are double braces ({{version}}, {{dmg_sha256}}, {{cli_sha256}})
so they never collide with the single-brace #{...} Ruby interpolation the
recipes themselves use.

Usage:
  python3 packaging/homebrew/update-tap.py --version 0.19.0 \\
      --checksums SHA256SUMS.txt --signature SHA256SUMS.txt.sig
"""
import argparse
import base64
import pathlib
import re
import subprocess
import sys
import tempfile

HERE = pathlib.Path(__file__).resolve().parent
ROOT = HERE.parents[1]

# (template, destination, {placeholder: value})
RECIPE_JOBS = [
    ("mailcraft.cask.template", ROOT / "Casks/mailcraft.rb", ("dmg_sha256",)),
    ("mailcraft-cli.formula.template", ROOT / "Formula/mailcraft-cli.rb", ("cli_sha256",)),
]

# The same two public keys the app and CLI carry (RELEASE_KEYS in crates/net/src/update.rs): a
# rendered recipe may point at a release signed by either, as the native updater accepts both.
RELEASE_KEYS = [
    "Mu5RF5oJpFhDGfa5wpgznC39tDC8vbUbyNkiAMdluPQ=",
    "XV6WRgW06/mGhZCHhFVKMIEZDmLevQduZPLSj/UW5zI=",
]

MAX_SUMS_BYTES = 1_048_576
MAX_SIG_BYTES = 1024

# The two public keys above, as raw 32 bytes; OpenSSL verifies ed25519 from a SubjectPublicKeyInfo
# DER, whose ed25519 prefix is this 12 bytes followed by the 32-byte key.
SPKI_PREFIX = bytes.fromhex("302a300506032b6570032100")
RELEASE_KEY_BYTES = [base64.b64decode(key) for key in RELEASE_KEYS]


def parse_sums(path: pathlib.Path) -> dict[str, str]:
    """A SHA256SUMS.txt: '<sha256>  <name>' per line (the format sha256sum writes)."""
    text = path.read_bytes()
    if len(text) > MAX_SUMS_BYTES:
        sys.exit(f"error: SHA256SUMS.txt is larger than {MAX_SUMS_BYTES} bytes")
    sums: dict[str, str] = {}
    for line in text.decode("utf-8", "replace").splitlines():
        parts = line.split()
        if len(parts) >= 2:
            sums[parts[1].lstrip("*")] = parts[0].lower()
    return sums


def read_signature(path: pathlib.Path) -> bytes:
    """SHA256SUMS.txt.sig: the 64-byte ed25519 signature, base64 on one line."""
    text = path.read_bytes()
    if len(text) > MAX_SIG_BYTES:
        sys.exit(f"error: SHA256SUMS.txt.sig is larger than {MAX_SIG_BYTES} bytes")
    try:
        decoded = base64.b64decode(text.decode("ascii", "strict").strip().encode("ascii"), validate=True)
    except Exception:
        sys.exit("error: SHA256SUMS.txt.sig isn't base64 text")
    if len(decoded) != 64:
        sys.exit("error: SHA256SUMS.txt.sig isn't a 64-byte signature")
    return decoded


def openssl_supports_rawin() -> bool:
    """Whether the machine's openssl can verify raw signatures (`pkeyutl -rawin`, OpenSSL 3+).

    macOS ships LibreSSL, which has no `-rawin`; the probe keeps the tap path working there by
    falling back to the `cryptography` package below.
    """
    try:
        result = subprocess.run(["openssl", "pkeyutl", "-help"], capture_output=True, text=True)
    except (OSError, subprocess.SubprocessError):
        return False
    return "-rawin" in (result.stdout + result.stderr)


def openssl_verify(sums_bytes: bytes, signature: bytes, key: bytes) -> bool:
    """One ed25519 verification with the machine's OpenSSL 3; False when it fails or can't run."""
    with tempfile.TemporaryDirectory() as tmp:
        sums_path = pathlib.Path(tmp) / "SHA256SUMS.txt"
        sig_path = pathlib.Path(tmp) / "signature.bin"
        key_path = pathlib.Path(tmp) / "key.der"
        sums_path.write_bytes(sums_bytes)
        sig_path.write_bytes(signature)
        key_path.write_bytes(SPKI_PREFIX + key)
        try:
            result = subprocess.run(
                ["openssl", "pkeyutl", "-verify", "-rawin",
                 "-in", str(sums_path), "-pubin", "-inkey", str(key_path),
                 "-sigfile", str(sig_path)],
                capture_output=True,
            )
        except (OSError, subprocess.SubprocessError):
            return False
        return result.returncode == 0


def verify_signature(sums_bytes: bytes, signature: bytes) -> None:
    """Refuse the render unless the signature verifies by one of the two release keys.

    Verified with OpenSSL 3's ed25519 (`pkeyutl -verify -rawin`), the same tool the release
    workflow signs with (packaging/sign-sums.sh); every GitHub runner carries it. A machine
    whose openssl is older (macOS ships LibreSSL, which has no `-rawin`) falls back to the
    `cryptography` package, so the manual recovery path works on a stock Mac too.
    """
    if openssl_supports_rawin():
        for raw in RELEASE_KEY_BYTES:
            if openssl_verify(sums_bytes, signature, raw):
                return
        sys.exit("error: SHA256SUMS.txt is not signed by MailCraft's release key")
    try:
        from cryptography.exceptions import InvalidSignature
        from cryptography.hazmat.primitives.asymmetric.ed25519 import Ed25519PublicKey
    except ImportError:
        sys.exit("error: verifying the release signature needs OpenSSL 3 (`pkeyutl -rawin`) or the"
                 " 'cryptography' package; install one of them and run again")
    for raw in RELEASE_KEY_BYTES:
        try:
            Ed25519PublicKey.from_public_bytes(raw).verify(signature, sums_bytes)
        except InvalidSignature:
            continue
        return
    sys.exit("error: SHA256SUMS.txt is not signed by MailCraft's release key")


def check_version(version: str) -> None:
    """A plain MAJOR.MINOR.PATCH, with an optional leading v (what a release tag carries)."""
    if not re.fullmatch(r"v?\d+\.\d+\.\d+", version):
        sys.exit(f"error: version {version!r} is not MAJOR.MINOR.PATCH")


def current_tap_version() -> str | None:
    """The version the cask recipe on this branch holds, when one is there to compare."""
    path = ROOT / "Casks/mailcraft.rb"
    if not path.exists():
        return None
    match = re.search(r'^\s*version "([^"]+)"', path.read_text(), re.MULTILINE)
    return match.group(1) if match else None


def version_tuple(text: str) -> tuple[int, int, int]:
    parts = text.lstrip("v").split(".")
    return int(parts[0]), int(parts[1]), int(parts[2])


def main() -> None:
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    ap.add_argument("--version", required=True, help="release version, without the leading v (0.19.0, not v0.19.0)")
    ap.add_argument("--checksums", required=True, help="path to the release's SHA256SUMS.txt")
    ap.add_argument("--signature", required=True, help="path to the release's SHA256SUMS.txt.sig")
    ap.add_argument("--allow-downgrade", action="store_true",
                    help="render a version older than the recipes hold (the signature is verified either way)")
    args = ap.parse_args()

    version = args.version
    if version.startswith("v"):
        version = version[1:]
    check_version(version)

    current = current_tap_version()
    if current and version_tuple(version) < version_tuple(current) and not args.allow_downgrade:
        sys.exit(f"error: the tap already holds {current}; {version} would be a downgrade"
                 f" (pass --allow-downgrade to render it anyway)")

    sums = parse_sums(pathlib.Path(args.checksums))

    verify_signature(pathlib.Path(args.checksums).read_bytes(), read_signature(pathlib.Path(args.signature)))

    values = {
        "version": version,
        "dmg_sha256": digest_for(sums, f"mailcraft-{version}-macos-universal.dmg"),
        "cli_sha256": digest_for(sums, f"mailcraft-cli-{version}-macos-universal.zip"),
    }
    # Every token that lands in the quoted Ruby must be a value that cannot break out of the string
    # it sits in: a version is digits and dots, a digest is 64 lowercase hex. parse_sums and
    # check_version already enforce these; asserting here keeps the guarantee at the substitution
    # site, so a future template or source change can't slip an unvalidated token into a recipe.
    for key in ("version", "dmg_sha256", "cli_sha256"):
        token = values[key]
        pattern = r"\d+\.\d+\.\d+" if key == "version" else r"[0-9a-f]{64}"
        if not re.fullmatch(pattern, token):
            sys.exit(f"error: {key} {token!r} is not a valid token for the recipes")

    for template_name, destination, extra_keys in RECIPE_JOBS:
        text = (HERE / template_name).read_text()
        for key in ("version", *extra_keys):
            text = text.replace("{{" + key + "}}", values[key])
        if "{{" in text or "}}" in text:
            sys.exit(f"error: {template_name} still has a placeholder after rendering")
        destination.write_text(text)

    print(f"rendered Casks/mailcraft.rb and Formula/mailcraft-cli.rb for {version}")


def digest_for(sums: dict[str, str], name: str) -> str:
    if name not in sums:
        sys.exit(f"error: {name} is not listed in the checksums file")
    return sums[name]


if __name__ == "__main__":
    main()