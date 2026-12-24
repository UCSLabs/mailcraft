// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! The desktop's part of the assistant: HTTPS to the provider the owner chose, the microphone,
//! and the thread a request is carried out on. What it asks of the window goes there as an
//! agent's requests, allowed nothing in advance.

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use mailcraft_assistant::{Answer, Backend, Call, Event, Failure, Listener, PlanLine, Secret, Transport, audio, take_turn, turn};
use mailcraft_net::https;
use mailcraft_ui_egui::ControlRequest;
use mailcraft_ui_egui::assistant::{Host, Job, Recording, Said};
use serde_json::Value;

/// The most of an answer that is read.
const MOST_ANSWER: usize = 8 << 20;
/// How long a provider has to answer: a local model on a small computer thinks for a while.
const PATIENCE: Duration = Duration::from_secs(180);
/// How long the window has to answer: longer than it waits for its owner to answer a question.
const WINDOW: Duration = Duration::from_secs(75);

pub fn host(ctx: &egui::Context) -> Host {
    let (run_ctx, record_ctx, models_ctx) = (ctx.clone(), ctx.clone(), ctx.clone());
    Host {
        run: Box::new(move |job| {
            let ctx = run_ctx.clone();
            // (Without a thread the job is dropped, and the window says it stopped.)
            if let Err(e) = std::thread::Builder::new().name("assistant".into()).spawn(move || run(&job, &ctx)) {
                log::error!("couldn't start the assistant: {e}");
            }
        }),
        record: Some(Box::new(move || Box::new(Microphone::start(&record_ctx)))),
        models: Box::new(move |to| super::background(&models_ctx, "assistant models", move || turn::models(&Net, &to))),
    }
}

/// HTTPS as every connection of MailCraft's: the system's verifier, no redirect, nothing logged.
struct Net;

impl Transport for Net {
    fn pause(&self, time: Duration) {
        std::thread::sleep(time);
    }
    fn send(&self, call: &Call) -> Result<Answer, String> {
        // (Overwritten once it is sent, as the key itself.)
        let bearer = Secret::new(format!("Bearer {}", call.key.as_str()));
        let mut fields = vec![("Accept", "application/json")];
        if !call.key.as_str().is_empty() {
            // (A key with a line break in it would write a header of its own.)
            if !call.key.as_str().chars().all(|c| c.is_ascii_graphic()) {
                return Ok(Answer { status: 401, ..Answer::default() });
            }
            fields.push(("Authorization", bearer.as_str()));
        }
        if !call.content_type.is_empty() {
            fields.push(("Content-Type", &call.content_type));
        }
        let request =
            https::Request { method: call.method, url: &call.url, fields: &fields, body: &call.body, max_response: MOST_ANSWER, trusted: "" };
        let r = https::send_with(&request, PATIENCE).map_err(|e| super::in_window_language(&e))?;
        Ok(Answer { status: r.status, body: r.body, retry_after: r.retry_after.and_then(|s| s.trim().parse().ok()) })
    }
}

/// The window, as an agent reaches it.
struct Window<'a> {
    requests: &'a Sender<ControlRequest>,
    ctx: &'a egui::Context,
    stop: &'a AtomicBool,
}

impl Backend for Window<'_> {
    fn call(&mut self, method: &str, params: Value) -> Result<Value, String> {
        let (request, reply) = ControlRequest::new(method, params);
        self.requests.send(request.from_agent(Vec::new())).map_err(|_| "the window has closed".to_string())?;
        self.ctx.request_repaint();
        let until = Instant::now() + WINDOW;
        loop {
            match reply.recv_timeout(Duration::from_millis(200)) {
                Ok(mut v) if v["ok"] == true => return Ok(v["result"].take()),
                Ok(v) => return Err(v["error"].as_str().unwrap_or("the command failed").to_string()),
                Err(RecvTimeoutError::Disconnected) => return Err("the window didn't answer".into()),
                Err(RecvTimeoutError::Timeout) if self.stop.load(Ordering::Relaxed) => return Err("the owner stopped this".into()),
                Err(RecvTimeoutError::Timeout) if Instant::now() > until => return Err("the window didn't answer in time".into()),
                Err(RecvTimeoutError::Timeout) => {}
            }
        }
    }
    fn has_ui(&self) -> bool {
        true
    }
    fn describe(&self) -> String {
        "the window's own assistant".into()
    }
}

/// The owner, at the panel.
struct Panel<'a> {
    job: &'a Job,
    ctx: &'a egui::Context,
}

impl Listener for Panel<'_> {
    fn tell(&self, event: Event) {
        let _ = self.job.events.send(event);
        self.ctx.request_repaint();
    }
    fn agree(&self, plan: Vec<PlanLine>) -> bool {
        self.tell(Event::Plan(plan));
        // As long as it takes: Stop, or a window that has closed, is a no.
        loop {
            match self.job.answers.recv_timeout(Duration::from_millis(200)) {
                Ok(yes) => return yes,
                Err(RecvTimeoutError::Timeout) if !self.job.stop.load(Ordering::Relaxed) => {}
                Err(_) => return false,
            }
        }
    }
}

