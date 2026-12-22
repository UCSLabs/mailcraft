#!/usr/bin/env python3
"""Render MailCraft's Homebrew tap recipes for one release.

Reads a SHA256SUMS.txt (the file the release workflow publishes beside the
artifacts), pulls the digests of the macOS disk image and of the CLI zip out of
it, renders Casks/mailcraft.rb and Formula/mailcraft-cli.rb from the templates
in this folder, and writes them into the tap at the repository root.

Idempotent: running it twice for the same version leaves the files unchanged the
second time. The release workflow runs it and then checks `git diff --quiet` on
the two recipes, committing only when a recipe actually changed, so a re-run or
a re-publish never makes an empty commit.

The placeholders are double braces ({{version}}, {{dmg_sha256}}, {{cli_sha256}})
so they never collide with the single-brace #{...} Ruby interpolation the
recipes themselves use.

Usage:
  packaging/homebrew/update-tap.py --version 0.19.0 --checksums SHA256SUMS.txt
"""
import argparse
import pathlib
import sys

HERE = pathlib.Path(__file__).resolve().parent
ROOT = HERE.parents[1]

# (template, destination, {placeholder: value})
RECIPE_JOBS = [
    ("mailcraft.cask.template", ROOT / "Casks/mailcraft.rb", ("dmg_sha256",)),
    ("mailcraft-cli.formula.template", ROOT / "Formula/mailcraft-cli.rb", ("cli_sha256",)),
]


def digest_for(sums: dict[str, str], name: str) -> str:
    if name not in sums:
        sys.exit(f"error: {name} is not listed in the checksums file")
    return sums[name]


def parse_sums(path: pathlib.Path) -> dict[str, str]:
    """A SHA256SUMS.txt: '<sha256>  <name>' per line (the format sha256sum writes)."""
    sums: dict[str, str] = {}
    for line in path.read_text().splitlines():
        parts = line.split()
        if len(parts) >= 2:
            sums[parts[1].lstrip("*")] = parts[0]
    return sums


def main() -> None:
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    ap.add_argument("--version", required=True, help="release version, without the leading v (0.19.0, not v0.19.0)")
    ap.add_argument("--checksums", required=True, help="path to the release's SHA256SUMS.txt")
    args = ap.parse_args()

    version = args.version
    if version.startswith("v"):
        version = version[1:]

    sums = parse_sums(pathlib.Path(args.checksums))
    values = {
        "version": version,
        "dmg_sha256": digest_for(sums, f"mailcraft-{version}-macos-universal.dmg"),
        "cli_sha256": digest_for(sums, f"mailcraft-cli-{version}-macos-universal.zip"),
    }

    for template_name, destination, extra_keys in RECIPE_JOBS:
        text = (HERE / template_name).read_text()
        for key in ("version", *extra_keys):
            text = text.replace("{{" + key + "}}", values[key])
        destination.write_text(text)

    print(f"rendered Casks/mailcraft.rb and Formula/mailcraft-cli.rb for {version}")


if __name__ == "__main__":
    main()