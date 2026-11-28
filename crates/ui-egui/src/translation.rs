// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Optional, on-device translation. The desktop host owns the runtime and the model files.

use std::sync::mpsc::{Receiver, TryRecvError};

use egui::{RichText, Ui};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::{MailApp, theme::Tokens};

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Language {
    En,
    Zh,
    Cs,
    Nl,
    Fr,
    De,
    He,
    Hu,
    It,
    Ja,
    Pl,
    Ro,
    Sl,
    Es,
}

impl Language {
    pub const ALL: [Self; 14] =
        [Self::En, Self::Zh, Self::Cs, Self::Nl, Self::Fr, Self::De, Self::He, Self::Hu, Self::It, Self::Ja, Self::Pl, Self::Ro, Self::Sl, Self::Es];

    pub fn code(self) -> &'static str {
        match self {
            Self::En => "en",
            Self::Zh => "zh",
            Self::Cs => "cs",
            Self::Nl => "nl",
            Self::Fr => "fr",
            Self::De => "de",
            Self::He => "he",
            Self::Hu => "hu",
            Self::It => "it",
            Self::Ja => "ja",
            Self::Pl => "pl",
            Self::Ro => "ro",
            Self::Sl => "sl",
            Self::Es => "es",
        }
    }

    pub fn from_code(code: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|language| language.code() == code)
    }

    pub(crate) fn for_interface(language: crate::i18n::Lang) -> Option<Self> {
        match language {
            crate::i18n::Lang::ChineseSimplified => Some(Self::Zh),
            _ => Self::from_code(language.code()),
        }
    }

    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::En => tl!("English"),
            Self::Zh => tl!("Simplified Chinese"),
            Self::Cs => tl!("Czech"),
            Self::Nl => tl!("Dutch"),
            Self::Fr => tl!("French"),
            Self::De => tl!("German"),
            Self::He => tl!("Hebrew"),
            Self::Hu => tl!("Hungarian"),
            Self::It => tl!("Italian"),
            Self::Ja => tl!("Japanese"),
            Self::Pl => tl!("Polish"),
            Self::Ro => tl!("Romanian"),
            Self::Sl => tl!("Slovenian"),
            Self::Es => tl!("Spanish"),
        }
    }
}

