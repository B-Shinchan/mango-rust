use pango::{AttrColor, AttrInt, AttrList, Attribute, Style, Underline, Weight};

type Color = [u8; 3];

#[derive(Default)]
struct TextStyle {
    foreground: Option<Color>,
    background: Option<Color>,
    bold: bool,
    dim: bool,
    italic: bool,
    underline: bool,
}

const PALETTE: [u32; 16] = [
    0x262626, 0xde5959, 0x84d082, 0xe9b959, 0xe9b959, 0xd5a7e0, 0xa5de86, 0xe1d1b6, 0xc6c09c,
    0xf57474, 0xb3ec7b, 0xf1e69f, 0xa3c1e0, 0xcaacc6, 0xf1e69f, 0xf4f4f3,
];

pub(super) struct StyledText {
    pub text: String,
    pub attributes: AttrList,
}

impl StyledText {
    pub fn new(message: &str) -> Self {
        let mut result = Self {
            text: String::with_capacity(message.len()),
            attributes: AttrList::new(),
        };
        for mut line in message.split_inclusive('\n') {
            let mut style = TextStyle::default();
            let mut start = result.text.len();
            let mut line_start = true;
            while !line.is_empty() {
                if let Some(sequence) = line.strip_prefix("\u{1b}[")
                    && let Some(end) = sequence.find(|c| ('@'..='~').contains(&c))
                {
                    if sequence.as_bytes()[end] == b'm' {
                        style.emit(&result.attributes, start, result.text.len());
                        start = result.text.len();
                        style.apply(&sequence[..end]);
                    }
                    line = &sequence[end + 1..];
                    continue;
                }
                if line_start && let Some((tag, rest, color)) = log_tag(line) {
                    result.text.push_str(tag);
                    result
                        .text
                        .push_str(if rest.starts_with(':') { ":" } else { "" });
                    TextStyle {
                        foreground: Some(rgb(0x201b14)),
                        background: Some(color),
                        bold: true,
                        ..Default::default()
                    }
                    .emit(&result.attributes, start, result.text.len());
                    start = result.text.len();
                    line = rest.strip_prefix(':').unwrap_or(rest);
                    line_start = false;
                    continue;
                }
                let ch = line.chars().next().unwrap();
                line = &line[ch.len_utf8()..];
                if ch == '\n' || ch == '\t' || !ch.is_control() {
                    result.text.push(ch);
                }
                line_start = false;
            }
            style.emit(&result.attributes, start, result.text.len());
        }
        result
    }
}

fn log_tag(line: &str) -> Option<(&'static str, &str, Color)> {
    [
        ("[ERROR]", 0xef2929),
        ("[WARN]", 0xead96b),
        ("[INFO]", 0x729fcf),
        ("[DEBUG]", 0x8ae234),
    ]
    .into_iter()
    .find_map(|(tag, color)| line.strip_prefix(tag).map(|rest| (tag, rest, rgb(color))))
}

fn rgb(color: u32) -> Color {
    let [_, red, green, blue] = color.to_be_bytes();
    [red, green, blue]
}

fn palette(index: u8) -> Color {
    match index {
        0..=15 => rgb(PALETTE[usize::from(index)]),
        16..=231 => {
            let cube = index - 16;
            [cube / 36, (cube / 6) % 6, cube % 6].map(|n| if n == 0 { 0 } else { 55 + n * 40 })
        }
        _ => [8 + (index - 232) * 10; 3],
    }
}

impl TextStyle {
    fn apply(&mut self, parameters: &str) {
        let mut codes = parameters.split(';').map(|field| {
            if field.is_empty() {
                Some(0)
            } else {
                field.parse::<u8>().ok()
            }
        });
        while let Some(code) = codes.next() {
            match code {
                Some(0) => *self = Self::default(),
                Some(1) => self.bold = true,
                Some(2) => self.dim = true,
                Some(3) => self.italic = true,
                Some(4) => self.underline = true,
                Some(22) => {
                    self.bold = false;
                    self.dim = false;
                }
                Some(23) => self.italic = false,
                Some(24) => self.underline = false,
                Some(39) => self.foreground = None,
                Some(49) => self.background = None,
                Some(n @ 30..=37) => self.foreground = Some(palette(n - 30)),
                Some(n @ 90..=97) => self.foreground = Some(palette(8 + n - 90)),
                Some(n @ 40..=47) => self.background = Some(palette(n - 40)),
                Some(n @ 100..=107) => self.background = Some(palette(8 + n - 100)),
                Some(code @ (38 | 48)) => {
                    let color = match codes.next().flatten() {
                        Some(5) => codes.next().flatten().map(palette),
                        Some(2) => match (codes.next(), codes.next(), codes.next()) {
                            (Some(Some(r)), Some(Some(g)), Some(Some(b))) => Some([r, g, b]),
                            _ => None,
                        },
                        _ => None,
                    };
                    if let Some(color) = color {
                        if code == 38 {
                            self.foreground = Some(color);
                        } else {
                            self.background = Some(color);
                        }
                    }
                }
                _ => {}
            }
        }
    }

    fn emit(&self, list: &AttrList, start: usize, end: usize) {
        if start >= end {
            return;
        }
        let insert = |mut attr: Attribute| {
            attr.set_start_index(start.min(u32::MAX as usize) as u32);
            attr.set_end_index(end.min(u32::MAX as usize) as u32);
            list.insert(attr);
        };
        if let Some(color) = self.foreground {
            let [r, g, b] = color.map(|value| u16::from(value) * 257);
            insert(AttrColor::new_foreground(r, g, b).into());
        }
        if let Some(color) = self.background {
            let [r, g, b] = color.map(|value| u16::from(value) * 257);
            insert(AttrColor::new_background(r, g, b).into());
        }
        if self.bold {
            insert(AttrInt::new_weight(Weight::Bold).into());
        }
        if self.dim {
            insert(AttrInt::new_foreground_alpha(0x6000).into());
        }
        if self.italic {
            insert(AttrInt::new_style(Style::Italic).into());
        }
        if self.underline {
            insert(AttrInt::new_underline(Underline::Single).into());
        }
    }
}
