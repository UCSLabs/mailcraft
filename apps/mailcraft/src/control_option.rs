// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! The port of the control channel, as `--control` or `MAILCRAFT_CONTROL_PORT` gives it.

/// The option on the command line, and the variable that does the same.
pub const OPTION: &str = "--control";
pub const VARIABLE: &str = "MAILCRAFT_CONTROL_PORT";

/// The port asked for, or what was given without a port number: the channel is then off, and the
/// window says why.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Control {
    pub port: Option<u16>,
    pub unread: Option<&'static str>,
}

impl Control {
    /// What the variable says; not set, or set to nothing, it asks for nothing.
    pub fn from_variable(value: Option<&str>) -> Control {
        match value.map(str::trim).filter(|v| !v.is_empty()) {
            Some(value) => Control::read(Some(value), VARIABLE),
            None => Control::default(),
        }
    }

    /// What follows `--control`, which goes before the variable. The next option isn't its value:
    /// it stays in `rest`, to be read as itself.
    pub fn from_option<I: Iterator<Item = String>>(rest: &mut std::iter::Peekable<I>) -> Control {
        Control::read(rest.next_if(|next| !next.starts_with("--")).as_deref(), OPTION)
    }

    fn read(value: Option<&str>, given: &'static str) -> Control {
        let port = value.and_then(|v| v.trim().parse().ok());
        Control { port, unread: port.is_none().then_some(given) }
    }
}

#[cfg(test)]
#[path = "control_option_tests.rs"]
mod tests;
