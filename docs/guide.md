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

Lines that a terminal or a mail broke in the middle of a sentence are joined before translating. Lists and paragraphs stay
as they are.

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
| `sokuvert set` | Shows all [settings](#settings) and what they mean. |
| `sokuvert set captions-end-minutes 30` | Changes a setting. With `default` as the value, it goes back. |
| `sokuvert status` | Shows what is set up, and whether this desktop can show the panel. |
| `sokuvert bench` | Measures how fast this computer translates. Takes about ten seconds. |
| `sokuvert stop` | Ends the background program and frees its memory. |
| `sokuvert serve` | Is the background program. Start it yourself only to read its messages. |

## Background program

The first use starts a program that keeps the model in memory, about 470 MB. It
ends by itself after 15 minutes without use. If the clipboard still holds a
translation from it, it only frees the model and ends once you copy something else.

It does not have to start when you log in. The first use after a pause takes about a tenth of a second longer.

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
of the subtitles. You can also write them into `~/.config/sokuvert/config`, which counts more than the command. A change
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
# Minutes until an unused background program ends
keep-minutes = 15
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
| A short French or German text comes out badly | Run `sokuvert set languages fr de`. |