fn run(job: &Job, ctx: &egui::Context) {
    let panel = Panel { job, ctx };
    let work = || -> Result<String, Failure> {
        let said = match &job.said {
            Said::Text(text) => text.clone(),
            Said::Voice(wav) => {
                let text = turn::transcribe(&Net, &job.to, wav, &job.stop)?;
                panel.tell(Event::Heard(text.clone()));
                text
            }
        };
        let mut window = Window { requests: &job.requests, ctx, stop: &job.stop };
        let mut history = job.history.lock().unwrap_or_else(|e| e.into_inner());
        take_turn(&Net, &job.to, &mut window, &mut history, &job.context, &said, &job.stop, &panel)
    };
    match work() {
        Ok(text) => panel.tell(Event::Reply(text)),
        Err(why) => panel.tell(Event::Failed(why)),
    }
}

/// What the microphone's own thread and the window share.
#[derive(Default)]
struct Heard {
    samples: Mutex<Vec<f32>>,
    /// The loudest of the last moments, as the bits of an `f32`.
    level: AtomicU32,
    trouble: Mutex<Option<String>>,
    over: AtomicBool,
}

/// A recording: the system's default microphone, on a thread of its own (it may take a moment to
/// open, and on some systems what stands for it can't leave the thread that opened it).
struct Microphone {
    heard: Arc<Heard>,
    done: Option<Receiver<Option<Vec<u8>>>>,
}

impl Microphone {
    fn start(ctx: &egui::Context) -> Self {
        let heard = Arc::new(Heard::default());
        let (tx, done) = channel();
        let (theirs, wake) = (heard.clone(), ctx.clone());
        let spawned = std::thread::Builder::new().name("microphone".into()).spawn(move || {
            match listen(&theirs) {
                Ok(wav) => {
                    let _ = tx.send(wav);
                }
                Err(why) => *theirs.trouble.lock().unwrap_or_else(|e| e.into_inner()) = Some(why),
            }
            wake.request_repaint();
        });
        if let Err(e) = spawned {
            *heard.trouble.lock().unwrap_or_else(|p| p.into_inner()) = Some(e.to_string());
        }
        Microphone { heard, done: Some(done) }
    }
}

impl Drop for Microphone {
    /// Cancelled, or the panel closed: the microphone is let go of.
    fn drop(&mut self) {
        self.heard.over.store(true, Ordering::Relaxed);
    }
}

impl Recording for Microphone {
    fn level(&self) -> f32 {
        f32::from_bits(self.heard.level.load(Ordering::Relaxed))
    }
    fn trouble(&self) -> Option<String> {
        self.heard.trouble.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }
    fn finish(mut self: Box<Self>) -> Receiver<Option<Vec<u8>>> {
        // (Dropped at the end of this, which ends the recording.)
        self.done.take().unwrap_or_else(|| channel().1)
    }
}

/// Record until the window says it is over.
fn listen(heard: &Arc<Heard>) -> Result<Option<Vec<u8>>, String> {
    use cpal::SampleFormat as F;
    use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
    let device = cpal::default_host().default_input_device().ok_or("no microphone was found")?;
    let config = device.default_input_config().map_err(|e| e.to_string())?;
    let (rate, channels) = (config.sample_rate(), config.channels());
    let most = rate as usize * usize::from(channels.max(1)) * audio::LONGEST as usize;
    let stream = match config.sample_format() {
        F::I8 => stream::<i8>(&device, config.into(), heard, most),
        F::U8 => stream::<u8>(&device, config.into(), heard, most),
        F::I16 => stream::<i16>(&device, config.into(), heard, most),
        F::U16 => stream::<u16>(&device, config.into(), heard, most),
        F::I32 => stream::<i32>(&device, config.into(), heard, most),
        F::F32 => stream::<f32>(&device, config.into(), heard, most),
        other => return Err(format!("its sound is in a form MailCraft doesn't read ({other})")),
    }
    .map_err(|e| e.to_string())?;
    stream.play().map_err(|e| e.to_string())?;
    // (Full after the longest: what was said until then is kept until the owner clicks Done.)
    while !heard.over.load(Ordering::Relaxed) {
        if heard.trouble.lock().unwrap_or_else(|e| e.into_inner()).is_some() {
            return Ok(None);
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    drop(stream);
    let samples = std::mem::take(&mut *heard.samples.lock().unwrap_or_else(|e| e.into_inner()));
    Ok(audio::wav(&samples, rate, channels))
}

fn stream<T>(device: &cpal::Device, config: cpal::StreamConfig, heard: &Arc<Heard>, most: usize) -> Result<cpal::Stream, cpal::Error>
where
    T: cpal::SizedSample,
    f32: cpal::FromSample<T>,
{
    use cpal::Sample as _;
    use cpal::traits::DeviceTrait;
    let (into, broken) = (heard.clone(), heard.clone());
    device.build_input_stream(
        config,
        move |data: &[T], _: &cpal::InputCallbackInfo| {
            let mut kept = into.samples.lock().unwrap_or_else(|e| e.into_inner());
            let mut peak = 0.0f32;
            for s in data {
                let s = f32::from_sample(*s);
                peak = peak.max(s.abs());
                if kept.len() < most {
                    kept.push(s);
                }
            }
            into.level.store(peak.to_bits(), Ordering::Relaxed);
        },
        move |e: cpal::Error| {
            use cpal::ErrorKind as K;
            // (Another device taken, a moment missed: the recording goes on.)
            if !matches!(e.kind(), K::DeviceChanged | K::Xrun | K::RealtimeDenied) {
                *broken.trouble.lock().unwrap_or_else(|p| p.into_inner()) = Some(e.to_string());
            }
        },
        None,
    )
}

#[cfg(test)]
#[path = "assistant_host_tests.rs"]
mod assistant_host_tests;
