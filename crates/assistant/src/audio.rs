// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! A recording as the WAV file transcribers take: one channel, 16 kHz, 16 bits.

/// Samples a second of what is sent. Speech models work at this rate, and a minute is 1.9 MB.
pub const RATE: u32 = 16_000;
/// The longest recording, in seconds.
pub const LONGEST: u32 = 120;
/// Below this peak (of 1.0) there is no voice in a recording. Transcribers make words up for
/// silence, so silence is never sent.
const SILENCE: f32 = 0.01;

/// `samples` (`channels` interleaved, `rate` a second, -1.0 to 1.0) as a WAV file; `None` when
/// it is silent or shorter than a word.
pub fn wav(samples: &[f32], rate: u32, channels: u16) -> Option<Vec<u8>> {
    let channels = usize::from(channels.max(1));
    if rate == 0 {
        return None;
    }
    let mono: Vec<f32> = samples
        .chunks_exact(channels)
        .map(|frame| frame.iter().map(|s| if s.is_finite() { *s } else { 0.0 }).sum::<f32>() / channels as f32)
        .take(rate as usize * LONGEST as usize)
        .collect();
    let peak = mono.iter().fold(0.0f32, |most, s| most.max(s.abs()));
    if peak < SILENCE || mono.len() < rate as usize / 5 {
        return None;
    }
    // Each sample sent is the mean of the ones recorded in its time, which also keeps what is too
    // high for the lower rate from folding back; a slower microphone's are repeated.
    let step = f64::from(rate) / f64::from(RATE);
    let count = (mono.len() as f64 / step) as usize;
    let mut data = Vec::with_capacity(44 + count * 2);
    let bytes = (count * 2) as u32;
    data.extend_from_slice(b"RIFF");
    data.extend_from_slice(&(36 + bytes).to_le_bytes());
    data.extend_from_slice(b"WAVEfmt ");
    data.extend_from_slice(&16u32.to_le_bytes());
    data.extend_from_slice(&1u16.to_le_bytes());
    data.extend_from_slice(&1u16.to_le_bytes());
    data.extend_from_slice(&RATE.to_le_bytes());
    data.extend_from_slice(&(RATE * 2).to_le_bytes());
    data.extend_from_slice(&2u16.to_le_bytes());
    data.extend_from_slice(&16u16.to_le_bytes());
    data.extend_from_slice(b"data");
    data.extend_from_slice(&bytes.to_le_bytes());
    for i in 0..count {
        let from = (i as f64 * step) as usize;
        let to = (((i + 1) as f64 * step) as usize).max(from + 1).min(mono.len());
        let span = mono.get(from..to).unwrap_or_default();
        let mean = if span.is_empty() { 0.0 } else { span.iter().sum::<f32>() / span.len() as f32 };
        data.extend_from_slice(&((mean.clamp(-1.0, 1.0) * f32::from(i16::MAX)) as i16).to_le_bytes());
    }
    Some(data)
}
