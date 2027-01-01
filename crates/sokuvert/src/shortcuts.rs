//! Gives the keyboard shortcuts that the user chose to the desktop.
//!
//! On Wayland only the desktop sees all keys, and there is no way to ask for some that works everywhere. So each desktop
//! gets them the way its own settings are made: niri and sway read a file, GNOME has a database.

use crate::{Res, config::Config, config::folder};
use std::path::{Path, PathBuf};
use std::{env, fmt, fs, process::Command};
use xkbcommon::xkb;

/// The settings, what follows after the name of the program, and what it does.
pub const ALL: [(&str, &str, &str); 3] = [
    ("shortcut", "", "Translate the Selected Text"),
    ("shortcut-type", "type", "Type Text to Translate"),
    ("shortcut-captions", "captions", "Subtitles: Start or Stop"),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Shortcut {
    /// Ctrl, Alt, Shift and Super.
    held: [bool; 4],
    key: xkb::Keysym,
}

impl Shortcut {
    /// Understands `Alt+D`, and also how sway and GNOME write it: `Mod1+d` and `<Alt>d`.
    pub fn parse(text: &str) -> Option<Self> {
        let text = text.replace('<', "").replace('>', "+");
        let mut parts: Vec<_> = text.split('+').map(str::trim).collect();
        let name = parts.pop()?;
        let mut held = [false; 4];
        for part in parts {
            held[match part.to_ascii_lowercase().as_str() {
                "ctrl" | "control" | "primary" => 0,
                "alt" | "mod1" => 1,
                "shift" => 2,
                "super" | "win" | "meta" | "logo" | "mod" | "mod4" => 3,
                _ => return None,
            }] = true;
        }
        let key = xkb::keysym_from_name(name, xkb::KEYSYM_CASE_INSENSITIVE);
        (key.raw() != 0 && !key.is_modifier_key()).then_some(Self { held, key })
    }

    /// Whether it can be taken from all programs without making it impossible to write.
    fn is_usable(self) -> bool {
        let writes = self.key.key_char().is_some_and(|c| !c.is_control());
        let [ctrl, alt, _, logo] = self.held;
        ctrl || alt || logo || !writes && self.key.is_function_key()
    }

    /// With the names of a desktop for Ctrl, Alt, Shift and Super, and what stands around each.
    fn written(self, names: [&str; 4], [before, after]: [&str; 2], key: &str) -> String {
        let held = names.iter().zip(self.held).filter(|(_, held)| *held);
        held.map(|(name, _)| format!("{before}{name}{after}"))
            .collect::<String>()
            + key
    }

    fn name(self) -> String {
        xkb::keysym_get_name(self.key)
    }
}

impl fmt::Display for Shortcut {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        let mut name = self.name();
        if name.len() == 1 {
            name.make_ascii_uppercase();
        }
        f.write_str(&self.written(["Ctrl", "Alt", "Shift", "Super"], ["", "+"], &name))
    }
}

/// What the user chose, in the order of `ALL`.
pub type Choice = [Option<Shortcut>; 3];

#[derive(Clone, Copy, PartialEq)]
enum Files {
    Niri,
    Sway,
}

enum Desktop {
    Files(Files),
    Gnome,
    Other,
}

fn desktop() -> Desktop {
    let names = env::var("XDG_CURRENT_DESKTOP").unwrap_or_default().to_lowercase();
    let is = |name| names.split(':').any(|n| n == name);
    match () {
        () if is("niri") => Desktop::Files(Files::Niri),
        () if is("sway") => Desktop::Files(Files::Sway),
        () if is("gnome") => Desktop::Gnome,
        // Started by hand from a text console, they do not always say their name.
        () if names.is_empty() && env::var_os("NIRI_SOCKET").is_some() => Desktop::Files(Files::Niri),
        () if names.is_empty() && env::var_os("SWAYSOCK").is_some() => Desktop::Files(Files::Sway),
        () => Desktop::Other,
    }
}

fn home(path: &str) -> Option<PathBuf> {
    Some(PathBuf::from(env::var_os("HOME")?).join(path))
}

