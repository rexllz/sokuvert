//! Settings. All are optional. The file has one `name = value` per line.

use crate::{Res, text::Color};
use std::{env, path::PathBuf, time::Duration};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Colors {
    pub background: Color,
    pub text: Color,
    /// Hints and the line between the two texts.
    pub muted: Color,
    /// The caret, and the note that something was copied.
    pub accent: Color,
}

const DARK: Colors = Colors {
    background: Color([30, 31, 34, 250]),
    text: Color([232, 232, 234, 255]),
    muted: Color([146, 148, 156, 255]),
    accent: Color([126, 176, 255, 255]),
};
const LIGHT: Colors = Colors {
    background: Color([252, 252, 253, 250]),
    text: Color([28, 29, 32, 255]),
    muted: Color([112, 115, 124, 255]),
    accent: Color([28, 98, 214, 255]),
};

#[derive(Clone, Debug, PartialEq)]
pub struct Config {
    colors: [Option<Color>; 4],
    dark: Option<bool>,
    pub font_size: f32,
    /// How long the model stays in memory after the last use.
    pub keep: Duration,
    pub threads: Option<usize>,
    pub model: PathBuf,
    /// The folder with the speech model for subtitles.
    pub speech: PathBuf,
    /// The sound output to write subtitles for, instead of the usual one.
    pub listen_to: Option<String>,
    /// The command to start instead of the panel if the selected text is neither Chinese nor English.
    pub other: Option<String>,
}

/// A folder from the XDG rules: the variable if it is set to a full path, otherwise the usual place at home.
fn folder(variable: &str, usual: &str) -> Res<PathBuf> {
    if let Some(path) = env::var_os(variable).map(PathBuf::from).filter(|p| p.is_absolute()) {
        return Ok(path.join("sokuvert"));
    }
    Ok(PathBuf::from(env::var_os("HOME").ok_or("HOME is not set")?)
        .join(usual)
        .join("sokuvert"))
}

fn color(text: &str) -> Option<Color> {
    let hex = text.strip_prefix('#').filter(|h| h.is_ascii())?;
    let part = |i: usize| u8::from_str_radix(hex.get(i..i + 2)?, 16).ok();
    match hex.len() {
        6 => Some(Color([part(0)?, part(2)?, part(4)?, 255])),
        8 => Some(Color([part(0)?, part(2)?, part(4)?, part(6)?])),
        _ => None,
    }
}

impl Config {
    fn standard() -> Res<Self> {
        Ok(Self {
            colors: [None; 4],
            dark: None,
            font_size: 15.0,
            keep: Duration::from_secs(15 * 60),
            threads: None,
            model: folder("XDG_DATA_HOME", ".local/share")?.join("rikai-0.5b-q4_k_m.gguf"),
            speech: folder("XDG_DATA_HOME", ".local/share")?.join("x-asr-zh-en"),
            listen_to: None,
            other: None,
        })
    }

    pub fn load() -> Res<Self> {
        let file = folder("XDG_CONFIG_HOME", ".config")?.join("config");
        let mut config = Self::standard()?;
        match std::fs::read_to_string(&file) {
            Ok(text) => config.read(&text).map_err(|e| format!("{}: {e}", file.display()))?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(format!("cannot read {}: {e}", file.display()).into()),
        }
        Ok(config)
    }

    fn read(&mut self, text: &str) -> Res<()> {
        for (n, line) in text.lines().enumerate() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let wrong = || format!("line {} is not a valid setting: {line}", n + 1);
            let (name, value) = line.split_once('=').ok_or_else(wrong)?;
            let (name, value) = (name.trim(), value.trim());
            let number = |low: f32, high: f32| {
                value
                    .parse::<f32>()
                    .ok()
                    .filter(|n| (low..=high).contains(n))
                    .ok_or_else(wrong)
            };
            match name {
                "background" => self.colors[0] = Some(color(value).ok_or_else(wrong)?),
                "text" => self.colors[1] = Some(color(value).ok_or_else(wrong)?),
                "muted" => self.colors[2] = Some(color(value).ok_or_else(wrong)?),
                "accent" => self.colors[3] = Some(color(value).ok_or_else(wrong)?),
                "theme" => {
                    self.dark = match value {
                        "dark" => Some(true),
                        "light" => Some(false),
                        "auto" => None,
                        _ => return Err(wrong().into()),
                    }
                }
                "font-size" => self.font_size = number(8.0, 40.0)?,
                "keep-minutes" => self.keep = Duration::from_secs_f32(number(0.0, 100_000.0)? * 60.0),
                "threads" => self.threads = Some(number(1.0, 256.0)? as usize),
                "model" => self.model = PathBuf::from(value),
                "listen-to" => self.listen_to = Some(value.into()).filter(|v: &String| !v.is_empty()),
                "other" => self.other = Some(value.into()).filter(|v: &String| !v.is_empty()),
                _ => return Err(wrong().into()),
            }
        }
        Ok(())
    }

    /// The colors to use. `dark` is what the desktop prefers.
    pub fn colors(&self, dark: bool) -> Colors {
        let base = if self.dark.unwrap_or(dark) { DARK } else { LIGHT };
        let [background, text, muted, accent] = self.colors;
        Colors {
            background: background.unwrap_or(base.background),
            text: text.unwrap_or(base.text),
            muted: muted.unwrap_or(base.muted),
            accent: accent.unwrap_or(base.accent),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_settings_and_names_mistakes() {
        let mut c = Config::standard().unwrap();
        c.read("# mine\n\ntheme = light\naccent=#a9b665\n background = #282828f0\nkeep-minutes = 0.5\nfont-size=17\nother = a --b=c\nlisten-to = speakers")
            .unwrap();
        assert_eq!(c.colors(true).accent, Color([0xa9, 0xb6, 0x65, 255]));
        assert_eq!(c.colors(true).background, Color([0x28, 0x28, 0x28, 0xf0]));
        assert_eq!(c.colors(true).text, LIGHT.text);
        assert_eq!((c.keep, c.font_size), (Duration::from_secs(30), 17.0));
        assert_eq!(c.other.as_deref(), Some("a --b=c"));
        assert_eq!(c.listen_to.as_deref(), Some("speakers"));
        for wrong in [
            "text = blue",
            "accent = #12é45",
            "theme",
            "font-size = 900",
            "speed = 3",
            "keep-minutes = NaN",
        ] {
            let error = c.read(&format!("\n{wrong}")).unwrap_err().to_string();
            assert!(error.contains("line 2") && error.contains(wrong), "{error}");
        }
    }
}
