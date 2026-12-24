// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Which provider the assistant talks to. The key is never part of it: it lives in the
//! system's credential store and in memory.

use mailcraft_model::secret::Secret;
use serde::{Deserialize, Serialize};

/// A provider offered by name; what it fills in stays the owner's to change.
pub struct Preset {
    pub id: &'static str,
    pub name: &'static str,
    pub base: &'static str,
    pub model: &'static str,
    /// The model of `/audio/transcriptions`; empty: the chat model is handed the recording.
    pub voice_model: &'static str,
    /// Where the owner makes a key; empty: none is needed.
    pub keys_page: &'static str,
}

pub const PRESETS: &[Preset] = &[
    Preset {
        id: "groq",
        name: "Groq",
        base: "https://api.groq.com/openai/v1",
        model: "openai/gpt-oss-120b",
        voice_model: "whisper-large-v3-turbo",
        keys_page: "https://console.groq.com/keys",
    },
    Preset {
        id: "gemini",
        name: "Google Gemini",
        base: "https://generativelanguage.googleapis.com/v1beta/openai",
        model: "gemini-3.8-flash",
        voice_model: "",
        keys_page: "https://aistudio.google.com/apikey",
    },
    Preset {
        id: "openai",
        name: "OpenAI",
        base: "https://api.openai.com/v1",
        model: "gpt-5.6-luna",
        voice_model: "gpt-transcribe",
        keys_page: "https://platform.openai.com/api-keys",
    },
    Preset { id: "ollama", name: "Ollama", base: "http://127.0.0.1:11434/v1", model: "qwen3", voice_model: "", keys_page: "" },
];

/// What `ui.json` keeps of the assistant.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Config {
    /// The owner has read what goes to the provider, and turned the assistant on.
    pub enabled: bool,
    pub base: String,
    pub model: String,
    pub voice_model: String,
    /// The language spoken (`fr`), told to the transcriber; empty: it finds out.
    pub language: String,
}

impl Default for Config {
    fn default() -> Self {
        let mut c = Config { enabled: false, base: String::new(), model: String::new(), voice_model: String::new(), language: String::new() };
        if let Some(first) = PRESETS.first() {
            c.take(first);
        }
        c
    }
}

impl Config {
    /// Fill in what `preset` stands for.
    pub fn take(&mut self, preset: &Preset) {
        self.base = preset.base.into();
        self.model = preset.model.into();
        self.voice_model = preset.voice_model.into();
    }

    /// The preset whose address this is.
    pub fn preset(&self) -> Option<&'static Preset> {
        PRESETS.iter().find(|p| p.base == self.address())
    }

    /// The address without the slash people paste after it.
    pub fn address(&self) -> &str {
        self.base.trim().trim_end_matches('/')
    }

    /// The server's scheme, host and port, lower case: what a key belongs to.
    pub fn origin(&self) -> Option<String> {
        let (scheme, rest) = self.address().split_once("://")?;
        let host = rest.split(['/', '?', '#']).next()?;
        (!host.is_empty() && !host.contains('@')).then(|| format!("{}://{}", scheme.to_ascii_lowercase(), host.to_ascii_lowercase()))
    }

    /// Whether the server is this computer.
    pub fn is_local(&self) -> bool {
        let Some(origin) = self.origin() else { return false };
        let host = origin.split_once("://").map_or("", |(_, h)| h);
        let name = if host.starts_with('[') { host.split_inclusive(']').next() } else { host.split(':').next() };
        matches!(name, Some("127.0.0.1" | "localhost" | "[::1]"))
    }

    /// Whether the key and the mail may go to this address: over HTTPS, or to this computer.
    pub fn is_safe(&self) -> bool {
        self.origin().is_some_and(|o| o.starts_with("https://") || (o.starts_with("http://") && self.is_local()))
    }

    /// The name the key is kept under in the credential store: bound to the server, so that a
    /// key is never sent to another one.
    pub fn key_name(&self) -> Option<String> {
        self.origin().map(|o| format!("assistant:{o}"))
    }

    pub fn with_key(&self, key: &str) -> Endpoint {
        Endpoint { config: self.clone(), key: Secret::new(key.trim()) }
    }
}

/// Where requests go, with the key they carry.
#[derive(Clone)]
pub struct Endpoint {
    pub config: Config,
    pub key: Secret,
}

impl std::fmt::Debug for Endpoint {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Endpoint").field("config", &self.config).field("key", &"…").finish()
    }
}
