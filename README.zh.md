<h1 align="center"><img src="docs/banner.svg" alt="sokuvert：选中文字，立刻看到译文。中英互译，离线运行。" width="100%"></h1>

<p align="center">
  <a href="README.md">English</a> ·
  <a href="#安装">安装</a> ·
  <a href="#使用">使用</a> ·
  <a href="#设置">设置</a> ·
  <a href="#速度">速度</a> ·
  <a href="SECURITY.md">隐私（英文）</a>
</p>

## sokuvert 是什么？

给在 Linux 上同时读写中文和英文的人用。在任何程序里选中文字，按一下快捷键，译文就出现在鼠标旁边。模型在你自己的处理器上运行，选中和输入的内容都不会离开这台电脑。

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

| 命令 | 作用 |
| --- | --- |
| `sokuvert` | 翻译选中的文字。中文译成英文，其他译成中文。 |
| `sokuvert type` | 打开输入框，边打字边翻译，支持输入法。 |
| `sokuvert print [文字]` | 在终端输出译文，也可以从标准输入读取。 |
| `sokuvert stop` | 结束后台程序，释放内存。 |

在小窗里：

| 操作 | 结果 |
| --- | --- |
| 点译文，或按 Enter、Ctrl+C | 复制译文并关闭 |
| 点别的地方，或按 Esc、再按一次快捷键 | 关闭 |
| 滚轮，或 Page Up、Page Down | 滚动很长的译文 |
| 在输入框里按 Shift+Enter | 换行 |

<p align="center"><img src="docs/typing.png" alt="输入框里是一句中文，下面是英文译文" width="640"></p>

第一次使用时会启动一个后台程序，把模型留在内存里。15 分钟不用就自动退出；如果剪贴板里还是它提供的译文，就会继续留着。

## 译文质量

模型很小，只有 5 亿参数。日常文字、文档和消息翻得不错，但仍会出错，遇到人名、游戏或行业术语只能猜。重要内容请自己核对。

它只懂中文和英文。选中其他文字（例如日文、俄文）时，小窗会直接说明，不会乱编。法语、德语等拉丁字母的语言仍会交给模型，结果不好。

## 设置

设置都是可选的，写在 `~/.config/sokuvert/config`，执行 `sokuvert stop` 后生效。

```ini
# dark 深色，light 浅色，auto 跟随桌面
theme = auto
font-size = 15
# 颜色写成 #rrggbb 或 #rrggbbaa
background = #282828f5
text = #ebdbb2
muted = #928374
accent = #a9b665
# 多少分钟不用后退出
keep-minutes = 15
# 使用的处理器核心数，默认是四分之三
threads = 6
# 选中日文、俄文等其他文字时，不显示提示，改为执行这个命令
other = my-other-translator --from-selection
# 模型文件放在别处
model = /data/models/rikai-0.5b-q4_k_m.gguf
```

## 速度

在一台 Ryzen 9 9955HX 笔记本上测得，12 个线程，没有用显卡：

| | 时间 |
| --- | --- |
| 从按下快捷键到出现第一批译文 | 15 毫秒 |
| 同上，但后台程序还没启动 | 58 毫秒 |
| 4 个词的问句，全部译完 | 30 毫秒 |
| 77 个词的段落，全部译完 | 0.6 秒 |
| 2300 个词的长文，全部译完 | 4.4 秒 |

实际速度主要取决于处理器读内存有多快。原因和自己测量的方法见[引擎说明（英文）](docs/engine.md)。

## 帮助和参与

怎么报告问题、怎么检查改动，见 [CONTRIBUTING.md](CONTRIBUTING.md)。安全问题请走 [SECURITY.md](SECURITY.md)。

## 许可

代码使用 [MIT 许可](LICENSE)。

模型不在这个仓库里，有自己的许可。它是 rikai LLC 的[Rikai Chinese-English Translation 0.5B](https://huggingface.co/rikai-translate/Rikai-Chinese-English-Translation-0.5B)，使用[rikAI Community License](https://huggingface.co/rikai-translate/Rikai-Chinese-English-Translation-0.5B-GGUF/blob/c99633c68181657a7dfc3abb3d88001e5114aacd/LICENSE)：个人使用和学习免费，年收入不超过 30 万美元的个人和组织也免费，其他情况要向 rikai 购买商业许可。本项目与 rikai 没有关联。