/// The settings of a desktop that are spread over files.
#[derive(Default)]
struct Found {
    files: Vec<PathBuf>,
    /// Every shortcut, with its file and line.
    keys: Vec<(Shortcut, PathBuf, usize)>,
}

impl Files {
    /// The file that the desktop reads first.
    fn main(self) -> Res<PathBuf> {
        let own = |name: &str, file: &str| {
            Ok::<_, crate::Error>(folder("XDG_CONFIG_HOME", ".config")?.with_file_name(name).join(file))
        };
        match self {
            Self::Niri => match env::var_os("NIRI_CONFIG").filter(|p| !p.is_empty()) {
                Some(path) => Ok(path.into()),
                None => own("niri", "config.kdl"),
            },
            Self::Sway => {
                let usual = own("sway", "config")?;
                let old = home(".sway/config").filter(|p| p.exists());
                Ok(old.unwrap_or(usual))
            }
        }
    }

    /// The file with our shortcuts.
    fn ours(self) -> Res<PathBuf> {
        let name = match self {
            Self::Niri => "niri.kdl",
            Self::Sway => "sway.conf",
        };
        Ok(folder("XDG_DATA_HOME", ".local/share")?.join(name))
    }

    /// The line that makes the desktop read our file. In niri it may be missing later, such as after an uninstall.
    fn include(self) -> Res<String> {
        let file = self.ours()?;
        Ok(match self {
            Self::Niri => format!("include optional=true \"{}\"", file.display()),
            Self::Sway => format!("include \"{}\"", file.display()),
        })
    }

    fn text(self, choice: &Choice, program: &str) -> String {
        let mut text = match self {
            Self::Niri => "// Written by `sokuvert set`.\nbinds {\n",
            Self::Sway => "# Written by `sokuvert set`.\n",
        }
        .to_owned();
        for (shortcut, (_, order, title)) in choice.iter().zip(ALL).filter_map(|(c, a)| Some(((*c)?, a))) {
            text += &match self {
                Self::Niri => {
                    let program = program.replace('\\', "\\\\").replace('"', "\\\"");
                    let order = if order.is_empty() {
                        String::new()
                    } else {
                        format!(" \"{order}\"")
                    };
                    format!(
                        "    {shortcut} repeat=false hotkey-overlay-title=\"{title}\" {{ spawn \"{program}\"{order}; }}\n"
                    )
                }
                Self::Sway => {
                    let keys = shortcut.written(["Ctrl", "Mod1", "Shift", "Mod4"], ["", "+"], &shortcut.name());
                    format!("bindsym {keys} exec {} {order}\n", quoted(program))
                }
            };
        }
        if self == Self::Niri {
            text += "}\n";
        }
        text
    }

    /// Reads a file of the desktop and all that it includes.
    fn scan(self, file: &Path, found: &mut Found) {
        let Ok(path) = fs::canonicalize(file) else { return };
        let Ok(text) = fs::read_to_string(&path) else { return };
        if found.files.contains(&path) {
            return;
        }
        found.files.push(path.clone());
        let mut names: Vec<(String, String)> = Vec::new();
        for (n, line) in text.lines().enumerate() {
            let mut line = line.trim().to_owned();
            for (name, value) in &names {
                line = line.replace(name.as_str(), value);
            }
            let mut words = line.split_whitespace();
            match (self, words.next().unwrap_or_default()) {
                (_, "include") => {
                    let quoted = line.split('"').nth(1);
                    let Some(other) = quoted.or(words.next_back()) else {
                        continue;
                    };
                    let other = match other.strip_prefix("~/").and_then(home) {
                        Some(path) => path,
                        None => file.parent().unwrap_or(Path::new("/")).join(other),
                    };
                    self.scan(&other, found);
                }
                (Self::Sway, "set") => {
                    if let (Some(name), Some(value)) = (words.next(), words.next()) {
                        names.push((name.to_owned(), value.to_owned()));
                    }
                }
                (Self::Sway, "bindsym") => {
                    let keys = words.find(|w| !w.starts_with("--")).and_then(Shortcut::parse);
                    found.keys.extend(keys.map(|k| (k, path.clone(), n + 1)));
                }
                (Self::Niri, keys) if keys.contains('+') => {
                    found
                        .keys
                        .extend(Shortcut::parse(keys).map(|k| (k, path.clone(), n + 1)));
                }
                _ => {}
            }
        }
    }

