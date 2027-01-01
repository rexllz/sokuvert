//! Settings. All are optional. The file has one `name = value` per line.

use crate::shortcuts::{self, Choice, Shortcut};
use crate::{Res, text::Color};
use sokuvert_engine::{FEW, Language, MANY, Source};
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
    /// How long subtitles stay when nothing new is said, and how long they listen when nothing is to be heard.
    pub captions_hide: Duration,
    pub captions_end: Duration,
    /// Whether an icon appears next to selected text.
    pub icon: bool,
    /// How long it stays when nobody points at it.
    pub icon_hide: Duration,
    /// For the desktop. They count when `sokuvert set` hands them over.
    pub shortcuts: Choice,
    pub threads: Option<usize>,
    pub model: PathBuf,
    /// Languages with Latin letters that the reader meets often. They are recognized in shorter texts.
    pub languages: Vec<Language>,
    /// What everything is translated into, and what that language itself is translated into.
    pub into: [Language; 2],
    /// The folder with the speech model for subtitles.
    pub speech: PathBuf,
    /// The folder with the speech model for Japanese and Korean.
    pub other_speech: PathBuf,
    /// The sound output to write subtitles for, instead of the usual one.
    pub listen_to: Option<String>,
}

/// A folder from the XDG rules: the variable if it is set to a full path, otherwise the usual place at home.
pub fn folder(variable: &str, usual: &str) -> Res<PathBuf> {
    if let Some(path) = env::var_os(variable).map(PathBuf::from).filter(|p| p.is_absolute()) {
        return Ok(path.join("sokuvert"));
    }
    Ok(PathBuf::from(env::var_os("HOME").ok_or("HOME is not set")?)
        .join(usual)
        .join("sokuvert"))
}

/// Where `sokuvert language` writes down the choice. The settings themselves belong to the user.
pub fn choice() -> Res<PathBuf> {
    Ok(folder("XDG_DATA_HOME", ".local/share")?.join("languages"))
}

/// The language of the desktop, if it is one to translate into.
pub fn usual() -> Language {
    ["LC_ALL", "LC_MESSAGES", "LANG"]
        .iter()
        .filter_map(|name| env::var(name).ok())
        .find(|value| !value.is_empty())
        .and_then(|value| Language::from_code(value.get(..2)?))
        .filter(|l| l.can_be_shown())
        .unwrap_or(Language::English)
}

/// Where a text comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Origin {
    Selection,
    Field,
}

/// The two languages to translate into. Without a wish for the second one it is English, or Chinese for English.
pub fn readers(first: Language, second: Option<Language>) -> [Language; 2] {
    let usual = if first == Language::English {
        Language::Chinese
    } else {
        Language::English
    };
    [first, second.filter(|&s| s != first).unwrap_or(usual)]
}

