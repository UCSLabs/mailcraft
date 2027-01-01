#!/usr/bin/env bash
# SPDX-FileCopyrightText: MailCraft contributors
# SPDX-License-Identifier: MIT OR Apache-2.0
# Never crash (AGENTS.md), for the Swift of the Share menu extension (#3374). The compiler lets a
# program end itself on a value it didn't expect, and nothing else here lints Swift, so this
# refuses the ways to write that:
#
#   a forced unwrap, try or cast, and a type that unwraps itself (an exclamation mark after a
#   name, a bracket or a question mark);
#   fatalError, preconditionFailure, precondition, assertionFailure and assert.
#
#   packaging/macos/share/never-crash.sh <file.swift>...
#
# build.sh runs it before it compiles. Comments and the text in quotes are left out before looking.
# A text with a quote inside it, or over several lines, would take more than this does: the
# extension has none.
set -euo pipefail

[[ $# -gt 0 ]] || { echo "usage: never-crash.sh <file.swift>..." >&2; exit 2; }
bad=0
for file in "$@"; do
  # (`!=` and the `!` before a name are no force; one after a name, `)`, `]`, `>` or `?` is.)
  found="$(sed -e 's/"[^"]*"/""/g' -e 's,//.*$,,' "$file" |
    grep -nE '[])A-Za-z0-9_>?]!([^=]|$)|(^|[^A-Za-z0-9_.])(fatalError|preconditionFailure|precondition|assertionFailure|assert)[[:space:]]*\(' || true)"
  if [[ -n "$found" ]]; then
    echo "$file: this can end the extension on a value it didn't expect (AGENTS.md, Never crash):" >&2
    echo "$found" >&2
    bad=1
  fi
done
exit "$bad"
