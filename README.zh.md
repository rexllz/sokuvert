<h1 align="center"><img src="docs/banner.svg" alt="sokuvert：选中文字，立刻看到译文。中英互译，离线运行。" width="100%"></h1>

<p align="center">
  <a href="README.md">English</a> ·
  <a href="#安装">安装</a> ·
  <a href="#使用">使用</a> ·
  <a href="docs/guide.zh.md">使用指南</a> ·
  <a href="#速度">速度</a> ·
  <a href="SECURITY.md">隐私（英文）</a>
</p>

## sokuvert 是什么？

不用离开正在用的程序，就能把中文看成英文，或把英文看成中文。

1. **选中**任何地方的文字。
2. **按**快捷键，译文出现在鼠标旁边。
3. **点**译文就复制，点别处就关闭。

它在你自己的处理器上离线运行，选中和输入的内容都不会离开这台电脑。日语、韩语和[其他语言](#其他语言)可以另外添加。

<p align="center"><img src="docs/selection.png" alt="选中了三行英文更新说明，鼠标下方的深色小窗里是中文译文" width="640"></p>

## 安装

需要：

- 支持 `zwlr_layer_shell_v1`、`ext_data_control_v1` 和 `wp_viewporter` 的 Wayland 桌面。已在 niri 26.04 上测试。GNOME 没有 layer shell，用不了。
- 支持 AVX2 或更新指令集的 x86-64 处理器。其他处理器也能运行，但比较慢。
- 运行时 400 MB 空闲内存，320 MB 硬盘空间。
- 较新的稳定版 Rust、`libxkbcommon`、`fontconfig`、`curl`，以及一款中文字体，例如思源黑体。

```sh
cargo install --locked --git https://github.com/rexllz/sokuvert sokuvert
sokuvert setup
sokuvert print "Where is this shop?"
```

`setup` 会先请你接受[模型的许可](#许可)，再下载模型。最后一条命令应该输出 `这家店在哪里？`。

完全卸载：

```sh
sokuvert stop
cargo uninstall sokuvert
rm -r ~/.local/share/sokuvert
```

## 使用

在桌面的快捷键设置里绑定两个空闲的按键。niri 的写法如下，放进已有的 `binds` 里：

```kdl
Alt+T repeat=false { spawn "sokuvert"; }
Alt+Shift+T repeat=false { spawn "sokuvert" "type"; }
```

如果桌面找不到命令，就写完整路径，通常是 `~/.cargo/bin/sokuvert`。同一个快捷键也用来关闭小窗，所以 `repeat=false` 不能省。

`Alt+T` 翻译选中的文字。`Alt+Shift+T` 打开输入框，边打字边翻译：

<p align="center"><img src="docs/typing.png" alt="输入框里是一句中文，下面是英文译文" width="640"></p>

两种小窗里都可以按回车复制、按 Esc 关闭。在终端里用 `sokuvert print "文字"`。全部按键、命令和设置见[使用指南](docs/guide.zh.md)。

### 其他语言

下载一次其他语言的模型（1.3 GiB），并写上你会读到的语言：

```sh
sokuvert setup ja ko
```

它会问你想看哪种语言。之后 `Alt+T` 就会把日语和韩语译成这种语言，中英互译和以前一样快。文字是什么语言会自动判断。全部语言代码见 `sokuvert help`。

### 实时字幕

先下载一次语音模型（130 MiB），再给 `sokuvert captions` 绑定第三个快捷键：

```sh
sokuvert setup captions
```

播放视频、游戏或通话时按一下，屏幕下方就会用另一种语言显示正在说的话。说的是中文还是英文会自动识别。再按一次关闭。

要看日语或韩语影片，再运行 `sokuvert setup ja ko`。它会另外下载一个 229 MiB 的语音模型，字幕会自动切换过去，也会自动切回来。其他语言暂时没有字幕。

<p align="center"><img src="docs/captions.png" alt="深色字幕条里的两行中文字幕" width="640"></p>

## 译文质量

中英文模型很小，只有 5 亿参数。日常文字、文档和消息翻得不错，但仍会出错，遇到人名、游戏或行业术语只能猜。重要内容请自己核对。

没有下载其他语言的模型时，小窗会说明这是什么语言、运行什么命令来添加，不会乱编。有两种情况不容易分清：

- 只有几个词的法语或德语看起来像英语。在 `setup` 里写上这些语言，四个词就够判断。
- 完全没有假名的日文可能会被当成中文。

说话清楚时字幕跟得上，有配乐也可以。人名容易错，几个人同时说话或声音嘈杂时会漏词。还没说完的那一行会一直变，直到这句话结束。换一种语言说话时，字幕一般两到四秒跟上，这时可能漏掉歌曲和很短的喊话。

## 速度

在一台 Ryzen 9 9955HX 笔记本上测得，12 个线程，没有用显卡：

| | 时间 |
| --- | --- |
| 从按下快捷键到出现第一批译文 | 15 毫秒 |
| 同上，但后台程序还没启动 | 58 毫秒 |
| 4 个词的问句，全部译完 | 30 毫秒 |
| 77 个词的段落，全部译完 | 0.6 秒 |
| 2300 个词的长文，全部译完 | 4.4 秒 |

使用其他语言的模型时：

| | 时间 |
| --- | --- |
| 一句日语问句，全部译完 | 0.12 秒 |
| 四句话的日语段落，全部译完 | 1.6 秒 |
| 五分钟没用过，重新加载模型 | 0.12 秒 |

实际速度主要取决于处理器读内存有多快。原因和自己测量的方法见[引擎说明（英文）](docs/engine.md)。

其他语言的模型使用时占 1.4 GB 内存，五分钟不用就释放。

开着字幕时，大约一直占用一个处理器核心和 600 MB 内存。装了日语和韩语的语音模型后多占约 240 MB；有人说日语或韩语时，占用两到三个核心和 1.7 GB，大部分是那个大的翻译模型。

## 帮助和参与

怎么报告问题、怎么检查改动，见 [CONTRIBUTING.md](CONTRIBUTING.md)。安全问题请走 [SECURITY.md](SECURITY.md)。

## 许可

代码使用 [MIT 许可](LICENSE)。

模型都不在这个仓库里，各有自己的许可。中英文模型是 rikai LLC 的[Rikai Chinese-English Translation 0.5B](https://huggingface.co/rikai-translate/Rikai-Chinese-English-Translation-0.5B)，使用[rikAI Community License](https://huggingface.co/rikai-translate/Rikai-Chinese-English-Translation-0.5B-GGUF/blob/c99633c68181657a7dfc3abb3d88001e5114aacd/LICENSE)：个人使用和学习免费，年收入不超过 30 万美元的个人和组织也免费，其他情况要向 rikai 购买商业许可。本项目与 rikai 没有关联。

其他语言使用腾讯的 [Hy-MT3 1.8B](https://huggingface.co/tencent/Hy-MT3-1.8B)，采用 Apache License 2.0。

字幕使用 [X-ASR](https://github.com/Gilgamesh-J/X-ASR)，由 [k2-fsa](https://github.com/k2-fsa/sherpa-onnx) 转换格式，采用 Apache License 2.0。日语和韩语字幕使用阿里巴巴 FunASR 的 [SenseVoice Small](https://github.com/FunAudioLLM/SenseVoice)，同样由 k2-fsa 转换格式，采用 [FunASR Model License](https://github.com/modelscope/FunASR/blob/main/MODEL_LICENSE)。
