// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! File › Print (#32): the Print dialog, and what the window hands the system. The engine lays the
//! messages out as a PDF (`Session::print_pdf`) with the header's words in the interface language;
//! the dialog only collects the printer and how to print, and the host sends the PDF to the
//! printer ([`Host`]). Without a host that prints, the PDF is opened in the system's PDF viewer to
//! be printed from there, or downloaded in the browser.

use std::sync::mpsc::{Receiver, TryRecvError};
use std::sync::{Arc, Mutex};

use egui::{RichText, Ui, vec2};
use mailcraft_engine::print::{Labels, Request, What};
use mailcraft_engine::print_views::CalendarStyle;
use mailcraft_model::Id;
use mailcraft_print::{Doc, Fonts, Margins, Options, Paper};
use serde_json::Value;

use crate::MailApp;
use crate::dialogs::button_row;
use crate::theme::Tokens;
use crate::widgets::primary_button;

pub const WIDTH: f32 = 420.0;
/// The most copies the dialog asks for.
pub const MAX_COPIES: u32 = 99;
/// The longest page range the dialog takes.
const MAX_RANGE: usize = 64;

/// A printer the system knows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Printer {
    /// The name the system prints to it by.
    pub name: String,
    /// The name to show, when the system has a friendlier one.
    pub label: String,
    /// The system's default printer.
    pub default: bool,
}

/// How the last print was made, for the next one to start from (#32): kept with the window's
/// state (`ui.json`). Empty names: not printed yet (the paper is then the region's).
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Kept {
    /// A name of [`Paper::ALL`].
    pub paper: String,
    pub landscape: bool,
    /// A name of [`Margins::ALL`].
    pub margins: String,
    pub two_sided: bool,
    pub short_edge: bool,
    pub black_and_white: bool,
}

impl Kept {
    /// The sheet printed on last, on its side when it was; `None` before the first print.
    pub fn sheet(&self) -> Option<Paper> {
        let paper = Paper::named(&self.paper)?;
        Some(if self.landscape { paper.turned() } else { paper })
    }
}

/// One thing to print.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Job {
    pub printer: String,
    pub title: String,
    pub pdf: Vec<u8>,
    pub copies: u32,
    /// The pages, as `1-3,5`; `None` for all.
    pub pages: Option<String>,
    pub two_sided: bool,
    /// Two-sided, turned over on the short edge (for pages read in landscape, or a pad
    /// flipped up) rather than the long one (#32).
    pub short_edge: bool,
    pub color: bool,
    /// `A4` or `Letter`.
    pub paper: &'static str,
}

/// Why the host printed nothing, said in the interface language ([`PrintError::said`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PrintError {
    /// The printer's name isn't one that can be printed to.
    Printer,
    /// The pages asked for aren't a list of page numbers.
    Pages,
    /// The file to print couldn't be written or named; what the system said.
    File(String),
    /// The printer refused the job.
    Refused,
    /// The printer didn't answer in time: the job may still print.
    NoAnswer,
    /// The system's print dialog was closed without printing (#32).
    Cancelled,
}

impl PrintError {
    pub fn said(&self) -> String {
        match self {
            PrintError::Printer => tl!("That printer can't be printed to.").to_string(),
            PrintError::Pages => tl!("The pages to print aren't a list of page numbers.").to_string(),
            PrintError::File(e) if e.is_empty() => tl!("The file to print couldn't be written.").to_string(),
            PrintError::File(e) => crate::i18n::fmt(tl!("The file to print couldn't be written: {error}"), &[("error", e)]),
            PrintError::Refused => tl!("The printer didn't take the job. Check that it is on and connected, or Save as PDF instead.").to_string(),
            PrintError::NoAnswer => {
                tl!("The printer didn't answer in time. The job may still print: look at the print queue before printing again.").to_string()
            }
            PrintError::Cancelled => tl!("Nothing was printed: the system's print dialog was closed.").to_string(),
        }
    }
}