/// Reads one or two codes of languages that can be translated into.
pub fn read_readers<'a>(codes: impl IntoIterator<Item = &'a str>) -> Result<[Language; 2], String> {
    let mut languages = Vec::new();
    for code in codes {
        let language = Language::from_code(code).ok_or(format!("unknown language: {code}. See: sokuvert language"))?;
        if !language.can_be_shown() {
            return Err(format!(
                "{} cannot be shown yet, so it cannot be translated into",
                language.name()
            ));
        }
        languages.push(language);
    }
    match languages[..] {
        [first] => Ok(readers(first, None)),
        [first, second] if first != second => Ok([first, second]),
        _ => Err("give one language, or two different ones".into()),
    }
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
    pub fn standard() -> Res<Self> {
        Ok(Self {
            colors: [None; 4],
            dark: None,
            font_size: 15.0,
            keep: Duration::from_secs(15 * 60),
            captions_hide: Duration::from_secs(5),
            captions_end: Duration::from_secs(15 * 60),
            icon: false,
            icon_hide: Duration::from_secs(4),
            shortcuts: [None; 3],
            threads: None,
            model: folder("XDG_DATA_HOME", ".local/share")?.join("hy-mt3-1.8b-2bit.gguf"),
            languages: Vec::new(),
            into: readers(usual(), None),
            speech: folder("XDG_DATA_HOME", ".local/share")?.join("x-asr-zh-en"),
            other_speech: folder("XDG_DATA_HOME", ".local/share")?.join("sense-voice"),
            listen_to: None,
        })
    }

    pub fn load() -> Res<Self> {
        let mut config = Self::standard()?;
        for file in [
            choice()?,
            crate::settings::file()?,
            folder("XDG_CONFIG_HOME", ".config")?.join("config"),
        ] {
            match std::fs::read_to_string(&file) {
                Ok(text) => config.read(&text).map_err(|e| format!("{}: {e}", file.display()))?,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => return Err(format!("cannot read {}: {e}", file.display()).into()),
            }
        }
        Ok(config)
    }

    /// What to translate `text` into.
    pub fn target(&self, text: &str, from: Origin) -> Language {
        // For most readers English is the best guess for a few words in Latin letters, but not for those who know it. They
        // select other languages, and type their own.
        let enough = match (self.into[0], from) {
            (Language::English, Origin::Selection) => 1,
            (Language::English, Origin::Field) => FEW,
            _ => MANY,
        };
        let expected = [&self.languages[..], &self.into].concat();
        Language::target(Language::of(text, &expected, enough), self.into)
    }

    /// What to translate something into that was said. `language` is its code if it is neither Chinese nor English.
    pub fn target_of_speech(&self, text: &str, language: Option<&str>) -> Language {
        let other = language.and_then(Language::from_code);
        let from = other.unwrap_or(match Language::of(text, &[], MANY) {
            Source::Known(Language::Chinese) => Language::Chinese,
            _ => Language::English, // The quick speech model knows only these two, whatever its words look like.
        });
        Language::target(Source::Known(from), self.into)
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
                "captions-hide-seconds" => self.captions_hide = Duration::from_secs_f32(number(1.0, 3600.0)?),
                "captions-end-minutes" => self.captions_end = Duration::from_secs_f32(number(1.0, 100_000.0)? * 60.0),
                "icon" => {
                    self.icon = match value {
                        "on" => true,
                        "off" => false,
                        _ => return Err(wrong().into()),
                    }
                }
                "icon-hide-seconds" => self.icon_hide = Duration::from_secs_f32(number(1.0, 3600.0)?),
                "threads" => self.threads = Some(number(1.0, 256.0)? as usize),
                "model" => self.model = PathBuf::from(value),
                "listen-to" => self.listen_to = Some(value.into()).filter(|v: &String| !v.is_empty()),
                "languages" => {
                    let codes = value.split_whitespace().map(Language::from_code);
                    self.languages = codes.collect::<Option<_>>().ok_or_else(wrong)?;
                }
                "into" => self.into = read_readers(value.split_whitespace()).map_err(|_| wrong())?,
                _ => {
                    let place = shortcuts::ALL.iter().position(|a| a.0 == name).ok_or_else(wrong)?;
                    self.shortcuts[place] = Some(Shortcut::parse(value).ok_or_else(wrong)?);
                }
            }
        }
        Ok(())
    }

    /// Whether `name` can have this value.
    pub fn check(name: &str, value: &str) -> Res<()> {
        let wrong = || format!("{name} cannot be: {value}. See: sokuvert set");
        if value.trim().is_empty() || value.contains(char::is_control) {
            return Err(wrong().into());
        }
        Self::standard()?
            .read(&format!("{name} = {value}"))
            .map_err(|_| wrong().into())
    }

    /// The value of a setting as it is written in the file, or a remark in brackets if there is none.
    pub fn value(&self, name: &str) -> String {
        let minutes = |d: Duration| (d.as_secs_f32() / 60.0).to_string();
        let color = |i: usize| match self.colors[i] {
            Some(Color(c)) => c.iter().fold("#".into(), |all, part| format!("{all}{part:02x}")),
            None => "(from the theme)".into(),
        };
        match name {
            "background" => color(0),
            "text" => color(1),
            "muted" => color(2),
            "accent" => color(3),
            "theme" => self.dark.map_or("auto", |d| if d { "dark" } else { "light" }).into(),
            "font-size" => self.font_size.to_string(),
            "keep-minutes" => minutes(self.keep),
            "captions-hide-seconds" => self.captions_hide.as_secs_f32().to_string(),
            "captions-end-minutes" => minutes(self.captions_end),
            "icon" => if self.icon { "on" } else { "off" }.into(),
            "icon-hide-seconds" => self.icon_hide.as_secs_f32().to_string(),
            "threads" => self.threads.map_or("(three quarters of all)".into(), |n| n.to_string()),
            "model" => self.model.display().to_string(),
            "listen-to" => self.listen_to.clone().unwrap_or("(the usual one)".into()),
            "languages" if self.languages.is_empty() => "(none)".into(),
            "languages" => self.languages.iter().map(|l| l.code()).collect::<Vec<_>>().join(" "),
            _ => {
                let place = shortcuts::ALL.iter().position(|a| a.0 == name);
                let shortcut = place.and_then(|i| self.shortcuts[i]);
                shortcut.map_or("(none)".into(), |s| s.to_string())
            }
        }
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
    fn every_text_finds_its_language() {
        use Language::*;
        let mut c = Config::standard().unwrap();
        c.read("into = zh").unwrap();
        for (text, to) in [
            ("Where is this shop?", Chinese),
            ("这家店在哪里？", English),
            ("この店はどこですか", Chinese),
            ("ร้านนี้อยู่ที่ไหน", Chinese),
        ] {
            assert_eq!(c.target(text, Origin::Selection), to, "{text}");
        }
        c.read("into = en fr").unwrap();
        assert_eq!(c.target("Où est ce magasin ?", Origin::Field), English);
        assert_eq!(c.target("Where is this shop?", Origin::Field), French);
        // Those who read English want to see it for a few foreign words too, and may type it a few words at a time.
        c.read("into = en").unwrap();
        for (text, selected, typed) in [
            ("Wo ist der nächste Bahnhof?", English, English),
            ("Bahnhof", English, Chinese),
            ("Guten Morgen", English, Chinese),
            ("Dov'è la stazione?", English, English),
            ("Where is this shop?", Chinese, Chinese),
            ("42", Chinese, Chinese),
        ] {
            let both = [Origin::Selection, Origin::Field].map(|f| c.target(text, f));
            assert_eq!(both, [selected, typed], "{text}");
        }
        // Their own language is known in short texts without a setting.
        c.read("into = de").unwrap();
        assert_eq!(c.target("Wo ist der Bahnhof?", Origin::Selection), English);
        assert_eq!(c.target("Where is the station?", Origin::Selection), German);
    }

    #[test]
    fn languages_have_codes_and_names() {
        use Language::*;
        for codes in [["de", "fr"], ["DE", "French"], ["de-AT", "fr_CA"]] {
            assert_eq!(read_readers(codes).unwrap(), [German, French], "{codes:?}");
        }
        assert_eq!(read_readers(["en"]).unwrap(), [English, Chinese]);
        for codes in [&["xx"][..], &["ar"], &["de", "de"], &[], &["de", "fr", "it"]] {
            assert!(read_readers(codes.iter().copied()).is_err(), "{codes:?}");
        }
    }

    #[test]
    fn speech_is_taken_for_what_the_model_heard() {
        use Language::*;
        let mut c = Config::standard().unwrap();
        c.read("into = zh").unwrap();
        for (text, language, to) in [
            ("了解。", Some("ja"), Chinese),
            ("了解。", None, English),
            ("Je ne sais pas du tout ce que tu veux dire.", None, Chinese),
        ] {
            assert_eq!(c.target_of_speech(text, language), to, "{text}");
        }
    }

    #[test]
    fn reads_settings_and_names_mistakes() {
        let mut c = Config::standard().unwrap();
        c.read("# mine\n\ntheme = light\naccent=#a9b665\n background = #282828f0\nkeep-minutes = 0.5\nfont-size=17\nlisten-to = speakers")
            .unwrap();
        assert_eq!(c.colors(true).accent, Color([0xa9, 0xb6, 0x65, 255]));
        assert_eq!(c.colors(true).background, Color([0x28, 0x28, 0x28, 0xf0]));
        assert_eq!(c.colors(true).text, LIGHT.text);
        assert_eq!((c.keep, c.font_size), (Duration::from_secs(30), 17.0));
        assert_eq!(c.listen_to.as_deref(), Some("speakers"));
        for wrong in [
            "text = blue",
            "accent = #12é45",
            "theme",
            "font-size = 900",
            "speed = 3",
            "keep-minutes = NaN",
            "languages = ja klingon",
            "into = ar",
            "into = de de",
            "into =",
        ] {
            let error = c.read(&format!("\n{wrong}")).unwrap_err().to_string();
            assert!(error.contains("line 2") && error.contains(wrong), "{error}");
        }
    }
}
