// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Run the optional Argos Translate tools on demand. Model setup runs separately from inference.
//! Message text stays in memory and crosses only the child process's standard streams.

use std::fs;
use std::io::{BufWriter, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::{
    Mutex,
    atomic::{AtomicBool, Ordering},
};
use std::time::{Duration, Instant};

use mailcraft_ui_egui::translation::{Error, Host, Language, MAX_INPUT_BYTES, MAX_PARTS, PACKS, Pack, Reply, Request, route};

const TRANSLATE_TIMEOUT: Duration = Duration::from_secs(90);
const MAX_OUTPUT_BYTES: usize = 4 * MAX_INPUT_BYTES;
const SENTENCES: &str = "minisbd/sentences.onnx";
const RECEIPT: &str = "mailcraft-model.sha256";
const MAX_EXPANDED_BYTES: u64 = 512 * 1024 * 1024;
const MAX_ARCHIVE_ENTRIES: usize = 256;

mod splitters;
static ACTIVE: Mutex<()> = Mutex::new(());
static CHILD: Mutex<Option<Child>> = Mutex::new(None);
static STOPPING: AtomicBool = AtomicBool::new(false);

pub(crate) fn stop() {
    STOPPING.store(true, Ordering::Release);
    stop_child();
}

fn stop_child() {
    if let Ok(mut child) = CHILD.lock()
        && let Some(mut child) = child.take()
    {
        let _ = child.kill();
        let _ = child.wait();
    }
}

pub(crate) fn service(ctx: &egui::Context) -> Option<Host> {
    let root = mailcraft_control_key::settings_dir()?.join("translation");
    let ctx = ctx.clone();
    Some(Box::new(move |request| {
        let root = root.clone();
        super::background(&ctx, "translation", move || {
            let _lock = ACTIVE.try_lock().map_err(|_| Error::Busy)?;
            if STOPPING.load(Ordering::Acquire) || crate::wipe::begun() {
                return Err(Error::Failed);
            }
            work(&root, request)
        })
    }))
}

fn executable(name: &str) -> Result<PathBuf, Error> {
    let paths = std::env::var_os("PATH").ok_or(Error::RuntimeMissing)?;
    let name = format!("{name}{}", std::env::consts::EXE_SUFFIX);
    std::env::split_paths(&paths)
        .filter(|path| path.is_absolute())
        .map(|path| path.join(&name))
        .find(|path| path.is_file())
        .ok_or(Error::RuntimeMissing)
}

fn work(root: &Path, request: Request) -> Result<Reply, Error> {
    let translate = executable("argos-translate")?;
    // Earlier draft builds installed packages before the checksums were pinned.
    let packages = root.join("verified-models");
    match request {
        Request::Models => Ok(Reply::Models(installed(&packages))),
        Request::Download(pack) => {
            install(root, &packages, &translate, pack)?;
            Ok(Reply::Models(installed(&packages)))
        }
        Request::Remove(pack) => {
            remove(root, &packages, pack)?;
            Ok(Reply::Models(installed(&packages)))
        }
        Request::Translate { source, target, parts } => {
            let from = source.map_or_else(|| detect(&parts), Ok)?;
            if from == target {
                return Err(Error::SameLanguage);
            }
            for pack in route(from, target) {
                if !ready(&packages.join(pack.id()), pack) {
                    return Err(Error::PackMissing(pack));
                }
            }
            let scratch = tempfile::tempdir_in(root).map_err(|_| Error::Failed)?;
            Ok(Reply::Translation(infer(&translate, scratch.path(), &packages, from, target, &parts)?))
        }
    }
}

fn detect(parts: &[String]) -> Result<Language, Error> {
    use whatlang::Lang;
    let sample: String = parts.iter().flat_map(|part| part.chars().chain(std::iter::once(' '))).take(4096).collect();
    let info = whatlang::detect(&sample).filter(whatlang::Info::is_reliable).ok_or(Error::UnknownLanguage)?;
    match info.lang() {
        Lang::Eng => Ok(Language::En),
        Lang::Fra => Ok(Language::Fr),
        Lang::Deu => Ok(Language::De),
        Lang::Hun => Ok(Language::Hu),
        Lang::Ita => Ok(Language::It),
        Lang::Jpn => Ok(Language::Ja),
        Lang::Spa => Ok(Language::Es),
        Lang::Cmn => Ok(Language::Zh),
        Lang::Ces => Ok(Language::Cs),
        Lang::Nld => Ok(Language::Nl),
        Lang::Heb => Ok(Language::He),
        Lang::Pol => Ok(Language::Pl),
        Lang::Ron => Ok(Language::Ro),
        Lang::Slv => Ok(Language::Sl),
        _ => Err(Error::UnknownLanguage),
    }
}

fn installed(packages: &Path) -> Vec<Pack> {
    PACKS.into_iter().filter(|pack| ready(&packages.join(pack.id()), *pack)).collect()
}

fn regular(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|meta| meta.is_file() && meta.len() > 0)
}