/// Desktop: what the system offers for printing. Both are called on a thread of their own, never
/// the window's: each may wait for the system.
pub struct Host {
    /// The printers, the default first; empty when there are none or they can't be listed.
    pub printers: Arc<dyn Fn() -> Vec<Printer> + Send + Sync>,
    /// Send a job to its printer. An error says why nothing was printed.
    pub submit: Arc<dyn Fn(Job) -> Result<(), PrintError> + Send + Sync>,
    /// The system's own print dialog, where the desktop has one (#32): it is shown with the PDF
    /// (its title, then its bytes), and prints it as the owner sets it up there; `Cancelled` when
    /// it is closed. `None`: File › Print offers no such link.
    pub system: Option<Arc<dyn Fn(String, Vec<u8>) -> Result<(), PrintError> + Send + Sync>>,
}

/// `work` done on a thread of its own, its answer to be picked up from the receiver; in the
/// browser, which has no threads, and when no thread can be had, done at once.
fn background<T: Send + 'static>(name: &str, work: impl FnOnce() -> T + Send + 'static) -> Receiver<T> {
    let (tx, rx) = std::sync::mpsc::channel();
    #[cfg(not(target_arch = "wasm32"))]
    {
        let work = std::sync::Arc::new(Mutex::new(Some(work)));
        let shared = work.clone();
        let sender = tx.clone();
        let spawned = std::thread::Builder::new().name(name.to_string()).spawn(move || {
            if let Some(work) = shared.lock().ok().and_then(|mut w| w.take()) {
                let _ = sender.send(work());
            }
        });
        if spawned.is_ok() {
            return rx;
        }
        if let Some(work) = work.lock().ok().and_then(|mut w| w.take()) {
            let _ = tx.send(work());
        }
        rx
    }
    #[cfg(target_arch = "wasm32")]
    {
        let _ = name;
        let _ = tx.send(work());
        rx
    }
}

/// The header's words in the interface language, for the engine.
pub fn labels() -> Labels {
    Labels {
        from: tl!("From:").into(),
        sent: tl!("Sent:").into(),
        to: tl!("To:").into(),
        cc: tl!("Cc:").into(),
        attachments: tl!("Attachments:").into(),
        page: tl!("Page {n} of {m}").into(),
        calendar: tl!("Calendar").into(),
        contacts: tl!("Contacts").into(),
        tasks: tl!("Tasks").into(),
        all_day: tl!("All day").into(),
        nothing: tl!("Nothing planned").into(),
        subject: tl!("Subject").into(),
        due: tl!("Due").into(),
        status: tl!("Status").into(),
        importance: tl!("Importance").into(),
        categories: tl!("Categories").into(),
        completed: tl!("Completed").into(),
        not_completed: tl!("Not completed").into(),
        high: tl!("High").into(),
        normal: tl!("Normal").into(),
        low: tl!("Low").into(),
        email: tl!("Email").into(),
        phone: tl!("Phone").into(),
        address: tl!("Address").into(),
        birthday: tl!("Birthday").into(),
        notes: tl!("Notes").into(),
        no_category: tl!("No category").into(),
        web_pictures: tl!("Pictures from the web weren't printed.").into(),
    }
}

/// `params` with the header's words in the interface language, when the command prints and the
/// caller named none.
pub fn with_labels(id: &str, params: Value) -> Value {
    if !matches!(id, "file.print" | "file.saveAsPdf") {
        return params;
    }
    let mut map = match params {
        Value::Object(map) => map,
        Value::Null => serde_json::Map::new(),
        other => return other,
    };
    if !map.contains_key("labels") {
        map.insert("labels".into(), labels().to_params());
    }
    Value::Object(map)
}

/// Whether `text` is a page range the printer takes: numbers and ranges of them, with commas.
pub fn valid_range(text: &str) -> bool {
    let text = text.trim();
    if text.is_empty() || text.len() > MAX_RANGE {
        return false;
    }
    text.split(',').all(|part| {
        let part = part.trim();
        let mut ends = part.splitn(2, '-').map(str::trim);
        let first = ends.next().and_then(|n| n.parse::<u32>().ok()).filter(|n| *n > 0);
        match (first, ends.next()) {
            (Some(_), None) => true,
            (Some(a), Some(b)) => b.parse::<u32>().ok().is_some_and(|b| b >= a),
            _ => false,
        }
    })
}

