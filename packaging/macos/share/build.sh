#!/usr/bin/env bash
# SPDX-FileCopyrightText: MailCraft contributors
# SPDX-License-Identifier: MIT OR Apache-2.0
# Compile the Share menu extension (#3374) with the system's own tools (Xcode or its command line
# tools): no package, no project file, nothing fetched.
#
#   packaging/macos/share/build.sh <aarch64|x86_64> <output>
#
# package.sh runs it for each architecture, joins the two and puts them in MailCraft.app. A warning
# is an error, as it is for the Rust code, and so is anything that can end the extension on a value
# it didn't expect (never-crash.sh).
set -euo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"

[[ $# == 2 ]] || { echo "usage: build.sh <aarch64|x86_64> <output>" >&2; exit 2; }
case "$1" in
  aarch64) ARCH=arm64 ;;
  x86_64) ARCH=x86_64 ;;
  *) echo "unknown architecture $1" >&2; exit 2 ;;
esac

bash "$HERE/never-crash.sh" "$HERE/ShareViewController.swift"

# An extension has no main of its own: the system starts it at _NSExtensionMain. 11.0 is
# LSMinimumSystemVersion, as in package.sh.
mkdir -p "$(dirname "$2")"
xcrun --sdk macosx swiftc -O -warnings-as-errors -target "$ARCH-apple-macosx11.0" \
  -parse-as-library -application-extension -module-name MailCraftShare \
  -Xlinker -e -Xlinker _NSExtensionMain -o "$2" "$HERE/ShareViewController.swift"
