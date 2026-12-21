// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0

use std::fs::File;

use super::*;

#[test]
fn empty_oversized_or_stopped_input_never_starts_a_helper() {
    let missing = Path::new("missing-pdfcraft-cli.exe");
    assert_eq!(extract(missing, b"", DEADLINE, &|| false), Ok(None));
    assert_eq!(extract(missing, b"%PDF", DEADLINE, &|| true), Ok(None));
    let huge = vec![0; MAX_INPUT + 1];
    assert_eq!(extract(missing, &huge, DEADLINE, &|| false), Ok(None));
}

#[test]
fn a_missing_helper_is_unavailable_not_a_panic() {
    let err = extract(Path::new("missing-pdfcraft-cli.exe"), b"%PDF-1.4\n", DEADLINE, &|| false);
    assert_eq!(err, Err(Error::Unavailable));
}

/// Stdout redirected to a file is capped while the child writes (a pipe would deadlock once
/// full), and an over-cap helper is killed like a hung one.
#[cfg(any(windows, unix))]
#[test]
fn an_over_cap_stdout_is_stopped() {
    let dir = tempfile::tempdir().unwrap();
    let output = dir.path().join("text.out");
    let file = File::create(&output).unwrap();
    #[cfg(windows)]
    let (program, args) = (
        PathBuf::from(std::env::var_os("SystemRoot").unwrap()).join("System32/WindowsPowerShell/v1.0/powershell.exe"),
        vec!["-NoProfile".into(), "-NonInteractive".into(), "-Command".into(), "[Console]::Out.Write(('x' * 3000000))".into()],
    );
    #[cfg(unix)]
    let (program, args) = (PathBuf::from("/bin/sh"), vec!["-c".into(), "dd if=/dev/zero bs=1024 count=3000 2>/dev/null".into()]);
    let result =
        run_helper(&program, dir.path(), &args, &output, MAX_OUT_BYTES, Stdio::from(file), Instant::now() + Duration::from_secs(20), &|| false);
    assert_eq!(result, Err(Error::TooLarge));
}

#[cfg(any(windows, unix))]
#[test]
fn a_stopped_search_ends_the_helper() {
    let dir = tempfile::tempdir().unwrap();
    let output = dir.path().join("text.out");
    let file = File::create(&output).unwrap();
    #[cfg(windows)]
    let (program, args) = (
        PathBuf::from(std::env::var_os("SystemRoot").unwrap()).join("System32/WindowsPowerShell/v1.0/powershell.exe"),
        vec!["-NoProfile".into(), "-NonInteractive".into(), "-Command".into(), "Start-Sleep -Seconds 10".into()],
    );
    #[cfg(unix)]
    let (program, args) = (PathBuf::from("/bin/sleep"), vec!["10".into()]);
    let now = Instant::now();
    let result = run_helper(&program, dir.path(), &args, &output, MAX_OUT_BYTES, Stdio::from(file), now + Duration::from_secs(5), &|| {
        now.elapsed() > Duration::from_millis(80)
    });
    assert_eq!(result, Err(Error::TimedOut));
    assert!(now.elapsed() < Duration::from_secs(3));
}