/// How many of a print's `total` pages the range `text` (see [`valid_range`]) picks: each page
/// once, none past the last.
pub fn pages_in_range(text: &str, total: usize) -> usize {
    let mut picked = std::collections::BTreeSet::new();
    for part in text.split(',') {
        let mut ends = part.splitn(2, '-').map(|n| n.trim().parse::<usize>().ok());
        let (Some(Some(a)), b) = (ends.next(), ends.next()) else { continue };
        let b = b.flatten().unwrap_or(a).min(total);
        picked.extend(a.max(1)..=b);
    }
    picked.len()
}

/// What the report says of a print sent to `{printer}`: the `chosen` pages it prints and, for a
/// print cut at the most pages (#2263), how many the print kept, which a range doesn't change (#2431).
pub fn printing_said(chosen: usize, pages: usize, cut: bool) -> String {
    let printing = tln!(chosen, "Printing {n} page on {printer}", "Printing {n} pages on {printer}");
    if !cut {
        return printing;
    }
    let kept = tln!(pages, "Only the first {n} page is printed: the rest is left out", "Only the first {n} pages are printed: the rest is left out");
    format!("{printing}. {kept}")
}

/// A print laid out for one paper: its bytes, page count and whether it stops at the most pages
/// with the rest left out, or why it couldn't be.
type Laid = Result<(Arc<Vec<u8>>, usize, bool), String>;

/// Where the reading of a print's pictures and fonts is.
enum Read {
    Busy(Receiver<Result<(Vec<Doc>, Fonts), String>>),
    Done(Result<(Arc<Vec<Doc>>, Fonts), String>),
}

/// Where a print for one paper is.
enum Layout {
    Busy(Receiver<Laid>),
    Done(Laid),
}

/// How many papers there are to choose from ([`Paper::ALL`]).
const PAPERS: usize = Paper::ALL.len();
/// How many margins there are to choose from ([`Margins::ALL`]).
const MARGIN_CHOICES: usize = Margins::ALL.len();

/// The Print dialog. What it prints is taken when it opens (the messages, laid out by the engine
/// as documents), so that a change of the selection meanwhile, by a sync or an agent, prints
/// nothing else than what the dialog counted. The pages are laid out on a thread of their own,
/// once for each paper, and the printers are listed and the job is sent there too: the window
/// never waits for the system.
pub struct PrintDialog {
    /// What it prints, as the command reads it (`what`, `ids`, the calendar's `from`, `to` and
    /// `style`), its messages named as the dialog took them.
    request: Request,
    /// The calendar as month grids rather than day by day; `None` when it isn't the calendar.
    month: Option<bool>,
    ids: Vec<Id>,
    /// The documents with their pictures, and the fonts, for each calendar style (one, when it
    /// isn't the calendar): read on a thread of their own.
    reads: [Option<Read>; 2],
    options: Options,
    /// The PDF's name.
    name: String,
    printers: Vec<Printer>,
    listing: Option<Receiver<Vec<Printer>>>,
    printer: usize,
    copies: u32,
    all_pages: bool,
    range: String,
    /// The paper chosen, as an index into [`Paper::ALL`].
    paper: usize,
    /// On its side (landscape) rather than upright.
    landscape: bool,
    /// The margins chosen, as an index into [`Margins::ALL`].
    margins: usize,
    two_sided: bool,
    short_edge: bool,
    color: bool,
    /// The print on each paper of [`Paper::ALL`], in each calendar style, as far as it has been
    /// laid out.
    laid: [Option<Layout>; 4 * PAPERS * MARGIN_CHOICES],
    /// It sent the job on its way to the printer (the window keeps it), and stays to hear how it went.
    sent: bool,
    error: String,
}

/// A job on its way to the printer, and what to say when it is there. It is the window's, not the
/// dialog's: a dialog opened over the Print dialog meanwhile leaves its report said (#2263).
pub(crate) struct Sending {
    answer: Receiver<Result<(), PrintError>>,
    said: String,
}