fn matches_pack(directory: &Path, pack: Pack) -> bool {
    if !fs::symlink_metadata(directory).is_ok_and(|meta| meta.is_dir()) || !regular(&directory.join("model/model.bin")) {
        return false;
    }
    let Ok(file) = fs::File::open(directory.join("metadata.json")) else { return false };
    let Ok(metadata) = serde_json::from_reader::<_, serde_json::Value>(file.take(16 * 1024)) else { return false };
    metadata.get("from_code").and_then(serde_json::Value::as_str) == Some(pack.from.code())
        && metadata.get("to_code").and_then(serde_json::Value::as_str) == Some(pack.to.code())
}

fn receipt(pack: Pack) -> String {
    format!("{}\n{}\n", pack.sha256, splitters::for_source(pack.from).sha256)
}

fn ready(path: &Path, pack: Pack) -> bool {
    if !matches_pack(path, pack) || !regular(&path.join(SENTENCES)) {
        return false;
    }
    let Ok(file) = fs::File::open(path.join(RECEIPT)) else { return false };
    let mut stamp = String::new();
    file.take(132).read_to_string(&mut stamp).is_ok() && stamp == receipt(pack)
}

/// Download into a private staging directory and compare the bytes with the reviewed digest.
/// The destination must not be handed to an extractor or Argos before this returns successfully.
fn download(url: &str, bytes: u64, expected: &str, path: &Path) -> Result<(), Error> {
    let file = fs::File::create_new(path).map_err(|_| Error::DownloadFailed)?;
    let mut file = BufWriter::new(file);
    if !mailcraft_net::translation_download::download(url, bytes, &mut file) {
        return Err(Error::DownloadFailed);
    }
    file.flush().map_err(|_| Error::DownloadFailed)?;
    check_checksum(path, expected)
}

fn check_checksum(path: &Path, expected: &str) -> Result<(), Error> {
    use std::fmt::Write as _;
    let digest = mailcraft_net::update_download::sha256(path).ok_or(Error::DownloadFailed)?;
    let mut hex = String::with_capacity(64);
    for byte in digest {
        write!(hex, "{byte:02x}").map_err(|_| Error::DownloadFailed)?;
    }
    (hex == expected).then_some(()).ok_or(Error::ChecksumMismatch)
}

fn extract(path: &Path, models: &Path) -> Result<(), Error> {
    let file = fs::File::open(path).map_err(|_| Error::DownloadFailed)?;
    let mut archive = zip::ZipArchive::new(file).map_err(|_| Error::DownloadFailed)?;
    if archive.len() > MAX_ARCHIVE_ENTRIES {
        return Err(Error::DownloadFailed);
    }
    let mut expanded = 0u64;
    for index in 0..archive.len() {
        let entry = archive.by_index(index).map_err(|_| Error::DownloadFailed)?;
        expanded = expanded.saturating_add(entry.size());
        if expanded > MAX_EXPANDED_BYTES || entry.enclosed_name().is_none() || entry.is_symlink() {
            return Err(Error::DownloadFailed);
        }
    }
    archive.extract(models).map_err(|_| Error::DownloadFailed)
}