    fn found(self) -> Res<Found> {
        let mut found = Found::default();
        self.scan(&self.main()?, &mut found);
        Ok(found)
    }

    fn is_included(self, found: &Found) -> Res<bool> {
        Ok(fs::canonicalize(self.ours()?).is_ok_and(|ours| found.files.contains(&ours)))
    }

    /// Where the desktop already uses a shortcut for something else.
    fn taken(self, shortcut: Shortcut) -> Res<Option<String>> {
        let ours = fs::canonicalize(self.ours()?).ok();
        let all = self.found()?.keys;
        let other = all
            .into_iter()
            .find(|(s, file, _)| *s == shortcut && Some(file) != ours.as_ref());
        Ok(other.map(|(_, file, line)| format!("{}, line {line}", file.display())))
    }

    fn apply(self, choice: &Choice, program: &str) -> Res<()> {
        let ours = self.ours()?;
        fs::create_dir_all(ours.parent().ok_or("the folder for data has no name")?)?;
        fs::write(&ours, self.text(choice, program))?;
        if !self.is_included(&self.found()?)? {
            if choice.iter().any(Option::is_some) {
                println!(
                    "\nOne step is left, only this time. Add this line to {}:\n",
                    self.main()?.display()
                );
                println!("{}", self.include()?);
            }
        } else if self == Self::Sway && env::var_os("SWAYSOCK").is_some() {
            // niri notices the change by itself.
            run("swaymsg", &["reload"])?;
        }
        Ok(())
    }
}

/// A word for a shell.
fn quoted(word: &str) -> String {
    format!("'{}'", word.replace('\'', "'\\''"))
}