/// How the job on its way went, once it has answered: what to say when it printed, or why not.
fn answered(app: &mut MailApp) -> Option<Result<String, String>> {
    let job = app.print_job.as_ref()?;
    let answer = match job.answer.try_recv() {
        Ok(answer) => answer,
        Err(TryRecvError::Empty) => return None,
        Err(TryRecvError::Disconnected) => Err(PrintError::Refused),
    };
    let said = job.said.clone();
    app.print_job = None;
    Some(answer.map(|()| said).map_err(|e| e.said()))
}

/// Once a frame, from the window's logic (which runs while it is minimised too): a job whose
/// Print dialog is no longer there to hear how it went (another dialog took its place) says so in
/// the status bar. While a job is on its way the window looks again shortly, whatever is on top.
pub fn tick(app: &mut MailApp, ctx: &egui::Context) {
    if app.print_job.is_none() {
        return;
    }
    if !matches!(&app.dialog, Some(crate::dialogs::Dialog::Print(d)) if d.sent)
        && let Some(said) = answered(app)
    {
        app.status(said.unwrap_or_else(|e| e));
        return;
    }
    ctx.request_repaint_after(std::time::Duration::from_millis(100));
}

impl PrintDialog {
    /// The dialog for what `params` names (read as `file.print` reads them), else what the
    /// module in view prints; `None` when there is nothing to print (the command then says why).
    pub fn open(app: &MailApp, params: &Value) -> Option<PrintDialog> {
        let mut request = mailcraft_engine::cmd::file::print_request(&app.session, params).ok()?;
        request.labels = labels();
        if request.what == What::Messages {
            request.ids = app.session.print_ids(&request.ids).ok()?;
            shown_pictures(app, &mut request);
        }
        let month = match request.what {
            What::Calendar { style: Some(style), .. } => Some(style == CalendarStyle::Month),
            What::Calendar { style: None, .. } => Some(app.session.view.calendar == mailcraft_engine::CalView::Month),
            _ => None,
        };
        let ids = request.ids.clone();
        // What it prints is named, checked and its bodies read here; the pictures kept on disk
        // and the fonts are read on a thread of their own, and the dialog opens at once.
        let prepared = app.session.print_prepare(&styled(&request, month)).ok()?;
        let options = app.session.print_options(prepared.docs(), &request);
        let name = mailcraft_engine::cmd::file::print_name(&app.session, &request);
        let mut reads: [Option<Read>; 2] = [None, None];
        if let Some(slot) = reads.get_mut(usize::from(month.unwrap_or(false))) {
            *slot = Some(Read::Busy(background("print-read", move || prepared.finish())));
        }
        let listing = app.services.print.as_ref().map(|h| {
            let printers = h.printers.clone();
            background("printers", move || printers())
        });
        // The paper asked for, else the one printed on last (#32), else the region's.
        let kept = &app.ui.print;
        let asked = request.paper.or_else(|| kept.sheet()).unwrap_or_else(|| app.session.print_paper());
        // The margins asked for, else the ones printed with last.
        let request_margins =
            if params.get("margins").is_some() { request.margins } else { Margins::named(&kept.margins).unwrap_or(request.margins) };
        let (paper, landscape) = (Paper::ALL.iter().position(|(known, _)| *known == asked.upright()).unwrap_or(0), asked.is_turned());
        Some(PrintDialog {
            request,
            month,
            ids,
            reads,
            options,
            name,
            printers: Vec::new(),
            listing,
            printer: 0,
            copies: 1,
            all_pages: true,
            range: String::new(),
            paper,
            landscape,
            margins: Margins::ALL.iter().position(|(m, _)| *m == request_margins).unwrap_or(0),
            two_sided: kept.two_sided,
            short_edge: kept.short_edge,
            color: !kept.black_and_white,
            laid: std::array::from_fn(|_| None),
            sent: false,
            error: String::new(),
        })
    }

    /// What it prints, as it read the params.
    pub fn request(&self) -> &Request {
        &self.request
    }

    /// The calendar style it shows: month grids (`Some(true)`), day by day, or none.
    pub fn month(&self) -> Option<bool> {
        self.month
    }

    /// The messages it prints, as it took them.
    pub fn ids(&self) -> &[Id] {
        &self.ids
    }