fn install(root: &Path, packages: &Path, translate: &Path, pack: Pack) -> Result<(), Error> {
    // Work on the same filesystem so that a successful installation can be published by rename.
    let final_path = packages.join(pack.id());
    if ready(&final_path, pack) {
        return Ok(());
    }
    fs::create_dir_all(packages).map_err(|_| Error::DownloadFailed)?;
    let staging = tempfile::tempdir_in(root).map_err(|_| Error::DownloadFailed)?;
    let stage = staging.path();
    let models = stage.join("models");
    let archive = stage.join("pack.argosmodel");
    download(pack.url, pack.bytes, pack.sha256, &archive)?;
    extract(&archive, &models)?;
    let dir = fs::read_dir(&models)
        .map_err(|_| Error::DownloadFailed)?
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .find(|path| matches_pack(path, pack))
        .ok_or(Error::DownloadFailed)?;

    // Give Argos the verified splitter directly, so it never needs to fetch one while translating.
    let splitter = splitters::for_source(pack.from);
    fs::create_dir_all(dir.join("minisbd")).map_err(|_| Error::DownloadFailed)?;
    download(splitter.url, splitter.bytes, splitter.sha256, &dir.join(SENTENCES))?;
    let probe = match pack.from {
        Language::En => "The meeting starts tomorrow.",
        Language::Fr => "La réunion commence demain.",
        Language::De => "Das Treffen beginnt morgen.",
        Language::Hu => "A megbeszélés holnap kezdődik.",
        Language::It => "La riunione comincia domani.",
        Language::Ja => "会議は明日始まります。",
        Language::Es => "La reunión empieza mañana.",
        Language::Zh => "会议将于明天开始。",
        Language::Cs => "Schůzka začíná zítra.",
        Language::Nl => "De vergadering begint morgen.",
        Language::He => "הפגישה תתחיל מחר.",
        Language::Pl => "Spotkanie rozpocznie się jutro.",
        Language::Ro => "Întâlnirea începe mâine.",
        Language::Sl => "Sestanek se začne jutri.",
    };
    infer(translate, stage, &models, pack.from, pack.to, &[probe.into()]).map_err(|_| Error::DownloadFailed)?;
    fs::write(dir.join(RECEIPT), receipt(pack)).map_err(|_| Error::DownloadFailed)?;
    // A partial installation left by another run is moved aside before retrying.
    if final_path.exists() && !ready(&final_path, pack) {
        fs::rename(&final_path, stage.join("incomplete")).map_err(|_| Error::DownloadFailed)?;
    }
    fs::rename(&dir, &final_path).or_else(|error| if ready(&final_path, pack) { Ok(()) } else { Err(error) }).map_err(|_| Error::DownloadFailed)
}

fn remove(root: &Path, packages: &Path, pack: Pack) -> Result<(), Error> {
    let path = packages.join(pack.id());
    if !path.exists() {
        return Ok(());
    }
    let scratch = tempfile::tempdir_in(root).map_err(|_| Error::RemoveFailed)?;
    let removed = scratch.path().join("removed");
    fs::rename(&path, &removed).map_err(|_| Error::RemoveFailed)?;
    fs::remove_dir_all(&removed).map_err(|_| Error::RemoveFailed)
}

fn command(tool: &Path, scratch: &Path, packages: &Path) -> Command {
    let mut command = Command::new(tool);
    // Ignore the user's general Argos settings, including its alternate online providers.
    command.env_clear().current_dir(scratch).stdin(Stdio::null()).stderr(Stdio::null());
    for key in ["PATH", "SYSTEMROOT", "WINDIR", "HOME", "USERPROFILE", "LANG", "LC_ALL"] {
        if let Some(value) = std::env::var_os(key) {
            command.env(key, value);
        }
    }
    command
        .env("ARGOS_PACKAGES_DIR", packages)
        .env("ARGOS_MODEL_PROVIDER", "OPENNMT")
        .env("ARGOS_CHUNK_TYPE", "MINISBD")
        .env("ARGOS_DEVICE_TYPE", "cpu")
        .env("ARGOS_INTRA_THREADS", "2")
        .env("ARGOS_DEBUG", "0")
        .env("XDG_DATA_HOME", scratch.join("data"))
        .env("XDG_CONFIG_HOME", scratch.join("config"))
        .env("XDG_CACHE_HOME", scratch.join("cache"))
        .env("PYTHONIOENCODING", "utf-8")
        .env("PYTHONNOUSERSITE", "1");
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt as _;
        command.creation_flags(0x08000000); // CREATE_NO_WINDOW
    }
    command
}

