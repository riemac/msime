# Linux 中文输入研究分支

`research/linux-input` 记录基于 [linux-v0.20.0](https://github.com/metasequoiaime/msime/releases/tag/linux-v0.20.0) 的两项改动。基线提交为 `4d61487564dbc31b290427235948931d29ee38e1`。本分支面向 Linux、Fcitx 5 和 X11。主分支保留上游代码，便于后续同步。

## 候选窗

普通单行由 Fcitx ClassicUI 绘制。展开时交给水杉的 X11 原生窗口，保留拼音和数字选词。展开面板自带明暗配色，单行可另装 [Fcitx 微信主题](https://github.com/witt-bit/fcitx5-theme-wechat)。

复现时，在 Fcitx 进程中设置 `MSIME_FCITX5_THEME_AUTOGENERATE=0`，启用全拼、横排、展开候选和减号等号翻页。测试时 `candidate_page_size` 和 `candidate_columns` 均为 7。无需改动全局键盘映射。

| 有多行候选时 | 行为 |
|---|---|
| `=`、`Shift + =` 或小键盘 `+` | 展开并移到下一行，继续按则继续下移 |
| `-` | 上移一行 |
| `↓` 或 `Tab` | 从单行展开，保持当前行 |
| 数字键或空格 | 选中当前行的对应项或高亮项 |
| `Esc` | 收起，保留拼音 |

云候选可选。开启后，首行通常先显示六个本地词，另留一个位置。返回的词已存在时不重复显示。测试时检查云响应前后第二行的候选身份、编号和高亮是否稳定，并确认无组字时可以正常输入加号。可在隔离 X11 会话中测试，避免读写日常词库。详见[网格设计记录](../.agents/notes/implemented/feature/2026-12-30-fcitx-compact-grid.md)。

## 选词延迟

调频路径会重复打开主词库。此分支分别复用空闲的读连接与写连接，沿用原先的事务边界和自动学习规则。文件替换、权限变化和缓存关闭会使旧连接失效。实现使用 Unix 文件元数据，其他平台在集成前需要适配。详见[连接复用记录](../.agents/notes/implemented/architecture/2026-12-30-linux-ranking-connections.md)。

两版均保留网格、自动调频、纠错和本地模型。用独立的 X11、D-Bus 及合成词库，从同一快照开始，按原版、优化版、优化版、原版的顺序运行。第二组反转词序。通过 XTest 发出按键，在 GTK 3 中分别记录 `changed` 和 `after-paint`。每版 72 次选词，空格、数字 1、数字 2 各 24 次。两版上屏文字逐项一致。

| 从按键到 | 原版中位数 | 优化版中位数 | 原版 P95 | 优化版 P95 |
|---|---:|---:|---:|---:|
| 文字进入输入框 | 6.64 ms | 3.99 ms | 22.47 ms | 22.32 ms |
| GTK 完成本帧绘制 | 18.95 ms | 15.41 ms | 38.62 ms | 35.99 ms |

这是单机观察。优化版使用本机编译的 Host API 和动态链接的 ONNX Runtime，构建差异也可能影响结果。空格和数字 1 的改善在另一组按键节奏下仍可观察，数字 2 和连续拼音没有稳定提速。未测量远程桌面传输和屏幕扫描时间。

## 复查

从仓库根目录查看两次改动，运行调频与连接生命周期相关测试。

```sh
git log --oneline 4d61487564dbc31b290427235948931d29ee38e1..HEAD
cargo test --locked -p msime-engine --lib user_dictionary::ranking
cargo test --locked -p msime-engine --lib session::learning
```

Linux 宿主依赖和构建入口见 [Linux 说明](../platforms/linux/README.md)。启用逐键神经重排时，需要为 Host API 开启 `onnx-rerank`，并按照 [ONNX 重排模块](../crates/onnx-rerank/Cargo.toml) 的要求准备运行库。复查时需记录实际加载的模型、构建参数、词库快照、是否开启云候选和输入速度。用隔离数据选择一次第二位的汉字，再分别重启优化版和原版，核对词频提升是否保留。

后续优先区分非首选词的耗时来自调频写入、首次造词还是画面更新。异步学习仍处于研究阶段，当前提交路径保持同步。
