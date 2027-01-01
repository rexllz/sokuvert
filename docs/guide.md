# Guide

[简体中文](guide.zh.md) · [Keys](#keys) · [Icon](#icon) · [Shortcuts](#shortcuts) · [Commands](#commands) · [Background program](#background-program) · [Subtitles](#subtitles) · [Settings](#settings) · [If it does not work](#if-it-does-not-work)

## Keys

| Action | Result |
| --- | --- |
| Click the translation, or press Enter or Ctrl+C | Copies it and closes the panel |
| Click elsewhere, or press Esc or the same shortcut | Closes the panel |
| Turn the wheel, or press Page Up or Page Down | Scrolls a long translation |
| Shift+Enter in the field | Starts a new line |
| Ctrl+V in the field | Pastes |
| Ctrl+U in the field | Empties it |

If you copy before the translation is complete, it is copied as soon as it is done.

Lines that a terminal or a mail broke in the middle of a sentence are joined before translating. Lists and paragraphs stay
as they are.

## Icon

`sokuvert set icon on` shows an icon next to the pointer whenever you select text in another language. A click on it does
the same as the shortcut. A click with another mouse button only removes it.

- It appears a quarter of a second after the selection stops changing, so it does not disturb a double or triple click.
- It stays away from text in your own language, from single words with digits or signs inside, such as addresses, paths
  and names in program code, and from what a password manager marks as secret. To translate one of these, use the shortcut.
- It stays for four seconds, and for as long as you point at it. `sokuvert set icon-hide-seconds` changes that.
- Text selected with the keyboard counts too. The icon then appears where the pointer is.

It needs a desktop that lets programs float above others and tells them about selected text. GNOME does neither.

## Shortcuts

| Setting | What the keys do |
| --- | --- |
| `sokuvert set shortcut Alt+T` | Translate the selected text |
| `sokuvert set shortcut-type Alt+Shift+T` | Open the field for typing |
| `sokuvert set shortcut-captions Alt+Y` | Start and end subtitles |

Setting other keys replaces them, and `default` removes them. Write Ctrl, Alt, Shift or Super and a key, joined with `+`.
Letters need more than Shift, because you write with them. Keys with a name are called as in `xkb`, such as `space`, `F9` or
`comma`.

What happens depends on the desktop, because on Wayland only the desktop sees all keys:

- **GNOME** gets custom shortcuts, as if you had added them in its settings.
- **niri** and **sway** get a file of their own, `niri.kdl` or `sway.conf` in `~/.local/share/sokuvert`. Your settings have to
  include it. The command prints the line for that as long as it is missing, and never changes your files. niri needs
  version 26.04 for it.
- **KDE** and others need your hand: add a shortcut for the command `sokuvert`, `sokuvert type` or `sokuvert captions` in the
  keyboard settings, with the full path that the command prints.

Keys that the desktop already uses are refused. What single programs use them for cannot be seen from outside, and they do not
get these keys any more. `Alt` and a letter often opens a menu there, and Alt+D the address bar in many browsers.

## Commands

| Command | What it does |
| --- | --- |
| `sokuvert` | Translates the selected text into your language, or from your language into the second one. |
| `sokuvert type` | Opens a field and translates while you type. Works with input methods. |
| `sokuvert captions` | Starts subtitles for what the computer plays, or ends them. |
| `sokuvert print [TEXT]` | Prints the translation of the text, or of the standard input. |
| `sokuvert print --to fr [TEXT]` | The same, into French this time. |
| `sokuvert setup` | Downloads the translation model. The first time, it takes the language of your desktop as yours. |
| `sokuvert setup captions` | Downloads the two speech models for subtitles. Needs `tar` and `bzip2`. |
| `sokuvert language` | Shows your language, and all that you can choose. |
| `sokuvert language de` | Translates everything into German from now on, and German into English. A second code replaces English. |
| `sokuvert set icon on` | Shows an [icon](#icon) next to selected text from now on, also after the next login. |
| `sokuvert set shortcut Alt+T` | Chooses the [shortcut](#shortcuts) for the selected text. |
| `sokuvert set` | Shows all [settings](#settings) and what they mean. |
| `sokuvert set captions-end-minutes 30` | Changes a setting. With `default` as the value, it goes back. |
| `sokuvert status` | Shows what is set up, and whether this desktop can show the panel. |
| `sokuvert bench` | Measures how fast this computer translates. Takes about ten seconds. |
| `sokuvert stop` | Ends the background program and frees its memory. |
| `sokuvert serve` | Is the background program. Start it yourself only to read its messages. With `--idle` it loads the model only when it is needed. |

## Background program

The first use starts a program that keeps the model in memory, about 470 MB. It
ends by itself after 15 minutes without use. If the clipboard still holds a
translation from it, it only frees the model and ends once you copy something else.

It does not have to start when you log in. The first use after a pause takes about a tenth of a second longer.

The [icon](#icon) is the exception, because it has to notice what you select. While it is on, the program starts with the
desktop, through `~/.config/autostart/sokuvert.desktop`, and does not end. It waits without the model, with about 7 MB,
loads it when you point at the icon, and frees it after 15 minutes without use. Desktops made of single parts, such as
sway, may not follow that file. Let them run `sokuvert serve --idle` at the start. `sokuvert stop` ends it until the next
login or use.

## Subtitles

Subtitles need `pw-record`, which is part of PipeWire. They hear everything that the usual sound output plays,
from any program, and do not use the microphone. Turn the volume down if you like, but a muted output may have nothing to listen to. Clicks go through the bar. It disappears after five seconds without speech, and comes back when somebody speaks.

The subtitles go on listening until you press the shortcut again, or until nothing at all was to be heard for 15 minutes.
Music counts as sound. `sokuvert set captions-hide-seconds` and `sokuvert set captions-end-minutes` change these times.

There are two speech models. The quick one for Chinese and English goes on listening. The second one, for Japanese and
Korean, is only asked which language it hears when somebody begins to speak, when the quick one is unsure, and every 30
seconds. If it is Japanese or Korean, it takes over from the last five seconds on, until two sentences in a row are
Chinese or English.

To write subtitles for another output, set `listen-to` to its name, as `pactl list short sinks` shows it.

## Settings

All settings are optional. `sokuvert set NAME VALUE` changes one at once, except `listen-to`, which counts from the next start
of the subtitles. You can also write them into `~/.config/sokuvert/config`, except the shortcuts and the icon. That file counts more than the command. A change
there counts from the next time the panel opens.

```ini
# dark, light, or auto to follow the desktop
theme = auto
font-size = 15
# Colors as #rrggbb or #rrggbbaa
background = #282828f5
text = #ebdbb2
muted = #928374
accent = #a9b665
# Minutes until an unused background program ends, or frees the model if the icon is on
keep-minutes = 15
# Seconds until the icon next to selected text goes away. Turn it on with `sokuvert set icon on`, not here.
icon-hide-seconds = 4
# Seconds without speech until the subtitles hide, and minutes without any sound until they end
captions-hide-seconds = 5
captions-end-minutes = 15
# Processor cores to use. The default is three quarters of them.
threads = 6
# Your language, and the one that it is translated into. This goes before `sokuvert language`.
into = de en
# Languages with Latin letters that you meet often. They are recognized in shorter texts.
languages = fr es
# The sound output to write subtitles for, instead of the usual one
listen-to = alsa_output.usb-headset
# Another place for the translation model
model = /data/models/hy-mt3-1.8b-2bit.gguf
```

## If it does not work

| What you see | What to do |
| --- | --- |
| Nothing appears | Run `sokuvert status`. If all is ready, run `sokuvert stop`, then `sokuvert serve` in a terminal, and press the shortcut again. It prints what is wrong. |
| "Select some text first." | The program does not share its selection. Copy the text, run `sokuvert type` and paste it. |
| "The speech model is missing." | Run `sokuvert setup captions`. |
| "The model is missing." | Run `sokuvert setup`. |
| The panel opens and closes at once | Add `repeat=false` to the shortcut, or what your compositor calls it. |
| One to three words come back unchanged | They were taken for another language. Select a word more, or run `sokuvert print --to fr "the words"`. |