fn run(program: &str, args: &[&str]) -> Res<String> {
    let out = Command::new(program)
        .args(args)
        .output()
        .map_err(|e| format!("cannot run {program}: {e}"))?;
    if !out.status.success() {
        return Err(format!("{program}: {}", String::from_utf8_lossy(&out.stderr).trim()).into());
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// The database of GNOME.
mod gnome {
    use super::*;

    const KEYS: &str = "org.gnome.settings-daemon.plugins.media-keys";
    const PLACE: &str = "/org/gnome/settings-daemon/plugins/media-keys/custom-keybindings";

    /// The texts in a value such as `['one', 'two']`.
    pub fn texts(value: &str) -> Vec<&str> {
        value.split('\'').skip(1).step_by(2).collect()
    }

    fn place(name: &str) -> String {
        format!("{PLACE}/sokuvert-{name}/")
    }

    fn entry(place: &str) -> String {
        format!("{KEYS}.custom-keybinding:{place}")
    }

    pub fn taken(shortcut: Shortcut) -> Res<Option<String>> {
        let has = |value: &str| texts(value).into_iter().any(|t| Shortcut::parse(t) == Some(shortcut));
        for line in run("gsettings", &["list-recursively"])?.lines() {
            let mut words = line.splitn(3, ' ');
            if let (Some(schema), Some(key), Some(value)) = (words.next(), words.next(), words.next())
                && value.contains('<')
                && has(value)
            {
                return Ok(Some(format!("{schema} {key}")));
            }
        }
        for other in texts(&run("gsettings", &["get", KEYS, "custom-keybindings"])?) {
            let get = |key| run("gsettings", &["get", &entry(other), key]);
            if !ALL.iter().any(|a| place(a.0) == other) && has(&get("binding")?) {
                return Ok(Some(format!("the custom shortcut {}", get("name")?.trim())));
            }
        }
        Ok(None)
    }

    pub fn apply(choice: &Choice, program: &str) -> Res<()> {
        let before = run("gsettings", &["get", KEYS, "custom-keybindings"])?;
        let mut places: Vec<String> = texts(&before).into_iter().map(str::to_owned).collect();
        places.retain(|p| !ALL.iter().any(|a| place(a.0) == *p));
        for (shortcut, (name, order, title)) in choice.iter().zip(ALL) {
            let place = place(name);
            let entry = entry(&place);
            let Some(shortcut) = shortcut else {
                for key in ["name", "binding", "command"] {
                    run("gsettings", &["reset", &entry, key])?;
                }
                continue;
            };
            let keys = shortcut.written(["Control", "Alt", "Shift", "Super"], ["<", ">"], &shortcut.name());
            let command = format!("{} {order}", quoted(program));
            for (key, value) in [("name", title), ("binding", &keys), ("command", command.trim())] {
                // As a text in quotes, because the value is read like a program.
                let value = value.replace('\\', "\\\\").replace('"', "\\\"");
                run("gsettings", &["set", &entry, key, &format!("\"{value}\"")])?;
            }
            places.push(place);
        }
        let list = places.iter().map(|p| format!("'{p}'")).collect::<Vec<_>>().join(", ");
        let list = if list.is_empty() {
            "@as []".into()
        } else {
            format!("[{list}]")
        };
        run("gsettings", &["set", KEYS, "custom-keybindings", &list]).map(|_| ())
    }
}

/// Whether `name` is a setting for a shortcut.
pub fn is_one(name: &str) -> bool {
    ALL.iter().any(|a| a.0 == name)
}

/// Whether this desktop can give `name` the shortcut. Nothing is changed yet.
pub fn check(config: &Config, name: &str, text: &str) -> Res<()> {
    let shortcut = Shortcut::parse(text).ok_or(format!("{text} is not a shortcut. Write it like this: Alt+T"))?;
    if !shortcut.is_usable() {
        return Err(format!("{shortcut} is needed for writing. Add Ctrl, Alt or Super").into());
    }
    let same = ALL
        .iter()
        .zip(&config.shortcuts)
        .find(|(a, s)| a.0 != name && **s == Some(shortcut));
    if let Some((other, _)) = same {
        return Err(format!("{shortcut} is already used for: {}", other.0).into());
    }
    let taken = match desktop() {
        Desktop::Files(files) => files.taken(shortcut)?,
        Desktop::Gnome => gnome::taken(shortcut)?,
        Desktop::Other => {
            let order = ALL.iter().find(|a| a.0 == name).map_or("", |a| a.1);
            let command = format!("{} {order}", quoted(&program()?));
            return Err(format!(
                "only on niri, sway and GNOME can sokuvert set shortcuts by itself. Here, open the keyboard settings of \
                 the desktop and add a shortcut for this command:\n{}",
                command.trim()
            )
            .into());
        }
    };
    match taken {
        Some(place) => Err(format!("{shortcut} is already used by your desktop: {place}").into()),
        None => Ok(()),
    }
}

fn program() -> Res<String> {
    let path = env::current_exe()?;
    Ok(path
        .to_str()
        .ok_or("the path of this program is not valid text")?
        .to_owned())
}

/// Hands the chosen shortcuts to the desktop.
pub fn apply(config: &Config) -> Res<()> {
    match desktop() {
        Desktop::Files(files) => files.apply(&config.shortcuts, &program()?),
        Desktop::Gnome => gnome::apply(&config.shortcuts, &program()?),
        Desktop::Other => Ok(()),
    }
}

/// One line about them for `sokuvert status`.
pub fn state(config: &Config) -> Res<String> {
    let all: Vec<_> = config.shortcuts.iter().flatten().map(Shortcut::to_string).collect();
    if all.is_empty() {
        return Ok("none set here. For example: sokuvert set shortcut Alt+T".into());
    }
    let waiting = match desktop() {
        Desktop::Files(files) if !files.is_included(&files.found()?)? => {
            format!(
                ". They wait for this line in {}: {}",
                files.main()?.display(),
                files.include()?
            )
        }
        _ => String::new(),
    };
    Ok(all.join(", ") + &waiting)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shortcut(text: &str) -> Shortcut {
        Shortcut::parse(text).unwrap()
    }

    #[test]
    fn all_ways_to_write_a_shortcut_mean_the_same() {
        for text in [
            "Alt+Shift+D",
            "shift+alt+d",
            "Mod1+Shift+d",
            "<Alt><Shift>d",
            "<Shift><Alt>D",
            "Alt + Shift + D",
        ] {
            assert_eq!(shortcut(text).to_string(), "Alt+Shift+D", "{text}");
        }
        assert_eq!(shortcut("win+f9").to_string(), "Super+F9");
        assert_eq!(shortcut("<Primary>space").to_string(), "Ctrl+space");
        for text in [
            "",
            "Alt",
            "Alt+",
            "D+Alt",
            "Alt+Shift",
            "Hyper+D",
            "Alt+nonsense",
            "disabled",
        ] {
            assert!(Shortcut::parse(text).is_none(), "{text}");
        }
    }

    #[test]
    fn letters_stay_free_for_writing() {
        for (text, usable) in [
            ("D", false),
            ("Shift+D", false),
            ("space", false),
            ("F9", true),
            ("Shift+F9", true),
            ("Super+D", true),
        ] {
            assert_eq!(shortcut(text).is_usable(), usable, "{text}");
        }
    }

    #[test]
    fn files_say_what_the_desktop_expects() {
        let choice = [Some(shortcut("Alt+D")), Some(shortcut("Super+Shift+d")), None];
        let text = Files::Niri.text(&choice, "/opt/a \"b\"/sokuvert");
        assert!(text.contains(r#"    Alt+D repeat=false hotkey-overlay-title="Translate the Selected Text" { spawn "/opt/a \"b\"/sokuvert"; }"#), "{text}");
        assert!(
            text.contains(r#"Shift+Super+D repeat=false"#) && text.contains(r#"/sokuvert" "type"; }"#),
            "{text}"
        );
        let text = Files::Sway.text(&choice, "/opt/it's/sokuvert");
        assert!(text.contains(r"bindsym Mod1+d exec '/opt/it'\''s/sokuvert'"), "{text}");
        assert!(
            text.contains("bindsym Shift+Mod4+d exec ") && text.contains(" type\n"),
            "{text}"
        );
    }

    #[test]
    fn finds_what_is_taken_in_all_files() {
        let folder = env::temp_dir().join(format!("sokuvert-keys-{}", std::process::id()));
        fs::create_dir_all(folder.join("parts")).unwrap();
        let write = |name: &str, text: &str| fs::write(folder.join(name), text).unwrap();
        write(
            "config.kdl",
            "include \"./parts/keys.kdl\"\n// Alt+X { }\ninclude optional=true \"missing.kdl\"\n",
        );
        write(
            "parts/keys.kdl",
            "binds {\n    // text\n    Mod+Q repeat=false { close-window; }\n    alt+d { spawn \"x\"; }\n}\n",
        );
        write(
            "config",
            "set $mod Mod4\nbindsym --locked $mod+q kill\ninclude parts/more\n",
        );
        write("parts/more", "bindsym Mod1+d exec x\n");
        for (files, main) in [(Files::Niri, "config.kdl"), (Files::Sway, "config")] {
            let mut found = Found::default();
            files.scan(&folder.join(main), &mut found);
            let keys: Vec<_> = found.keys.iter().map(|k| (k.0.to_string(), k.2)).collect();
            let line = if main == "config" { 1 } else { 4 };
            assert!(
                keys.contains(&("Alt+D".into(), line)) && keys.iter().any(|k| k.0 == "Super+Q"),
                "{keys:?}"
            );
            assert!(keys.len() == 2 && found.files.len() == 2, "{keys:?}");
        }
        fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn reads_lists_of_gnome() {
        assert_eq!(gnome::texts("['<Alt>F4', '/a/b/']\n"), ["<Alt>F4", "/a/b/"]);
        assert!(gnome::texts("@as []\n").is_empty());
    }
}