    /// Whether the job it sent is on its way to the printer: the dialog stays open until it
    /// reports back.
    pub fn sending(&self, app: &MailApp) -> bool {
        self.sent && app.print_job.is_some()
    }

    /// Whether something is still being worked out: the pages, the printers, a job on its way.
    pub fn busy(&self, app: &MailApp) -> bool {
        self.listing.is_some()
            || self.sending(app)
            || matches!(self.reads.get(usize::from(self.month.unwrap_or(false))), Some(Some(Read::Busy(_))))
            || matches!(self.laid.get(self.slot()), Some(Some(Layout::Busy(_))))
    }

    /// The margins chosen.
    fn chosen_margins(&self) -> Margins {
        Margins::ALL.get(self.margins).map_or(Margins::Normal, |(m, _)| *m)
    }

    /// The paper chosen, on its side when landscape is.
    fn chosen_paper(&self) -> Paper {
        let paper = Paper::ALL.get(self.paper).map_or(Paper::A4, |(paper, _)| *paper);
        if self.landscape { paper.turned() } else { paper }
    }

    /// The slot of the paper and calendar style chosen.
    fn slot(&self) -> usize {
        self.paper.min(PAPERS - 1)
            + PAPERS * usize::from(self.month.unwrap_or(false))
            + 2 * PAPERS * usize::from(self.landscape)
            + 4 * PAPERS * self.margins.min(MARGIN_CHOICES - 1)
    }

    /// The print for the paper and style chosen: read, laid out, started, or picked up when it
    /// is done.
    fn current(&mut self, app: &MailApp) -> Option<&Laid> {
        let style = usize::from(self.month.unwrap_or(false));
        let read = self.reads.get_mut(style)?;
        if read.is_none() {
            *read = Some(match app.session.print_prepare(&styled(&self.request, self.month)) {
                Ok(prepared) => Read::Busy(background("print-read", move || prepared.finish())),
                Err(e) => Read::Done(Err(e.to_string())),
            });
        }
        if let Some(Read::Busy(rx)) = read {
            match rx.try_recv() {
                Ok(r) => *read = Some(Read::Done(r.map(|(docs, fonts)| (Arc::new(docs), fonts)))),
                Err(TryRecvError::Empty) => return None,
                Err(TryRecvError::Disconnected) => *read = Some(Read::Done(Err(tl!("The messages couldn't be laid out for printing.").to_string()))),
            }
        }
        let ready = match read {
            Some(Read::Done(Ok((docs, fonts)))) => Ok((docs.clone(), fonts.clone())),
            Some(Read::Done(Err(e))) => Err(e.clone()),
            _ => return None,
        };
        let (slot, paper, margins) = (self.slot(), self.chosen_paper(), self.chosen_margins());
        let slot = self.laid.get_mut(slot)?;
        if slot.is_none() {
            let (docs, fonts) = match ready {
                Ok(ready) => ready,
                Err(e) => {
                    *slot = Some(Layout::Done(Err(e)));
                    return match slot {
                        Some(Layout::Done(laid)) => Some(laid),
                        _ => None,
                    };
                }
            };
            let options = Options { paper, margins, ..self.options.clone() };
            let rx = background("print-layout", move || {
                mailcraft_engine::print::render(&docs, &fonts, &options).map(|(bytes, pages, cut)| (Arc::new(bytes), pages, cut))
            });
            *slot = Some(Layout::Busy(rx));
        }
        if let Some(Layout::Busy(rx)) = slot {
            match rx.try_recv() {
                Ok(laid) => *slot = Some(Layout::Done(laid)),
                Err(TryRecvError::Empty) => return None,
                Err(TryRecvError::Disconnected) => {
                    *slot = Some(Layout::Done(Err(tl!("The messages couldn't be laid out for printing.").to_string())))
                }
            }
        }
        match slot {
            Some(Layout::Done(laid)) => Some(laid),
            _ => None,
        }
    }

