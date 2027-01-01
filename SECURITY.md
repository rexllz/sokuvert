# Security and privacy

Report a security problem through
[GitHub's private report form](https://github.com/rexllz/sokuvert/security/advisories/new).
Include the version and a way to reproduce it with invented text.

## What it reads

- The selected text, only when you start `sokuvert`. The compositor also tells
  the background program that a selection changed, and in which formats it is
  offered. The text itself is not requested then.
- With the icon on, which it is not at first, every text you select, to see whether it
  is in another language. It is forgotten at once unless you click the icon. What a password
  manager marks as secret is not requested.
- The clipboard, only when you press Ctrl+V in the typing field.
- Key presses, only while the panel is open. It then holds the keyboard.
- The pointer position, only while the panel is open. An invisible surface covers
  the screen during that time to catch the click that closes the panel. For the icon, such a
  surface appears for a moment after you selected text in another language.
- What the computer plays, only while subtitles are on. The microphone is not used.

## Where it goes

Texts, sound and translations stay in memory. They are not written to disk or to a log,
and the last ones are kept until the background program ends, so that similar
text is faster. `sokuvert stop` removes them. A translation you copy is offered
to every program that can read the clipboard, and clipboard managers may store it.

The program has no network code. Only `sokuvert setup` goes online: it starts
`curl` to download the translation model and the second speech model from Hugging Face,
and the first speech model from GitHub, each in a fixed version, and compares the SHA-256 checksum with the
one in the source code. Nothing is sent
except the usual request.

## Other programs

The background program listens on `$XDG_RUNTIME_DIR/sokuvert.sock`, which only
your user can reach. It accepts five orders: translate the selection, open the
field, start or end subtitles, read the settings again, and stop. No text goes through it.

Setting a shortcut reads the settings of niri or sway, or asks GNOME with `gsettings`, to see which keys are taken. Nothing else
looks at keys while the panel is closed. On sway, `swaymsg` then loads the changed settings.

It starts `fc-match` to find fonts and `busctl` to ask the desktop for its dark
or light preference. Subtitles start `pw-record`, which ends with them. The model files are data. A damaged file is rejected, but use
only model files that you trust.
