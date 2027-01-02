#!/usr/bin/env bash
# SPDX-FileCopyrightText: MailCraft contributors
# SPDX-License-Identifier: MIT OR Apache-2.0
# An official Android build offers Google sign-in, or there is no build (docs/releasing.md, The
# Android release). The client's id is an identifier, not a secret: the repository variable
# MAILCRAFT_GOOGLE_ANDROID_CLIENT_ID.
#
#   android-google-id.sh           before the build: the id is there, is one of Google's form, and is neither
#                                  the desktop client's (MAILCRAFT_GOOGLE_CLIENT_ID) nor a test's made-up one
#   android-google-id.sh <files>   after it: the Rust library for each ABI in each APK or AAB has the id
#
# SIGN=true (a release run) makes what is wrong an error; any other build, which can't reach
# anyone as a release, only warns.
set -euo pipefail

id="${MAILCRAFT_GOOGLE_ANDROID_CLIENT_ID-}"

wrong() {
  if [[ "${SIGN-}" == true ]]; then
    echo "::error::$*" >&2
    exit 1
  fi
  echo "::warning::$*"
  exit 0
}

[[ -n "$id" ]] ||
  wrong "the repository variable MAILCRAFT_GOOGLE_ANDROID_CLIENT_ID is not set: the Android app would be built without Google sign-in"
[[ "$id" =~ ^[0-9]+-[0-9a-z]+\.apps\.googleusercontent\.com$ ]] ||
  wrong "the repository variable MAILCRAFT_GOOGLE_ANDROID_CLIENT_ID is not a Google client id (digits-letters.apps.googleusercontent.com)"
[[ "$id" != *-placeholder.* ]] ||
  wrong "the repository variable MAILCRAFT_GOOGLE_ANDROID_CLIENT_ID is the made-up id of the tests"
if [[ $# == 0 ]]; then
  desktop="${MAILCRAFT_GOOGLE_CLIENT_ID-}"
  # (A test build has no secrets, so nothing to compare with.)
  [[ -n "$desktop" || "${SIGN-}" != true ]] ||
    wrong "the desktop's Google client id (the secret MAILCRAFT_GOOGLE_CLIENT_ID) is not here, so the Android one can't be told from it"
  [[ "$id" != "$desktop" ]] ||
    wrong "the repository variable MAILCRAFT_GOOGLE_ANDROID_CLIENT_ID is the desktop's client: the Android app needs its own"
fi

for file in "$@"; do
  libs="$(unzip -Z1 "$file" | grep '/libmailcraft_mobile\.so$')" || wrong "$file has no Rust library"
  for abi in arm64-v8a x86_64; do
    lib="$(grep "/$abi/" <<<"$libs")" || wrong "$file has no Rust library for $abi"
    # (Counted, not -q: grep leaving early would end unzip with an error.)
    found="$(unzip -p "$file" "$lib" | grep -a -c -F -- "$id" || true)"
    [[ "$found" != 0 ]] || wrong "$file was built without the Google client id ($abi)"
  done
done
echo "the Android app's Google client id is there"