    /// What has come back from the threads: the printers, a job sent.
    fn pick_up(&mut self, app: &mut MailApp) -> bool {
        if let Some(rx) = &self.listing {
            match rx.try_recv() {
                Ok(printers) => {
                    self.printer = printers.iter().position(|p| p.default).unwrap_or(0);
                    self.printers = printers;
                    self.listing = None;
                }
                Err(TryRecvError::Disconnected) => self.listing = None,
                Err(TryRecvError::Empty) => {}
            }
        }
        if !self.sent {
            return false;
        }
        let Some(answer) = answered(app) else { return false };
        self.sent = false;
        match answer {
            Ok(said) => {
                app.status(said);
                true
            }
            Err(e) => {
                self.error = e;
                false
            }
        }
    }

    /// The dialog's contents; whether it is done.
    pub fn show(&mut self, app: &mut MailApp, ui: &mut Ui, enter: bool) -> bool {
        let t = Tokens::get(ui.ctx());
        let mut done = self.pick_up(app);
        // A job that has just been sent is done: Enter in the same frame sends no second one.
        if done {
            return true;
        }
        let can_print = app.services.print.is_some() && !self.printers.is_empty();
        egui::Grid::new("printDialog").num_columns(2).spacing(vec2(16.0, 8.0)).show(ui, |ui| {
            ui.label(tl!("Printer"));
            if can_print {
                let shown = self.printers.get(self.printer).map(|p| p.label.clone()).unwrap_or_default();
                let resp = egui::ComboBox::from_id_salt("printPrinter").width(260.0).selected_text(shown).show_ui(ui, |ui| {
                    for (i, p) in self.printers.iter().enumerate() {
                        ui.selectable_value(&mut self.printer, i, p.label.as_str());
                    }
                });
                app.hit.add("printPrinter", 0, resp.response.rect);
            } else if self.listing.is_some() {
                ui.label(RichText::new(tl!("Looking for printers…")).color(t.text_dim));
            } else {
                ui.label(RichText::new(tl!("Opens in your PDF viewer, to print from there")).color(t.text_dim));
            }
            ui.end_row();
            if can_print {
                ui.label(tl!("Copies"));
                let resp = ui.add(egui::DragValue::new(&mut self.copies).range(1..=MAX_COPIES));
                app.hit.add("printCopies", 0, resp.rect);
                ui.end_row();
                ui.label(tl!("Pages"));
                ui.horizontal(|ui| {
                    let all = ui.radio_value(&mut self.all_pages, true, tl!("All"));
                    app.hit.add("printAllPages", 0, all.rect);
                    let some = ui.radio_value(&mut self.all_pages, false, tl!("Pages:"));
                    app.hit.add("printSomePages", 0, some.rect);
                    let field = ui.add_enabled(
                        !self.all_pages,
                        egui::TextEdit::singleline(&mut self.range).hint_text("1-3, 5").char_limit(MAX_RANGE).desired_width(90.0),
                    );
                    app.hit.add("printRange", 0, field.rect);
                });
                ui.end_row();
            }
            if let Some(month) = self.month.as_mut() {
                ui.label(tl!("Style"));
                ui.horizontal(|ui| {
                    let m = ui.radio_value(month, true, tl!("Month"));
                    app.hit.add("printMonth", 0, m.rect);
                    let d = ui.radio_value(month, false, tl!("Day by day"));
                    app.hit.add("printDays", 0, d.rect);
                });
                ui.end_row();
            }
            ui.label(tl!("Paper"));
            ui.horizontal(|ui| {
                // (A4 and A5 are names; Letter and Legal are words, said in the reader's language.)
                let labels = ["A4", tl!("Letter"), tl!("Legal"), "A5"];
                let hits = ["printA4", "printLetter", "printLegal", "printA5"];
                for (i, (label, hit)) in labels.into_iter().zip(hits).enumerate() {
                    let r = ui.radio_value(&mut self.paper, i, label);
                    app.hit.add(hit, 0, r.rect);
                }
            });
            ui.end_row();
            ui.label(tl!("Orientation"));
            ui.horizontal(|ui| {
                let portrait = ui.radio_value(&mut self.landscape, false, tl!("Portrait"));
                app.hit.add("printPortrait", 0, portrait.rect);
                let landscape = ui.radio_value(&mut self.landscape, true, tl!("Landscape"));
                app.hit.add("printLandscape", 0, landscape.rect);
            });
            ui.end_row();
            ui.label(tl!("Margins"));
            ui.horizontal(|ui| {
                let labels = [tl!("Normal"), tl!("Narrow"), tl!("Minimum")];
                let tips = [tl!("¾ inch"), tl!("½ inch"), tl!("¼ inch")];
                let hits = ["printMarginsNormal", "printMarginsNarrow", "printMarginsMinimum"];
                for (i, ((label, tip), hit)) in labels.into_iter().zip(tips).zip(hits).enumerate() {
                    let r = ui.radio_value(&mut self.margins, i, label).on_hover_text(tip);
                    app.hit.add(hit, 0, r.rect);
                }
            });
            ui.end_row();
            if can_print {
                ui.label("");
                ui.vertical(|ui| {
                    let b = ui.checkbox(&mut self.two_sided, tl!("Print on both sides"));
                    app.hit.add("printTwoSided", 0, b.rect);
                    // Which edge the sheet turns over on (#32), while both sides are printed.
                    if self.two_sided {
                        ui.horizontal(|ui| {
                            ui.add_space(24.0);
                            let long = ui.radio_value(&mut self.short_edge, false, tl!("Flip on long edge"));
                            app.hit.add("printLongEdge", 0, long.rect);
                            let short = ui.radio_value(&mut self.short_edge, true, tl!("Flip on short edge"));
                            app.hit.add("printShortEdge", 0, short.rect);
                        });
                    }
                    let c = ui.checkbox(&mut self.color, tl!("Print in colour"));
                    app.hit.add("printColor", 0, c.rect);
                });
                ui.end_row();
            }
        });
        // Read after the paper is chosen: a change of it in this frame never prints the other's.
        let laid = self.current(app).cloned();
        if self.busy(app) {
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(50));
        }
        ui.add_space(2.0);
        match &laid {
            None => {
                ui.label(RichText::new(tl!("Laying out the pages…")).color(t.text_dim));
            }
            Some(Ok((_, pages, cut))) => {
                ui.label(RichText::new(tln!(*pages, "{n} page", "{n} pages")).color(t.text_dim));
                if *cut {
                    ui.label(
                        RichText::new(tln!(
                            *pages,
                            "Only the first {n} page is printed: the rest is left out",
                            "Only the first {n} pages are printed: the rest is left out"
                        ))
                        .color(t.red),
                    );
                }
            }
            Some(Err(e)) => {
                ui.label(RichText::new(e.as_str()).color(t.red));
            }
        }
        let sending = self.sending(app);
        if sending {
            ui.label(RichText::new(tl!("Sending to the printer…")).color(t.text_dim));
        }
        if !self.error.is_empty() {
            ui.label(RichText::new(self.error.as_str()).color(t.red));
        }
        let range_ok = self.all_pages || valid_range(&self.range);
        // The system's own print dialog (#32), with the pages as laid out here.
        let system = app.services.print.as_ref().and_then(|h| h.system.clone());
        if let Some(system) = system {
            let ready = matches!(laid, Some(Ok(_))) && app.print_job.is_none() && !sending;
            let link = ui.add_enabled(ready, egui::Link::new(tl!("Print using the system dialog")));
            app.hit.add("printSystem", 0, link.rect);
            if link.clicked()
                && ready
                && let Some(Ok((pdf, _, _))) = &laid
            {
                let (title, pdf) = (self.name.trim_end_matches(".pdf").to_string(), pdf.as_ref().clone());
                let said = tl!("Sent to the printer from the system's print dialog.").to_string();
                app.print_job = Some(Sending { answer: background("print-system", move || system(title, pdf)), said });
                self.sent = true;
            }
        }
        // (Nor while a job an earlier Print dialog sent is still on its way.)
        let ready = matches!(laid, Some(Ok(_))) && app.print_job.is_none() && self.listing.is_none();
        ui.add_space(4.0);
        button_row(ui, |ui| {
            // Not while a job is on its way: the dialog stays to hear how it went.
            let b = ui.add_enabled(!sending, egui::Button::new(tl!("Cancel")).min_size(vec2(72.0, 26.0)));
            app.hit.add("printCancel", 0, b.rect);
            done |= b.clicked();
            let b = primary_button(ui, tl!("Print"), range_ok && ready);
            app.hit.add("printGo", 0, b.rect);
            if (b.clicked() || enter)
                && range_ok
                && ready
                && let Some(Ok((pdf, pages, cut))) = &laid
            {
                self.error.clear();
                match self.print(app, pdf, *pages, *cut) {
                    Ok(Some(said)) => {
                        app.status(said);
                        done = true;
                    }
                    Ok(None) => {}
                    Err(e) => self.error = e,
                }
            }
        });
        done
    }

    /// Send the print to the printer, on a thread of its own (`None`: what to say comes when it
    /// is there), or open it in the viewer (what to say).
    fn print(&mut self, app: &mut MailApp, pdf: &Arc<Vec<u8>>, pages: usize, cut: bool) -> Result<Option<String>, String> {
        // How it was printed is how the next print starts (#32).
        app.ui.print = Kept {
            paper: self.chosen_paper().name().to_string(),
            landscape: self.landscape,
            margins: Margins::ALL.get(self.margins).map_or("normal", |(_, name)| name).to_string(),
            two_sided: self.two_sided,
            short_edge: self.two_sided && self.short_edge,
            black_and_white: !self.color,
        };
        let name = self.name.clone();
        let printer = self.printers.get(self.printer).cloned();
        match (&app.services.print, printer) {
            (Some(host), Some(printer)) => {
                let job = Job {
                    printer: printer.name.clone(),
                    title: name.trim_end_matches(".pdf").to_string(),
                    pdf: pdf.as_ref().clone(),
                    copies: self.copies.clamp(1, MAX_COPIES),
                    pages: (!self.all_pages).then(|| self.range.split_whitespace().collect::<String>()),
                    two_sided: self.two_sided,
                    short_edge: self.two_sided && self.short_edge,
                    color: self.color,
                    paper: self.chosen_paper().name(),
                };
                // What the range picks is what prints, not the whole print (#2431).
                let chosen = if self.all_pages { pages } else { pages_in_range(&self.range, pages) };
                let said = crate::i18n::fmt(&printing_said(chosen, pages, cut), &[("printer", &printer.label)]);
                let submit = host.submit.clone();
                app.print_job = Some(Sending { answer: background("print-job", move || submit(job)), said });
                self.sent = true;
                Ok(None)
            }
            _ => {
                if let Some(open_file) = &app.services.open_file {
                    open_file(&name, pdf)?;
                    return Ok(Some(crate::i18n::fmt(tl!("Opened {name} to print"), &[("name", &name)])));
                }
                if let Some(download) = &app.services.download {
                    download(&name, pdf)?;
                    return Ok(Some(crate::i18n::fmt(tl!("Downloaded {name}: open it to print"), &[("name", &name)])));
                }
                Err(tl!("Printing isn't available here: use Save as PDF instead.").to_string())
            }
        }
    }
}

