<h1 align="center"><img src="docs/banner.svg" alt="sokuvert：选中文字，立刻看到译文。支持多种语言，离线运行。" width="100%"></h1>

<p align="center">
  <a href="README.md">English</a> ·
  <a href="https://rexllz.github.io/sokuvert/zh.html">介绍页</a> ·
  <a href="#安装">安装</a> ·
  <a href="#使用">使用</a> ·
  <a href="docs/guide.zh.md">使用指南</a> ·
  <a href="#速度">速度</a> ·
  <a href="SECURITY.md">隐私（英文）</a>
</p>

## sokuvert 是什么？

Linux 上的离线划词翻译工具。不用离开正在用的程序，就能看懂别的语言。

1. **选中**任何地方的文字。
2. **按**快捷键，或点一下文字旁的图标，译文出现在鼠标旁边。
3. **点**译文就复制，点别处就关闭。

| | |
| --- | --- |
| **快** | 一句话 0.11 秒，一页 0.93 秒，[不用显卡](#速度)。 |
| **离线** | 选中、输入和听到的内容都不离开电脑。不用注册，程序里[没有联网代码](SECURITY.md)。 |
| **准确** | 用腾讯专门为翻译训练的 Hy-MT3，18 亿参数。[译文质量](#译文质量) |
| **超多语言** | 能读懂 60 多种[语言](#语言)，自动识别，能译成其中 14 种，只用一个 573 MiB 的模型。 |
| **拿来就用** | 一条命令下载好模型，并把桌面的语言当作你的语言。 |
| **快捷键自己定** | 用哪个键[你来选](#使用)，被占用会告诉你。也可以只点文字旁的图标。 |
| **实时字幕** | 电脑正在播放的声音，[边说边译](#实时字幕)成你的语言。 |
| **小巧** | 程序下载只有 3.2 MB，待命时约占 7 MB 内存。 |

<p align="center">
  <picture>
    <source media="(prefers-reduced-motion: reduce)" srcset="site/speed-still.png">
    <img src="site/speed.png" alt="选中一段 73 个词的英文并按下快捷键，0.69 秒后中文译文全部出现；一句短的用了 0.11 秒。" width="720">
  </picture><br>
  <sub>实际速度：画面由程序画出，并按实测的时间播放。处理器是 Ryzen 9 9955HX，没有使用显卡。</sub>
</p>

## 安装

需要：

- Wayland 桌面，见[测试过的桌面](#桌面)。
- 支持 AVX2 或更新指令集的 x86-64 处理器。其他处理器也能运行，但比较慢。
- 翻译时 800 MB 空闲内存，开字幕时 1.3 GB；硬盘 610 MB，加上字幕约 1 GB。
- `libxkbcommon`、`fontconfig`、`curl`，以及一款中文字体，例如思源黑体。

从[最新版本](https://github.com/rexllz/sokuvert/releases/latest)下载 `sokuvert-版本-linux-x86_64.tar.gz`。glibc 2.35 或更新的系统都能运行，例如 Ubuntu 22.04。然后：

```sh
tar -xzf sokuvert-*-linux-x86_64.tar.gz
install -Dm755 sokuvert-*-linux-x86_64/sokuvert ~/.local/bin/sokuvert
sokuvert setup
sokuvert print "この店はどこですか。"
```

`setup` 会下载模型，并把桌面的语言当作你的语言。桌面是中文时，最后一条命令应该输出 `这家店在哪里？`。桌面是英文但想看中文，就运行 `sokuvert language zh`。`sokuvert status` 会列出装好了什么，以及你的桌面能不能显示小窗。

如果终端找不到 `sokuvert`，就把 `~/.local/bin` 加入 `PATH`。也可以用较新的稳定版 Rust 自己编译：`cargo install --locked --git https://github.com/rexllz/sokuvert sokuvert`。

Arch Linux 可以让 pacman 管理 sokuvert。先打包安装，再从 `sokuvert setup` 继续：

```sh
sudo pacman -S --needed git base-devel
git clone --depth 1 https://github.com/rexllz/sokuvert.git
cd sokuvert/packaging/arch
makepkg -si
```

[打包配方](packaging/arch/PKGBUILD)会以当前用户编译已发布的版本、跑一遍测试，安装时才要求输入密码。如果 `~/.local/bin` 里有以前装的，请先删掉。

完全卸载：

```sh
sokuvert set icon off
sokuvert set shortcut default   # 设置过 shortcut-type 和 shortcut-captions 的话，也这样取消
sokuvert stop
rm ~/.local/bin/sokuvert        # 自己编译的用：cargo uninstall sokuvert，Arch 软件包用：sudo pacman -R sokuvert
rm -r ~/.local/share/sokuvert   # 模型和语言设置
```

如果为快捷键在 niri 或 sway 的配置里加过一行，也把它删掉。

## 使用

有两种方式，可以同时用。

**用鼠标。** 打开图标就行，不需要快捷键。GNOME 上用不了：

```sh
sokuvert set icon on
```

以后选中外语文字，鼠标旁就会出现一个小图标。点一下就翻译；不理它，四秒后自己消失。选中你自己的语言、网址或数字时不会出现。

<p align="center"><img src="site/icon.png" alt="选中了两行英文，鼠标旁边有一个带“文”和字母 A 的小图标" width="640"></p>

打开后，sokuvert 会在登录时启动，平时只占约 7 MB 内存，鼠标指到图标上才加载模型。`sokuvert set icon off` 会把两者一起关掉。

**用键盘。** sokuvert 不会自己占用任何按键，由你来选：

```sh
sokuvert set shortcut Alt+T
sokuvert set shortcut-type Alt+Shift+T
```

- GNOME 上立即生效。niri 和 sway 上，命令会给出一行内容，把它加进桌面的配置文件，只需要做一次。
- KDE 和其他桌面不能由 sokuvert 代劳，命令会告诉你在桌面的键盘设置里添加什么。
- 如果桌面已经用了这个键，它会指出在哪里，并且什么都不改。
- 选定以后，其他程序就收不到这个键了。比如 Alt+D 在很多浏览器里是跳到地址栏。

`Alt+T` 翻译选中的文字。`Alt+Shift+T` 打开输入框，边打字边翻译：

<p align="center"><img src="site/typing.png" alt="输入框里是一句中文，下面是英文译文" width="640"></p>

两种小窗里都可以按回车复制、按 Esc 关闭。在终端里用 `sokuvert print "文字"`。全部按键、命令和设置见[使用指南](docs/guide.zh.md)。

### 语言

文字是什么语言会自动判断。所有外语都译成你的语言，你的语言译成英语；如果你的语言就是英语，则译成中文。`sokuvert language` 显示当前的选择，后面加上语言代码就能更改：

```sh
sokuvert language zh       # 都译成中文，中文译成英语
sokuvert language zh ja    # 都译成中文，中文译成日语
```

只想把一段文字译成别的语言，用 `sokuvert print --to fr "文字"`。

可以译成中文、英语、日语、韩语、法语、德语、西班牙语、葡萄牙语、意大利语、荷兰语、瑞典语、俄语、土耳其语和越南语。能读懂的有 60 多种：从公开测试集
[FLORES-200](https://github.com/facebookresearch/flores) 里取 98 种语言各 4 句，译成英语后和人工译文对比，67 种足够接近（chrF 不低于 45，不相关的句子约为 18）。芬兰语、巴斯克语和索马里语等经常译错。

### 实时字幕

先下载一次语音模型（359 MiB），再选第三个快捷键：

```sh
sokuvert setup captions
sokuvert set shortcut-captions Alt+Y
```

播放视频、游戏或通话时按一下，屏幕下方就会用你的语言显示正在说的话。说的是中文、英语、日语还是韩语会自动识别。再按一次关闭；连续 15 分钟完全没有声音也会自动结束。其他语言暂时没有字幕。

<p align="center"><img src="site/captions.png" alt="深色字幕条里的两行中文字幕" width="640"></p>

### 顺手的小细节

- 没译完也可以先点一下，译完的那一刻自动复制。
- 终端和邮件里被折成几行的句子会先接好再翻译，列表和段落保持原样。
- 长译文可以用滚轮翻。
- `cat notes.txt | sokuvert print` 可以翻译整个文件。
- 鼠标可以穿过字幕点到下面的窗口，没人说话时字幕自己隐藏。
- 颜色跟随系统的深色或浅色主题。`sokuvert set` 会列出这一项和其他所有能改的设置，比如字号。
- `sokuvert status` 会告诉你还缺什么，下一步该运行哪条命令。

### 桌面

| 桌面 | 翻译 | 图标 | 字幕 |
| --- | --- | --- | --- |
| niri 26.04 | 支持 | 支持 | 支持 |
| KDE Plasma 和 sway（Ubuntu 24.04 和 26.04 自带的版本） | 支持 | 支持 | 应该能用，未测试 |
| GNOME（Ubuntu 24.04 和 26.04 自带的版本） | 支持 | 不支持 | 不支持 |

niri 是每天在用的。其他桌面用本页的安装包自动测试，没有接真实屏幕。X11 会话用不了。`sokuvert status` 会告诉你，你的桌面支持什么。

GNOME 不允许程序浮在其他窗口上面，也不允许在后台读取选中的文字。所以在 GNOME 上，小窗是一个会短暂取得键盘的普通窗口，也没有图标和字幕。Ubuntu 26.04 自带的 sway 1.11 里，鼠标不动时小窗会出现在屏幕中上方，图标则要等鼠标动一下才出现。

## 译文质量

模型很小，日常文字、文档和消息翻得不错，但仍会出错：遇到人名、游戏或行业术语只能猜，习语和俚语有时会逐字直译。重要内容请自己核对。

这些情况不容易分清：

- 三个词以内的拉丁字母文字。母语是中文时不受影响；母语是德语时，几个德语词可能被当成英语，原样返回。
- 母语是英语时的波兰语、印尼语等。有的句子会被当成英语，译成中文。运行 `sokuvert print --to en "文字"` 就一定译成英语。
- 完全没有假名的日文可能会被当成中文。

说话清楚时字幕跟得上，有配乐也可以。人名容易错，几个人同时说话或声音嘈杂时会漏词。还没说完的那一行会一直变，直到这句话结束。换一种语言说话时，字幕一般两到四秒跟上，这时可能漏掉歌曲和很短的喊话。字幕是一句一句单独翻译的，所以只在某个游戏或行业里才有特定意思的词可能译错。视频自带的字幕如果也在屏幕下方，会被字幕条挡住。

## 速度

在一台 Ryzen 9 9955HX 笔记本上测得，12 个线程，没有用显卡。后两列是同一台电脑不用 AVX-512 的结果。2021 年以后的 Intel 笔记本大多有 AVX-VNNI，更早的电脑大多只有 AVX2。

| 全部译完 | AVX-512 | AVX-VNNI | AVX2 |
| --- | --- | --- | --- |
| 一个词 | 16 毫秒 | 17 毫秒 | 17 毫秒 |
| 13 个词的句子 | 0.11 秒 | 0.12 秒 | 0.12 秒 |
| 71 个词的段落 | 0.67 秒 | 0.73 秒 | 0.76 秒 |
| 290 个词的一页 | 0.93 秒 | 1.1 秒 | 1.2 秒 |
| 2300 个词 | 4.0 秒 | 6.1 秒 | 6.7 秒 |

第一批译文出现得更早：短文字在按下快捷键后 17 毫秒，一页文字 70 毫秒。后台程序还没启动时是 125 毫秒。字幕每半秒更新一次，其中识别约 0.05 秒，翻译一句约 0.1 秒。

能这么快，靠两点：

- **模型小。** 腾讯的 Hy-MT3 专门为翻译训练，有 18 亿参数。AngelSlim 把每个权重压缩到只剩四种取值，所以只占 573 MiB，约为常见 16 位格式的六分之一。
- **用 Rust 专为这一个模型写的引擎。** 上面每种处理器都有一套计算代码，权重按读取顺序排好，几个词共用一趟内存读取。

`sokuvert bench` 可以测你自己的电脑。速度主要取决于处理器读内存有多快，原因见[引擎说明（英文）](docs/engine.md)。

后台程序约占 470 MB 内存，翻译长文时最多约 800 MB，15 分钟不用就自动退出；开着图标时只释放模型，程序留着待命。开着字幕时，有人说话大约占用两个处理器核心，内存约 1 GB，最多 1.3 GB。

## 帮助和参与

怎么报告问题、怎么检查改动，见 [CONTRIBUTING.md](CONTRIBUTING.md)。安全问题请走 [SECURITY.md](SECURITY.md)。

## 许可

Copyright (c) 2026 rexllz。代码使用 [MIT 许可](LICENSE)。

模型都不在这个仓库里，各有自己的许可。翻译模型是腾讯的 [Hy-MT3 1.8B](https://huggingface.co/tencent/Hy-MT3-1.8B)，用的是 AngelSlim 制作的[每个权重 2 位的版本](https://huggingface.co/AngelSlim/Hy-MT3-1.8B-2bit-GGUF)，采用 Apache License 2.0。本项目与腾讯没有关联。

字幕使用 [X-ASR](https://github.com/Gilgamesh-J/X-ASR)，由 k2-fsa 的 [sherpa-onnx](https://github.com/k2-fsa/sherpa-onnx) 转换格式，采用 Apache License 2.0。日语和韩语字幕使用阿里巴巴 FunASR 的 [SenseVoice Small](https://github.com/FunAudioLLM/SenseVoice)，同样由 k2-fsa 转换格式，采用 [FunASR Model License](https://github.com/modelscope/FunASR/blob/main/MODEL_LICENSE)。

如果你的项目基于它，请注明：`Based on [sokuvert](https://github.com/rexllz/sokuvert) by rexllz`
