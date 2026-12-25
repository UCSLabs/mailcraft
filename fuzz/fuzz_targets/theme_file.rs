// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Any bytes as a theme file (#1203): one that is taken reads the same once written.
#![no_main]

use mailcraft_model::theme_file::ThemeFile;

libfuzzer_sys::fuzz_target!(|data: &[u8]| {
    if let Ok(theme) = ThemeFile::parse(data) {
        assert_eq!(ThemeFile::parse(theme.to_value().to_string().as_bytes()), Ok(theme));
    }
});
