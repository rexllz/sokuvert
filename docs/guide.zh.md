# 使用指南

[English](guide.md) · [按键](#按键) · [图标](#图标) · [快捷键](#快捷键) · [命令](#命令) · [后台程序](#后台程序) · [实时字幕](#实时字幕) · [设置](#设置) · [遇到问题](#遇到问题)

## 按键

| 操作 | 结果 |
| --- | --- |
| 点译文，或按 Enter、Ctrl+C | 复制译文并关闭 |
| 点别的地方，或按 Esc、再按一次快捷键 | 关闭 |
| 滚轮，或 Page Up、Page Down | 滚动很长的译文 |
| 在输入框里按 Shift+Enter | 换行 |
| 在输入框里按 Ctrl+V | 粘贴 |
| 在输入框里按 Ctrl+U | 清空 |

还没译完就复制也可以，译完后会自动复制。

终端或邮件里被强行折断的英文句子（以及其他分大小写的语言）会先接起来再翻译，列表和段落保持原样。

## 图标

运行 `sokuvert set icon on` 之后，选中外语文字时，鼠标旁会出现一个图标。点它和按快捷键一样；用其他鼠标键点它，只会让它消失。

- 选区停止变化四分之一秒后才出现，不影响双击和三击。
- 选中你自己的语言时不出现；中间带数字或符号的单个词（网址、路径、代码里的名字）和密码管理器标为机密的内容也不出现。想翻译这些就用快捷键。
- 停留四秒，鼠标指着它时不会消失。用 `sokuvert set icon-hide-seconds` 更改。
- 用键盘选中的文字也算，这时图标出现在鼠标所在的位置。

桌面要允许程序浮在其他窗口上面，并把选中的文字告诉后台程序。GNOME 两样都不允许。

## 快捷键

| 设置 | 按键的作用 |
| --- | --- |
| `sokuvert set shortcut Alt+T` | 翻译选中的文字 |
| `sokuvert set shortcut-type Alt+Shift+T` | 打开输入框 |
| `sokuvert set shortcut-captions Alt+Y` | 打开或关闭字幕 |

换成别的键再运行一次就行，写 `default` 就取消。写法是 Ctrl、Alt、Shift、Super 加一个键，用 `+` 连起来。字母不能只配 Shift，因为打字要用。有名字的键按 `xkb` 的叫法写，例如 `space`、`F9`、`comma`。

在 Wayland 上只有桌面能看到全部按键，所以各个桌面的做法不同：

- **GNOME**：直接添加自定义快捷键，和你在设置里添加的一样。
- **niri** 和 **sway**：写进自己的文件，即 `~/.local/share/sokuvert` 里的 `niri.kdl` 或 `sway.conf`。你的配置要包含这个文件；只要还没包含，命令就会给出要添加的那一行，但不会改动你的文件。niri 需要 26.04。
- **KDE** 和其他桌面：需要你自己动手，在键盘设置里给 `sokuvert`、`sokuvert type` 或 `sokuvert captions` 添加快捷键，完整路径由命令给出。

桌面已经用了的键会被拒绝。单个程序用了哪些键，从外面看不到；选定以后它们就收不到这个键了。在很多程序里，`Alt` 加字母会打开菜单，Alt+D 在很多浏览器里是跳到地址栏。

## 命令

| 命令 | 作用 |
| --- | --- |
| `sokuvert` | 把选中的文字译成你的语言；选中的就是你的语言时，译成第二语言。 |
| `sokuvert type` | 打开输入框，边打字边翻译，支持输入法。 |
| `sokuvert captions` | 打开或关闭电脑声音的实时字幕。 |
| `sokuvert print [文字]` | 在终端输出译文，也可以从标准输入读取。 |
| `sokuvert print --to fr [文字]` | 同上，但这一次译成法语。 |
| `sokuvert setup` | 下载翻译模型。第一次运行时把桌面的语言当作你的语言。 |
| `sokuvert setup captions` | 下载字幕用的两个语音模型，需要 `tar` 和 `bzip2`。 |
| `sokuvert language` | 显示你的语言，以及所有可选的语言。 |
| `sokuvert language zh` | 以后都译成中文，中文译成英语。再写一个代码可以替换英语。 |
| `sokuvert set icon on` | 以后选中文字时在旁边显示[图标](#图标)，重新登录后也有效。 |
| `sokuvert set shortcut Alt+T` | 选择翻译选中文字的[快捷键](#快捷键)。 |
| `sokuvert set` | 显示所有[设置](#设置)和含义。 |
| `sokuvert set captions-end-minutes 30` | 更改一项设置。值写 `default` 就恢复默认。 |
| `sokuvert status` | 显示装好了什么，以及这个桌面能不能显示小窗。 |
| `sokuvert bench` | 测量这台电脑翻译有多快，大约十秒。 |
| `sokuvert stop` | 结束后台程序，释放内存。 |
| `sokuvert serve` | 后台程序本身。只有想看它的报错时才需要手动启动。加上 `--idle` 就等到需要时才加载模型。 |

## 后台程序

第一次使用时会启动一个程序，把模型留在内存里，约占 470 MB。15 分钟不用就自动退出。如果剪贴板里还是它提供的译文，就只释放模型，等你复制了别的内容再退出。

不需要开机自启。隔了一段时间再用时，第一次只会慢大约十分之一秒。

[图标](#图标)是例外，因为它要知道你选中了什么。打开图标后，程序通过 `~/.config/autostart/sokuvert.desktop` 随桌面启动，不会自动退出。它平时不加载模型，只占约 7 MB；鼠标指到图标上才加载，15 分钟不用再释放。sway 这类自己拼装的桌面可能不理会这个文件，那就让它启动时运行 `sokuvert serve --idle`。`sokuvert stop` 会让它退出，直到下次登录或使用。

## 实时字幕

字幕需要 PipeWire 自带的 `pw-record`。当前声音输出里的所有声音它都能听到，不管来自哪个程序，但不会用麦克风。音量可以调小，但静音后可能就听不到了。点击会穿过字幕条，五秒没人说话就自动消失，有人说话时再出现。

字幕会一直听，直到你再按一次快捷键，或者连续 15 分钟完全没有声音。音乐也算声音。这两个时间可以用 `sokuvert set captions-hide-seconds` 和 `sokuvert set captions-end-minutes` 更改。

字幕有两个语音模型。平时由中英文的快速模型来听。只有刚开始有人说话、快速模型没把握时，以及每隔 30 秒，才会问第二个模型这是什么语言。如果是日语或韩语，就由它接手，并从最近五秒重新听起，直到连续两句是中文或英文。

想给别的输出加字幕，就把 `listen-to` 设成它的名字，用 `pactl list short sinks` 可以查到。

## 设置

设置都是可选的。`sokuvert set 名称 值` 立即生效，只有 `listen-to` 要等下次打开字幕。除了快捷键和图标，也可以写进 `~/.config/sokuvert/config`，它优先于命令，下次打开小窗时生效。

```ini
# dark 深色，light 浅色，auto 跟随桌面
theme = auto
font-size = 15
# 颜色写成 #rrggbb 或 #rrggbbaa
background = #282828f5
text = #ebdbb2
muted = #928374
accent = #a9b665
# 多少分钟不用后退出；开着图标时只释放模型
keep-minutes = 15
# 文字旁的图标多少秒后消失。打开图标请用 `sokuvert set icon on`，不要写在这里
icon-hide-seconds = 4
# 多少秒没人说话就隐藏字幕，多少分钟完全没有声音就结束字幕
captions-hide-seconds = 5
captions-end-minutes = 15
# 使用的处理器核心数，默认是四分之三
threads = 6
# 你的语言，以及你的语言译成什么。优先于 `sokuvert language`
into = zh en
# 常见的拉丁字母语言，写上后更短的文字也能认出来
languages = fr es
# 给这个声音输出加字幕，而不是当前的输出
listen-to = alsa_output.usb-headset
# 翻译模型放在别处
model = /data/models/hy-mt3-1.8b-2bit.gguf
```

## 遇到问题

| 现象 | 怎么办 |
| --- | --- |
| 什么都不出现 | 先运行 `sokuvert status`。如果都正常，就运行 `sokuvert stop`，再在终端里运行 `sokuvert serve`，然后按快捷键，它会打印出问题。 |
| “Select some text first.” | 这个程序没有共享选中的文字。先复制，再运行 `sokuvert type` 粘贴进去。 |
| “The speech model is missing.” | 运行 `sokuvert setup captions`。 |
| “The model is missing.” | 运行 `sokuvert setup`。 |
| 小窗一打开就关掉 | 给快捷键加上 `repeat=false`，或你的桌面里同样作用的选项。 |
| 一到三个词原样返回，没有翻译 | 被当成了别的语言。多选一个词，或运行 `sokuvert print --to fr "文字"`。 |