fn infer(tool: &Path, scratch: &Path, packages: &Path, from: Language, to: Language, parts: &[String]) -> Result<Vec<String>, Error> {
    if parts.is_empty() || parts.len() > MAX_PARTS || parts.iter().map(String::len).sum::<usize>() > MAX_INPUT_BYTES {
        return Err(Error::TooLong);
    }
    let mut command = command(tool, scratch, packages);
    command.args(["--from-lang", from.code(), "--to-lang", to.code()]);
    let output = run(&mut command, Some(parts.join("\n")), TRANSLATE_TIMEOUT)?;
    let output = String::from_utf8(output).map_err(|_| Error::Failed)?;
    let translations: Vec<String> = output.lines().map(|line| line.trim().to_string()).collect();
    if translations.len() != parts.len() || translations.iter().any(String::is_empty) {
        return Err(Error::Failed);
    }
    Ok(translations)
}

fn run(command: &mut Command, input: Option<String>, limit: Duration) -> Result<Vec<u8>, Error> {
    if input.is_some() {
        command.stdin(Stdio::piped()).stdout(Stdio::piped());
    }
    let (stdin, stdout) = {
        let mut running = CHILD.lock().map_err(|_| Error::Failed)?;
        if STOPPING.load(Ordering::Acquire) {
            return Err(Error::Failed);
        }
        if running.is_some() {
            return Err(Error::Busy);
        }
        let mut child = command.spawn().map_err(|_| Error::RuntimeMissing)?;
        let streams = (child.stdin.take(), child.stdout.take());
        *running = Some(child);
        streams
    };
    let result = run_started(stdin, stdout, input, limit);
    stop_child();
    result
}

fn run_started(stdin: Option<ChildStdin>, stdout: Option<ChildStdout>, input: Option<String>, limit: Duration) -> Result<Vec<u8>, Error> {
    let writer = if let Some(input) = input {
        let mut pipe = stdin.ok_or(Error::Failed)?;
        Some(std::thread::Builder::new().spawn(move || pipe.write_all(input.as_bytes())).map_err(|_| Error::Failed)?)
    } else {
        None
    };
    let reader = if let Some(pipe) = stdout {
        Some(
            std::thread::Builder::new()
                .spawn(move || {
                    let mut output = Vec::new();
                    pipe.take((MAX_OUTPUT_BYTES + 1) as u64).read_to_end(&mut output).map(|_| output)
                })
                .map_err(|_| Error::Failed)?,
        )
    } else {
        None
    };
    let deadline = Instant::now() + limit;
    loop {
        let status = CHILD.lock().map_err(|_| Error::Failed)?.as_mut().ok_or(Error::Failed)?.try_wait().map_err(|_| Error::Failed)?;
        match status {
            Some(status) if status.success() => break,
            Some(_) => return Err(Error::Failed),
            None if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(20)),
            None => return Err(Error::TimedOut),
        }
    }
    if let Some(writer) = writer {
        writer.join().map_err(|_| Error::Failed)?.map_err(|_| Error::Failed)?;
    }
    let output = if let Some(reader) = reader { reader.join().map_err(|_| Error::Failed)?.map_err(|_| Error::Failed)? } else { Vec::new() };
    if output.len() > MAX_OUTPUT_BYTES {
        return Err(Error::TooLong);
    }
    Ok(output)
}

#[cfg(test)]
mod tests;
