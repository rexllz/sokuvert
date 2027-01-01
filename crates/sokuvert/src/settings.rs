//! Shows and changes the settings from the command line.

use crate::{Res, config::Config, config::folder};
use std::io::{ErrorKind, Write};
use std::{fs, path::PathBuf};

/// What can be set, and what it means. `into` is missing, because `sokuvert language` sets it.
const ALL: [(&str, &str); 18] = [
    ("shortcut", "Keys that translate the selected text, such as: Alt+T"),
    ("shortcut-type", "Keys that open the field for typing"),
    ("shortcut-captions", "Keys that start and end subtitles"),
    (
        "icon",
        "on or off: show an icon next to selected text, and translate with a click on it",
    ),
    ("icon-hide-seconds", "Seconds until the icon goes away by itself"),
    ("keep-minutes", "Minutes without use until the background program ends"),
    (
        "captions-hide-seconds",
        "Seconds without speech until the subtitles hide. They come back by themselves",
    ),
    (
        "captions-end-minutes",
        "Minutes without any sound until the subtitles end",
    ),
    ("listen-to", "Sound output to write subtitles for"),
    (
        "languages",
        "Languages with Latin letters that you meet often, such as: fr es",
    ),
    ("theme", "dark, light or auto"),
    ("font-size", "Size of the text, 8 to 40"),
    ("background", "Color as #rrggbb or #rrggbbaa"),
    ("text", "Color"),
    ("muted", "Color of hints"),
    ("accent", "Color of the caret and of notes"),
    ("threads", "Processor cores to use"),
    ("model", "File with the translation model"),
];

/// Where the command writes. The file `config` belongs to the user, or to a program that makes it, and counts more.
pub fn file() -> Res<PathBuf> {
    Ok(folder("XDG_DATA_HOME", ".local/share")?.join("settings"))
}

fn is_about(line: &str, name: &str) -> bool {
    line.split_once('=').is_some_and(|(n, _)| n.trim() == name)
}

/// The text of the file with another value for `name`, or without one.
fn changed(text: &str, name: &str, value: Option<&str>) -> String {
    let mut new = String::from("# Written by `sokuvert set`.\n");
    let others = text.lines().filter(|l| !l.starts_with('#') && !is_about(l, name));
    let own = value.map(|v| format!("{name} = {v}"));
    for line in others.map(str::to_owned).chain(own) {
        new += &line;
        new.push('\n');
    }
    new
}

fn known(name: &str) -> Res<()> {
    if name == "into" {
        return Err("your language is set with: sokuvert language".into());
    }
    match ALL.iter().any(|s| s.0 == name) {
        true => Ok(()),
        false => Err(format!("unknown setting: {name}. See: sokuvert set").into()),
    }
}

pub fn show() -> Res<()> {
    let config = Config::load()?;
    let mut text = String::new();
    for (name, about) in ALL {
        text += &format!("{name} = {}\n    {about}\n", config.value(name));
    }
    text += "\nChange one with: sokuvert set NAME VALUE\nGo back with:    sokuvert set NAME default\n";
    match std::io::stdout().write_all(text.as_bytes()) {
        Err(e) if e.kind() != ErrorKind::BrokenPipe => Err(e.into()),
        _ => Ok(()), // Who reads it may stop early, like `head`.
    }
}

pub fn set(name: &str, words: &[&str]) -> Res<()> {
    known(name)?;
    let value = words.join(" ");
    let value = (value != "default").then_some(value.as_str());
    if let Some(value) = value {
        Config::check(name, value)?;
    }
    let file = file()?;
    fs::create_dir_all(file.parent().ok_or("the folder for data has no name")?)?;
    let before = match fs::read_to_string(&file) {
        Ok(text) => text,
        Err(e) if e.kind() == ErrorKind::NotFound => String::new(),
        Err(e) => return Err(format!("cannot read {}: {e}", file.display()).into()),
    };
    fs::write(&file, changed(&before, name, value))?;
    let config = folder("XDG_CONFIG_HOME", ".config")?.join("config");
    if fs::read_to_string(&config).is_ok_and(|text| text.lines().any(|l| is_about(l, name))) {
        return Err(format!(
            "the line `{name}` in {} counts more. Change or remove it.",
            config.display()
        )
        .into());
    }
    println!("{name} = {}", Config::load()?.value(name));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn changes_only_one_line() {
        let text = changed("", "theme", Some("dark"));
        let text = changed(&text, "keep-minutes", Some("5"));
        assert_eq!(text, "# Written by `sokuvert set`.\ntheme = dark\nkeep-minutes = 5\n");
        let text = changed(&text, "theme", Some("light"));
        assert_eq!(text, "# Written by `sokuvert set`.\nkeep-minutes = 5\ntheme = light\n");
        assert_eq!(
            changed(&text, "keep-minutes", None),
            "# Written by `sokuvert set`.\ntheme = light\n"
        );
    }

    #[test]
    fn every_setting_shows_a_value_that_can_be_set() {
        let config = Config::standard().unwrap();
        for (name, _) in ALL {
            let value = config.value(name);
            assert!(
                value.starts_with('(') || Config::check(name, &value).is_ok(),
                "{name} = {value}"
            );
        }
        for (name, value) in [
            ("theme", "blue"),
            ("captions-end-minutes", "0"),
            ("model", "a\ntheme = dark"),
            ("text", ""),
        ] {
            assert!(Config::check(name, value).is_err(), "{name} = {value}");
        }
        assert!(known("into").is_err() && known("speed").is_err());
    }
}
