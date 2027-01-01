//! Starts the background program together with the desktop, by the rules that all desktops share.

use crate::{ALLOCATOR, Res, config::folder};
use std::{env, fs, io::ErrorKind, path::Path};

/// A path as one word of a command in a desktop file.
fn quoted(path: &Path) -> Res<String> {
    let path = path.to_str().ok_or("the path of this program is not valid text")?;
    // Once for the command, and the backslashes once more for the file.
    let word: String = path.chars().fold(String::new(), |all, c| match c {
        '\\' => all + "\\\\\\\\",
        '"' | '`' | '$' => all + "\\\\" + &c.to_string(),
        '%' => all + "%%",
        _ => all + &c.to_string(),
    });
    Ok(format!("\"{word}\""))
}

fn entry(program: &Path) -> Res<String> {
    let settings = ALLOCATOR.map(|(name, value)| format!("{name}={value}")).join(" ");
    Ok(format!(
        "[Desktop Entry]\nType=Application\nName=sokuvert\nComment=Translates selected text with a click on an icon\n\
         Exec=env {settings} {} serve --idle\nNoDisplay=true\n",
        quoted(program)?
    ))
}

pub fn set(on: bool) -> Res<()> {
    let file = folder("XDG_CONFIG_HOME", ".config")?.with_file_name("autostart/sokuvert.desktop");
    if on {
        fs::create_dir_all(file.parent().ok_or("the folder for autostart has no name")?)?;
        fs::write(&file, entry(&env::current_exe()?)?)?;
        println!("It starts with the desktop from now on: {}", file.display());
        return Ok(());
    }
    match fs::remove_file(&file) {
        Err(e) if e.kind() != ErrorKind::NotFound => Err(format!("cannot remove {}: {e}", file.display()).into()),
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_command_survives_odd_paths() {
        let text = entry(Path::new("/opt/my $tools/100%/sokuvert")).unwrap();
        let line = text.lines().find(|l| l.starts_with("Exec=")).unwrap();
        assert!(
            line.ends_with(r#" "/opt/my \\$tools/100%%/sokuvert" serve --idle"#),
            "{line}"
        );
        assert!(line.starts_with("Exec=env MALLOC_ARENA_MAX=1 "), "{line}");
    }
}
