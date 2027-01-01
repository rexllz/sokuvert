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
| `sokuvert` | Translates the selected text. Chinese becomes English, English becomes Chinese, and added languages become yours. |
| `sokuvert type` | Opens a field and translates while you type. Works with input methods. |
| `sokuvert captions` | Starts subtitles for what the computer plays, or ends them. |
| `sokuvert print [TEXT]` | Prints the translation of the text, or of the standard input. |
| `sokuvert setup` | Downloads the model. `--accept-license` skips the question. |
| `sokuvert setup ja ko` | Adds languages, here Japanese and Korean. The codes replace those from the last time. `--into en` sets what they are translated into and skips the question. With subtitles set up, it also downloads the speech model for Japanese and Korean. |
| `sokuvert setup captions` | Downloads the speech model for subtitles. Needs `tar` and `bzip2`. |
| `sokuvert stop` | Ends the background program and frees its memory. |
| `sokuvert serve` | Is the background program. Start it yourself only to read its messages. |

## Background program

The first use starts a program that keeps the model in memory, about 360 MB. It
ends by itself after 15 minutes without use. If the clipboard still holds a
translation from it, it only frees the model and ends once you copy something else.

The model for other languages is loaded when it is needed, takes another 1.4 GB, and is freed five minutes after its
last use.

## Subtitles

Subtitles need `pw-record`, which is part of PipeWire. They hear everything that the usual sound output plays,
from any program, and do not use the microphone. Turn the volume down if you like, but a muted output may have nothing to listen to. Clicks go through the bar. It disappears after five seconds without speech.

After `sokuvert setup ja ko`, subtitles also understand Japanese and Korean. The order of the two setup commands does not
matter. The quick model for Chinese and English goes on listening. The second one is only asked which language it hears
when somebody begins to speak, when the quick one is unsure, and every 30 seconds. If it is one of yours, it takes over
from the last five seconds on, until two sentences in a row are Chinese or English.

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
# The languages from `sokuvert setup`, and what they are translated into
languages = ja ko
into = zh
# A command for selections that no downloaded model can translate, instead of a note in the panel
other = my-other-translator --from-selection
# The sound output to write subtitles for, instead of the usual one
listen-to = alsa_output.usb-headset
# Another place for the model for Chinese and English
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
| "This looks like Korean." | Run the command that the note shows. It downloads the model for other languages. |
| A short French or German text comes out badly | Name the language: `sokuvert setup fr de`. |
