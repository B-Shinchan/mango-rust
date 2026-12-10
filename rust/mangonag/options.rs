use std::{
    io::{self, Read},
    time::Duration,
};

use smithay_client_toolkit::shell::wlr_layer::{Anchor, Layer};

pub(super) const HELP: &str = "Usage: mangonag [options]
  -m, --message TEXT                  Message to display
  -l, --detailed-message              Append lines from standard input
  -t, --type error|warning|info        Color preset
  -e, --edge top|bottom                Output edge
  -y, --layer overlay|top|bottom       Layer to display on
  -o, --output NAME                    Output to display on
  -f, --font FONT                      Pango font description
  -s, --dismiss-button TEXT            Dismiss button label
  -b, --button TEXT [COMMAND]          Run a command in a terminal
  -B, --button-no-terminal TEXT [COMMAND]
  -z, --button-dismiss TEXT [COMMAND]  Run in a terminal and dismiss
  -Z, --button-dismiss-no-terminal TEXT [COMMAND]
  -T, --timeout MS                     Dismiss after MS (0 keeps the bar open)
  -h, --help";

pub(super) struct Button {
    pub text: String,
    pub command: Option<String>,
    pub terminal: bool,
    pub dismiss: bool,
}

pub(super) struct Options {
    pub text: String,
    pub font: String,
    pub output: Option<String>,
    pub layer: Layer,
    pub anchor: Anchor,
    pub buttons: Vec<Button>,
    pub timeout: Option<Duration>,
    pub palette: [u32; 5],
}

impl Options {
    pub fn parse(args: impl IntoIterator<Item = String>) -> Result<Option<Self>, String> {
        let mut options = Self {
            text: String::new(),
            font: "monospace 13".into(),
            output: None,
            layer: Layer::Top,
            anchor: Anchor::TOP | Anchor::LEFT | Anchor::RIGHT,
            buttons: Vec::new(),
            timeout: None,
            palette: [0x201b14, 0xe1d1b6, 0x3a332a, 0xef2929, 0xef2929],
        };
        let mut dismiss = "X".to_owned();
        let mut detailed = false;
        let mut args = args.into_iter().peekable();
        while let Some(arg) = args.next() {
            let (flag, inline_value) = if arg.starts_with("--") {
                arg.split_once('=')
                    .map_or((arg.as_str(), None), |(flag, value)| (flag, Some(value)))
            } else if arg.len() > 2
                && arg.starts_with('-')
                && arg.as_bytes()[1].is_ascii_alphabetic()
            {
                (&arg[..2], Some(&arg[2..]))
            } else {
                (arg.as_str(), None)
            };
            let mut value = || {
                inline_value
                    .map(str::to_owned)
                    .or_else(|| args.next())
                    .ok_or_else(|| format!("{flag} requires a value"))
            };
            match flag {
                "-h" | "--help" => return Ok(None),
                "-m" | "--message" => options.text = value()?,
                "-l" | "--detailed-message" => detailed = true,
                "-f" | "--font" => options.font = value()?,
                "-s" | "--dismiss-button" => dismiss = value()?,
                "-o" | "--output" => options.output = Some(value()?),
                "-e" | "--edge" => {
                    let edge = match value()?.as_str() {
                        "top" => Anchor::TOP,
                        "bottom" => Anchor::BOTTOM,
                        edge => return Err(format!("unknown edge {edge}")),
                    };
                    options.anchor = edge | Anchor::LEFT | Anchor::RIGHT;
                }
                "-y" | "--layer" => {
                    options.layer = match value()?.as_str() {
                        "overlay" => Layer::Overlay,
                        "top" => Layer::Top,
                        "bottom" => Layer::Bottom,
                        layer => return Err(format!("unknown layer {layer}")),
                    };
                }
                "-t" | "--type" => {
                    options.palette = match value()?.as_str() {
                        "warning" => [0xffa800, 0x000000, 0xffc100, 0xab7100, 0xab7100],
                        "info" => [0x323232, 0xffffff, 0x333333, 0x222222, 0x444444],
                        "error" => [0x201b14, 0xe1d1b6, 0x3a332a, 0xef2929, 0xef2929],
                        severity => return Err(format!("unknown notification type {severity}")),
                    };
                }
                "-T" | "--timeout" => {
                    let duration: u64 = value()?
                        .parse()
                        .map_err(|_| "invalid timeout in milliseconds")?;
                    options.timeout = (duration != 0).then(|| Duration::from_millis(duration));
                }
                "-b"
                | "--button"
                | "-B"
                | "--button-no-terminal"
                | "-z"
                | "--button-dismiss"
                | "-Z"
                | "--button-dismiss-no-terminal" => {
                    let text = value()?;
                    let command = args.next_if(|arg| !arg.starts_with('-'));
                    let terminal = matches!(flag, "-b" | "--button" | "-z" | "--button-dismiss");
                    let dismiss = command.is_none()
                        || matches!(
                            flag,
                            "-z" | "--button-dismiss" | "-Z" | "--button-dismiss-no-terminal"
                        );
                    options.buttons.push(Button {
                        text,
                        command,
                        terminal,
                        dismiss,
                    });
                }
                flag => return Err(format!("unknown option {flag}")),
            }
        }
        if detailed {
            let mut details = String::new();
            io::stdin()
                .read_to_string(&mut details)
                .map_err(|err| err.to_string())?;
            if !details.is_empty() {
                if !options.text.is_empty() {
                    options.text.push('\n');
                }
                options.text.push_str(details.trim_end_matches('\n'));
            }
        }
        options.text = plain_text(&options.text);
        let line_count = options.text.split('\n').count();
        if line_count > 4 {
            options.text = options
                .text
                .split('\n')
                .take(3)
                .collect::<Vec<_>>()
                .join("\n");
            options
                .text
                .push_str(&format!("\n… (+{} more)", line_count - 3));
        }
        if !dismiss.is_empty() {
            options.buttons.push(Button {
                text: dismiss,
                command: None,
                terminal: false,
                dismiss: true,
            });
        }
        Ok(Some(options))
    }
}

fn plain_text(input: &str) -> String {
    let mut chars = input.chars().peekable();
    let mut text = String::with_capacity(input.len());
    while let Some(ch) = chars.next() {
        if ch == '\u{1b}' && chars.next_if_eq(&'[').is_some() {
            while chars.next_if(|c| (' '..='?').contains(c)).is_some() {}
            chars.next_if(|c| ('@'..='~').contains(c));
        } else if ch == '\n' || ch == '\t' || !ch.is_control() {
            text.push(ch);
        }
    }
    text
}
