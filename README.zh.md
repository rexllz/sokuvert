<h1 align="center"><img src="docs/banner.svg" alt="sokuvert：选中文字，立刻看到译文。支持多种语言，离线运行。" width="100%"></h1>

<p align="center">
  <a href="README.md">English</a> ·
  <a href="#安装">安装</a> ·
  <a href="#使用">使用</a> ·
  <a href="docs/guide.zh.md">使用指南</a> ·
  <a href="#速度">速度</a> ·
  <a href="SECURITY.md">隐私（英文）</a>
</p>

## sokuvert 是什么？

不用离开正在用的程序，就能看懂别的语言。

1. **选中**任何地方的文字。
2. **按**快捷键，译文出现在鼠标旁边。
3. **点**译文就复制，点别处就关闭。

一个 440 MiB 的模型就能翻译[多种语言](#语言)。它在你自己的处理器上离线运行，选中和输入的内容都不会离开这台电脑。

<p align="center"><img src="docs/selection.png" alt="选中了三行英文更新说明，鼠标下方的深色小窗里是中文译文" width="640"></p>

## 安装

需要：

- 支持 `zwlr_layer_shell_v1`、`ext_data_control_v1` 和 `wp_viewporter` 的 Wayland 桌面。已在 niri 26.04 上测试。GNOME 没有 layer shell，用不了。
- 支持 AVX2 或更新指令集的 x86-64 处理器。其他处理器也能运行，但比较慢。
- 运行时 500 MB 空闲内存，470 MB 硬盘空间。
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

完全卸载：

```sh
sokuvert stop
rm ~/.local/bin/sokuvert        # 自己编译的用：cargo uninstall sokuvert
rm -r ~/.local/share/sokuvert   # 模型和语言设置
```

## 使用

在桌面的快捷键设置里绑定两个空闲的按键。niri 的写法如下，放进已有的 `binds` 里：

```kdl
Alt+T repeat=false { spawn "sokuvert"; }
Alt+Shift+T repeat=false { spawn "sokuvert" "type"; }
```

如果桌面找不到命令，就写完整路径，例如 `/home/you/.local/bin/sokuvert`。同一个快捷键也用来关闭小窗，所以 `repeat=false` 不能省。

`Alt+T` 翻译选中的文字。`Alt+Shift+T` 打开输入框，边打字边翻译：

<p align="center"><img src="docs/typing.png" alt="输入框里是一句中文，下面是英文译文" width="640"></p>

两种小窗里都可以按回车复制、按 Esc 关闭。在终端里用 `sokuvert print "文字"`。全部按键、命令和设置见[使用指南](docs/guide.zh.md)。

### 语言

文字是什么语言会自动判断。所有外语都译成你的语言，你的语言译成英语；如果你的语言就是英语，则译成中文。`sokuvert language` 显示当前的选择，后面加上语言代码就能更改：

```sh
sokuvert language zh       # 都译成中文，中文译成英语
sokuvert language zh ja    # 都译成中文，中文译成日语
```

只想把一段文字译成别的语言，用 `sokuvert print --to fr "文字"`。

可以译成中文、英语、日语、韩语、法语、德语、西班牙语、葡萄牙语、意大利语、荷兰语、瑞典语、俄语、土耳其语和越南语。原文还可以是阿拉伯语、印地语等更多语言。

### 实时字幕

先下载一次语音模型（359 MiB），再给 `sokuvert captions` 绑定第三个快捷键：

```sh
sokuvert setup captions
```

播放视频、游戏或通话时按一下，屏幕下方就会用你的语言显示正在说的话。说的是中文、英语、日语还是韩语会自动识别。再按一次关闭。其他语言暂时没有字幕。

<p align="center"><img src="docs/captions.png" alt="深色字幕条里的两行中文字幕" width="640"></p>

## 译文质量

模型很小，日常文字、文档和消息翻得不错，但仍会出错，遇到人名、游戏或行业术语只能猜。重要内容请自己核对。

有两种情况不容易分清：

- 只有几个词的法语或德语看起来像英语。在[设置](docs/guide.zh.md#设置)里写上常见的语言，四个词就够判断。
- 完全没有假名的日文可能会被当成中文。

说话清楚时字幕跟得上，有配乐也可以。人名容易错，几个人同时说话或声音嘈杂时会漏词。还没说完的那一行会一直变，直到这句话结束。换一种语言说话时，字幕一般两到四秒跟上，这时可能漏掉歌曲和很短的喊话。

## 速度

在一台 Ryzen 9 9955HX 笔记本上测得，12 个线程，没有用显卡。右列是同一台电脑不用 AVX-512 的结果，很多处理器没有这个指令集。

| 全部译完 | AVX-512 | AVX2 |
| --- | --- | --- |
| 一个词 | 11 毫秒 | 15 毫秒 |
| 13 个词的句子 | 0.09 秒 | 0.12 秒 |
| 71 个词的段落 | 0.44 秒 | 0.58 秒 |
| 290 个词的一页 | 0.78 秒 | 1.4 秒 |
| 2300 个词 | 3.5 秒 | 8.8 秒 |

第一批译文出现得更早：短文字在按下快捷键后 15 毫秒，一页文字 70 毫秒。后台程序还没启动时是 135 毫秒。字幕每半秒更新一次，其中识别约 0.05 秒，翻译一句约 0.1 秒。

`sokuvert bench` 可以测你自己的电脑。速度主要取决于处理器读内存有多快，原因见[引擎说明（英文）](docs/engine.md)。

后台程序约占 340 MB 内存，翻译长文时最多约 680 MB，15 分钟不用就自动退出。开着字幕时，大约占用一到两个处理器核心和 800 MB 内存。

## 帮助和参与

怎么报告问题、怎么检查改动，见 [CONTRIBUTING.md](CONTRIBUTING.md)。安全问题请走 [SECURITY.md](SECURITY.md)。

## 许可

Copyright (c) 2026 rexllz。代码使用 [MIT 许可](LICENSE)。

模型都不在这个仓库里，各有自己的许可。翻译模型是腾讯的 [Hy-MT3 1.8B](https://huggingface.co/tencent/Hy-MT3-1.8B)，用的是 AngelSlim 制作的[每个权重 1.25 位的版本](https://huggingface.co/AngelSlim/Hy-MT3-1.8B-1.25bit-GGUF)，采用 Apache License 2.0。本项目与腾讯没有关联。

字幕使用 [X-ASR](https://github.com/Gilgamesh-J/X-ASR)，由 [k2-fsa](https://github.com/k2-fsa/sherpa-onnx) 转换格式，采用 Apache License 2.0。日语和韩语字幕使用阿里巴巴 FunASR 的 [SenseVoice Small](https://github.com/FunAudioLLM/SenseVoice)，同样由 k2-fsa 转换格式，采用 [FunASR Model License](https://github.com/modelscope/FunASR/blob/main/MODEL_LICENSE)。

如果你的项目基于它，请注明：`Based on [sokuvert](https://github.com/rexllz/sokuvert) by rexllz`