pub(crate) fn read_target<'de, D: serde::Deserializer<'de>>(deserializer: D) -> Result<Option<Language>, D::Error> {
    Ok(Option::<String>::deserialize(deserializer)?.as_deref().and_then(Language::from_code))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Pack {
    pub from: Language,
    pub to: Language,
    pub download_mb: u16,
}

pub const PACKS: [Pack; 26] = [
    Pack { from: Language::En, to: Language::Zh, download_mb: 67 },
    Pack { from: Language::Zh, to: Language::En, download_mb: 71 },
    Pack { from: Language::En, to: Language::Cs, download_mb: 64 },
    Pack { from: Language::Cs, to: Language::En, download_mb: 68 },
    Pack { from: Language::En, to: Language::Nl, download_mb: 68 },
    Pack { from: Language::Nl, to: Language::En, download_mb: 67 },
    Pack { from: Language::En, to: Language::Fr, download_mb: 62 },
    Pack { from: Language::Fr, to: Language::En, download_mb: 64 },
    Pack { from: Language::En, to: Language::De, download_mb: 64 },
    Pack { from: Language::De, to: Language::En, download_mb: 64 },
    Pack { from: Language::En, to: Language::He, download_mb: 118 },
    Pack { from: Language::He, to: Language::En, download_mb: 110 },
    Pack { from: Language::En, to: Language::Hu, download_mb: 65 },
    Pack { from: Language::Hu, to: Language::En, download_mb: 68 },
    Pack { from: Language::En, to: Language::It, download_mb: 63 },
    Pack { from: Language::It, to: Language::En, download_mb: 83 },
    Pack { from: Language::En, to: Language::Ja, download_mb: 115 },
    Pack { from: Language::Ja, to: Language::En, download_mb: 112 },
    Pack { from: Language::En, to: Language::Pl, download_mb: 64 },
    Pack { from: Language::Pl, to: Language::En, download_mb: 68 },
    Pack { from: Language::En, to: Language::Ro, download_mb: 68 },
    Pack { from: Language::Ro, to: Language::En, download_mb: 67 },
    Pack { from: Language::En, to: Language::Sl, download_mb: 66 },
    Pack { from: Language::Sl, to: Language::En, download_mb: 69 },
    Pack { from: Language::En, to: Language::Es, download_mb: 83 },
    Pack { from: Language::Es, to: Language::En, download_mb: 272 },
];

impl Pack {
    pub fn id(self) -> String {
        format!("translate-{}_{}", self.from.code(), self.to.code())
    }

    fn label(self) -> String {
        format!("{} → {}", self.from.name(), self.to.name())
    }
}

/// All packs required for a route, in run order. A pair with two non-English ends pivots.
pub fn route(from: Language, to: Language) -> impl Iterator<Item = Pack> {
    let pairs = match (from, to) {
        (from, to) if from == to => [None, None],
        (Language::En, _) | (_, Language::En) => [Some((from, to)), None],
        _ => [Some((from, Language::En)), Some((Language::En, to))],
    };
    pairs.into_iter().flatten().filter_map(|(from, to)| PACKS.into_iter().find(|pack| pack.from == from && pack.to == to))
}

pub const MAX_INPUT_BYTES: usize = 24 * 1024;
pub const MAX_PARTS: usize = 256;

pub enum Request {
    Models,
    Download(Pack),
    Remove(Pack),
    Translate { source: Option<Language>, target: Language, parts: Vec<String> },
}

pub enum Reply {
    Models(Vec<Pack>),
    Translation(Vec<String>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    RuntimeMissing,
    Busy,
    InvalidInput,
    TooLong,
    UnknownLanguage,
    SameLanguage,
    PackMissing(Pack),
    DownloadFailed,
    RemoveFailed,
    Failed,
    TimedOut,
}

impl Error {
    pub(crate) fn label(self) -> String {
        match self {
            Self::RuntimeMissing => tl!("Install Argos Translate on this computer and make its commands available on PATH.").into(),
            Self::Busy => tl!("Wait for the current translation task to finish.").into(),
            Self::InvalidInput => tl!("There is no text to translate in this message.").into(),
            Self::TooLong => tl!("This message is too long to translate.").into(),
            Self::UnknownLanguage => tl!("Choose the message language to translate it.").into(),
            Self::SameLanguage => tl!("The message is already in the requested language.").into(),
            Self::PackMissing(pack) => crate::i18n::fmt(tl!("Download the {pair} model in Translation settings."), &[("pair", &pack.label())]),
            Self::DownloadFailed => tl!("The translation model could not be downloaded or loaded. Try again.").into(),
            Self::RemoveFailed => tl!("The translation model could not be removed. Try again.").into(),
            Self::Failed => tl!("The local translation could not be completed.").into(),
            Self::TimedOut => tl!("The translation task took too long. Try again.").into(),
        }
    }
}

pub type Answer = Receiver<Result<Reply, Error>>;
pub type Host = Box<dyn Fn(Request) -> Answer>;

#[derive(Default)]
pub(crate) struct Models {
    packs: Option<Vec<Pack>>,
    job: Option<Answer>,
    removing: Option<Pack>,
    downloading: Option<Pack>,
    error: Option<Error>,
}

impl Models {
    pub fn busy(&self) -> bool {
        self.job.is_some()
    }
}

pub(crate) fn poll(app: &mut MailApp) {
    let models = &mut app.translation_models;
    let Some(job) = models.job.as_ref() else { return };
    let received = match job.try_recv() {
        Ok(received) => received,
        Err(TryRecvError::Empty) => return,
        Err(TryRecvError::Disconnected) => Err(Error::Failed),
    };
    models.job = None;
    models.removing = None;
    let downloaded = models.downloading.take();
    match received {
        Ok(Reply::Models(packs)) => {
            if downloaded.is_some_and(|pack| packs.contains(&pack)) {
                app.ui.local_translation = true;
            }
            models.error = None;
            models.packs = Some(packs);
        }
        Ok(Reply::Translation(_)) => models.error = Some(Error::Failed),
        Err(error) => models.error = Some(error),
    }
}

fn begin(app: &mut MailApp, request: Request) -> Result<Value, String> {
    if app.translation_models.busy() || app.message_translation.busy() {
        return Err(Error::Busy.label());
    }
    let Some(host) = &app.services.translation else { return Err(tl!("Local translation is available in the desktop app.").into()) };
    let (downloading, removing) = match &request {
        Request::Download(pack) => (Some(*pack), None),
        Request::Remove(pack) => (None, Some(*pack)),
        _ => (None, None),
    };
    app.translation_models.job = Some(host(request));
    app.translation_models.error = None;
    app.translation_models.downloading = downloading;
    app.translation_models.removing = removing;
    Ok(json!({"started": true}))
}

pub(crate) fn command(app: &mut MailApp, id: &str, params: &Value) -> Option<Result<Value, String>> {
    match id {
        "ui.localTranslation" => {
            let Some(value) = params.get("value").and_then(Value::as_bool) else {
                return Some(Err(tl!("Choose whether to offer translation.").into()));
            };
            app.ui.local_translation = value;
            if !value {
                app.message_translation.clear();
            }
            Some(Ok(json!({"value": value})))
        }
        "ui.translationTarget" => {
            let target = params.get("language").and_then(Value::as_str);
            let language = target.and_then(Language::from_code);
            if language.is_none() && target != Some("auto") {
                return Some(Err(tl!("Choose a supported translation language.").into()));
            }
            app.ui.translation_target = language;
            Some(Ok(json!({"language": target})))
        }
        "ui.translationModels" => Some(begin(app, Request::Models)),
        "ui.downloadTranslationModel" | "ui.removeTranslationModel" => {
            if !app.by_hand {
                return Some(Err(tl!("Use Translation settings to download or remove a model.").into()));
            }
            let Some(pack) = params.get("pack").and_then(Value::as_str).and_then(|id| PACKS.into_iter().find(|pack| pack.id() == id)) else {
                return Some(Err(tl!("Choose a supported translation model.").into()));
            };
            let request = if id == "ui.downloadTranslationModel" { Request::Download(pack) } else { Request::Remove(pack) };
            Some(begin(app, request))
        }
        _ => None,
    }
}

pub(crate) fn target(app: &MailApp) -> Language {
    app.ui.translation_target.or_else(|| Language::for_interface(app.language())).unwrap_or(Language::En)
}

pub(crate) fn settings(app: &mut MailApp, ui: &mut Ui, t: &Tokens) {
    crate::backstage::heading(ui, tl!("Translation"), t);
    if app.services.translation.is_none() {
        ui.label(tl!("Local translation is available in the desktop app."));
        return;
    }
    ui.label(tl!("Translate messages on this computer. Downloads contain language models only."));
    let mut enabled = app.ui.local_translation;
    if ui.checkbox(&mut enabled, tl!("Offer message translation")).changed() {
        let _ = app.run("ui.localTranslation", json!({"value": enabled}));
    }
    crate::backstage::section(ui, tl!("Default translation language"), t);
    let automatic = if Language::for_interface(app.language()).is_some() {
        tl!("Same as interface language").to_string()
    } else {
        format!("{} · {}", tl!("Automatic"), Language::En.name())
    };
    egui::ComboBox::from_id_salt("translation_target").selected_text(app.ui.translation_target.map(Language::name).unwrap_or(&automatic)).show_ui(
        ui,
        |ui| {
            if ui.selectable_label(app.ui.translation_target.is_none(), &automatic).clicked() {
                let _ = app.run("ui.translationTarget", json!({"language": "auto"}));
            }
            for language in Language::ALL {
                if ui.selectable_label(app.ui.translation_target == Some(language), language.name()).clicked() {
                    let _ = app.run("ui.translationTarget", json!({"language": language.code()}));
                }
            }
        },
    );

    crate::backstage::section(ui, tl!("Language models"), t);
    ui.label(tl!("Install the models for the languages you use. Translation between two other languages uses English in between."));
    if app.translation_models.packs.is_none()
        && app.translation_models.error.is_none()
        && !app.translation_models.busy()
        && !app.message_translation.busy()
    {
        let _ = app.run("ui.translationModels", json!({}));
    }

    let models = &app.translation_models;
    if let Some(error) = models.error {
        ui.label(RichText::new(error.label()).color(t.orange));
        if error == Error::RuntimeMissing {
            ui.hyperlink_to(tl!("Argos Translate installation instructions"), "https://github.com/argosopentech/argos-translate#installation");
        }
        if ui.button(tl!("Check again")).clicked() {
            let _ = app.run("ui.translationModels", json!({}));
        }
    }
    let models = &app.translation_models;
    let Some(packs) = models.packs.as_ref() else {
        if models.busy() {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label(tl!("Checking language models…"));
            });
        }
        return;
    };

    let packs = packs.clone();
    let busy = models.busy() || app.message_translation.busy();
    let (downloading, removing) = (models.downloading, models.removing);
    let mut row = |ui: &mut Ui, (index, pack): (usize, Pack)| {
        let installed = packs.contains(&pack);
        ui.label(RichText::new(pack.label()).strong());
        let progress = if downloading == Some(pack) {
            Some(tl!("Downloading…"))
        } else if removing == Some(pack) {
            Some(tl!("Removing…"))
        } else {
            None
        };
        if let Some(progress) = progress {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label(progress);
            });
        } else if installed {
            ui.label(RichText::new(tl!("Installed")).color(t.green));
        } else {
            ui.label(RichText::new(crate::i18n::fmt(tl!("About {size} MB"), &[("size", &pack.download_mb.to_string())])).color(t.text_dim));
        }
        let button = if installed { tl!("Remove") } else { tl!("Download") };
        let action_button = ui.add_enabled(!busy, egui::Button::new(button).min_size(egui::vec2(84.0, 0.0)));
        app.hit.add("translationModel", index as u64, action_button.rect);
        if action_button.clicked() {
            let action = if installed { "ui.removeTranslationModel" } else { "ui.downloadTranslationModel" };
            let _ = app.run(action, json!({"pack": pack.id()}));
        }
    };
    if ui.available_width() < 460.0 {
        for model in PACKS.into_iter().enumerate() {
            ui.separator();
            ui.horizontal_wrapped(|ui| row(ui, model));
        }
    } else {
        egui::Grid::new("translation_models").num_columns(3).min_col_width(90.0).spacing(egui::vec2(24.0, 10.0)).striped(true).show(ui, |ui| {
            for model in PACKS.into_iter().enumerate() {
                row(ui, model);
                ui.end_row();
            }
        });
    }
}