/// `request` with the calendar style the dialog shows (`month`), when it prints the calendar.
fn styled(request: &Request, month: Option<bool>) -> Request {
    let mut r = request.clone();
    if let (What::Calendar { from, to, .. }, Some(month)) = (r.what, month) {
        r.what = What::Calendar { from, to, style: Some(if month { CalendarStyle::Month } else { CalendarStyle::Agenda }) };
    }
    r
}

/// The pictures from the web the window already has, for the messages of `request` whose
/// pictures the owner has let show: they print as the reading pane shows them (#2264). Nothing is
/// fetched to print.
fn shown_pictures(app: &MailApp, request: &mut Request) {
    use crate::reading::{Access, remote};
    request.pictures_shown = request
        .ids
        .iter()
        .filter(|id| app.session.mailbox.message(**id).is_some_and(|m| remote::access(app, m) == Access::Allowed))
        .copied()
        .collect();
    let Some(ctx) = app.ctx.as_ref().filter(|_| !request.pictures_shown.is_empty()) else { return };
    let pictures = crate::reading::images::Pictures::of(ctx);
    let pictures = pictures.lock().unwrap_or_else(|e| e.into_inner());
    request.web_pictures = pictures.remote_ready().map(|(url, data)| (url.to_string(), data.clone())).collect();
}
