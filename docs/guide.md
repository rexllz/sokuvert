# Guide

[简体中文](guide.zh.md) · [Keys](#keys) · [Commands](#commands) · [Background program](#background-program) · [Subtitles](#subtitles) · [Settings](#settings) · [If it does not work](#if-it-does-not-work)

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

## Commands

| Command | What it does |
| --- | --- |
| `sokuvert` | Translates the selected text. Chinese becomes English, English becomes Chinese. |
| `sokuvert type` | Opens a field and translates while you type. Works with input methods. |
| `sokuvert captions` | Starts subtitles for what the computer plays, or ends them. |
| `sokuvert print [TEXT]` | Prints the translation of the text, or of the standard input. |
| `sokuvert setup` | Downloads the model. `--accept-license` skips the question. |
| `sokuvert setup captions` | Downloads the speech model for subtitles. Needs `tar` and `bzip2`. |
| `sokuvert stop` | Ends the background program and frees its memory. |
| `sokuvert serve` | Is the background program. Start it yourself only to read its messages. |

## Background program

The first use starts a program that keeps the model in memory, about 360 MB. It
ends by itself after 15 minutes without use. If the clipboard still holds a
translation from it, it only frees the model and ends once you copy something else.

## Subtitles

Subtitles need `pw-record`, which is part of PipeWire. They follow the usual sound output and do not use
the microphone. Turn the volume down if you like, but a muted output may have nothing to listen to. Clicks go through the bar. It disappears after five seconds without speech.

To write subtitles for another output, set `listen-to` to its name, as `pactl list short sinks` shows it.

## Settings

All settings are optional and go into `~/.config/sokuvert/config`. A change
counts from the next time the panel opens.

```ini
# dark, light, or auto to follow the desktop
theme = auto
font-size = 15
# Colors as #rrggbb or #rrggbbaa
background = #282828f5
text = #ebdbb2
muted = #928374
accent = #a9b665
# Minutes until an unused background program ends
keep-minutes = 15
# Processor cores to use. The default is three quarters of them.
threads = 6
# A command for selections in other scripts, such as Japanese or Russian, instead of a note in the panel
other = my-other-translator --from-selection
# The sound output to write subtitles for, instead of the usual one
listen-to = alsa_output.usb-headset
# Another place for the model file
model = /data/models/rikai-0.5b-q4_k_m.gguf
```

## If it does not work

| What you see | What to do |
| --- | --- |
| Nothing appears | Run `sokuvert stop`, then `sokuvert serve` in a terminal, and press the shortcut again. It prints what is wrong. |
| "Select some text first." | The program does not share its selection. Copy the text, run `sokuvert type` and paste it. |
| "The speech model is missing." | Run `sokuvert setup captions`. |
| "The model is missing." | Run `sokuvert setup`. |
| The panel opens and closes at once | Add `repeat=false` to the shortcut, or what your compositor calls it. |
| "This is neither Chinese nor English." | The model knows only these two. See `other` in the settings. |
