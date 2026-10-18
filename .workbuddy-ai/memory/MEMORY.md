# Robin / 知更鸟 — 项目长期记忆

## 版本基线

**v0.1.0（2026-10-18）= 第一个可正常使用的版本**，已打 annotated tag 并推到
`https://github.com/hy89/Robin.git`。此后的改动以它为对照。
版本号保持 0.1.0（与 package.json / Cargo.toml 一致），不要为了「1.0」而改。

文档分工（别再把构建细节写回 README）：

| 文件 | 给谁 |
|---|---|
| `README.md` | 用户：功能 / 设备 / 怎么用 / 数据位置 / 已知限制 / 路线 |
| `docs/开发与打包.md` | 开发：环境、跑起来、打包四变体、CUDA 限制、坑、目录结构 |
| `docs/CHANGELOG.md` | 每个版本能做什么、修了什么 |
| `docs/development-log.md` | 每个决策的理由 |
| `docs/TODO.md` | 还没做的（含验收标准） |
| `session.md` | 交接说明 + 已知的坑 |

## 本机开发环境（这台机器上的固定事实）

- 仓库在 `F:\desktop\my_business\Robin`（**项目侧产物全在 F 盘**：`node_modules`、`src-tauri/target`、`dist`）
- 工具链：Node 22.22.2 / npm 10.9.7、rustc+cargo 1.99.0（msvc）、MSVC 14.44（VS 2022 Community）、
  Windows SDK 10.0.26100、WebView2 Runtime 155、Python 3.13.14
- npm 源 = `https://registry.npmmirror.com`

## 代理

- **Clash Verge（`verge-mihomo.exe`），混合端口 `127.0.0.1:7897`**，HTTP 与 SOCKS5 都通
- cargo 认 `HTTP_PROXY`/`HTTPS_PROXY`/`http_proxy`/`https_proxy`；Tauri 下 NSIS 用的 `ureq` 也认这几个
- 不需要改任何 config 文件，命令行前 `export` 即可
- Tauri 另有镜像开关：`TAURI_BUNDLER_TOOLS_GITHUB_MIRROR`、
  `TAURI_BUNDLER_TOOLS_GITHUB_MIRROR_TEMPLATE`（占位符 `<owner>` `<repo>` `<version>` `<asset>`，优先级更高）

## ⚠️ 最重要的坑：cargo 构建/测试不能在后台任务里跑

- **症状**：rustc 进程 CPU 冻结在 0.0x 秒、工作集仅 ~14 MB、线程 `Suspended`，输出停在某个 crate 后
  十几分钟零进展。**不是慢，是进程被挂起。**
- **规律**：后台任务执行 → 3 次全部冻住（含 1 次非沙箱）；**前台 + 非沙箱** → 全部正常
- **结论**：本机跑 `cargo build` / `cargo check` / `cargo test` / `tauri build`，一律**前台 + 非沙箱**，
  并把输出重定向到文件（不要 pipe 给 tail），便于中途观察
- 诊断手法：`ls -lt src-tauri/target/debug/deps` 看 mtime 是否在动；
  `Get-Process -Id <pid> | Select CPU,WorkingSet,Threads` 看 CPU 是否冻结
- 已排除：内存（32 G 总 / 18 G 空闲）、`RUSTC_WRAPPER`（无）、cargo config（无）、磁盘（1.3 T 空闲）

## 验证过的基线（2026-10-18）

`cargo check --all-targets` 0 warning / 0 error；`cargo test --lib` **149 passed**；
`npx tsc --noEmit` 无错；`npm run build` JS 292.2 KB / CSS 26.7 KB。

## ⚠️ 纪要的输出上限：不要再写死

分段提取曾经写死 `MAP_MAX_TOKENS = 1024`，长音频（五六万字切 10 段）必然报
「模型输出被长度上限截断」。不是上下文不够 —— Agnes 2.5 Flash 上下文 512K、最大输出 65.5K。
是 1024 太小，会「先想后说」的模型把 token 花在推理上，正文为空而 `finish_reason=length`。

- 输出上限是参数 `config.summary_max_tokens`（默认 8192，下限 256），map 与 final 共用。
- **单段失败要「劈半重试」，绝不能「跳过」**：`extract_chunk()` 递归劈
  （6000→3000→1500→750，`MIN_SPLIT_CHARS=800` 兜底）。跳过等于纪要少一块内容而用户
  不知道，比报错更糟。真劈到最小粒度仍失败才计数，并在纪要末尾标注「有 N 处内容未能提取」。
- 汇总输入有上界：`condense()` 在要点总量 > 24000 字符时按每 4 段一轮合并。
- 段数不是固定值：`CHUNK_SIZE = 6000` 字符/段。
- 报错文案必须指向可调参数（设置 → 单次输出上限）。
- `max_tokens` 是**每次请求**的参数，不是累计额度；调大不会多花钱。

## 几条改代码时必须记住的约定

- **侧栏只在 `historyVersion` 变化时重拉列表** → 任何写操作（生成纪要 / 重新转写 / 改名 / 删除）
  成功后都要 `session.refreshHistory()`，否则界面要等重启才更新。
- **取消 ≠ 失败**：`JobPhase` 有独立的 `"cancelled"`。取消时不写 transcript.md / summary.md。
- **`transcribed`（转写是否执行过）和 `has_transcript`（正文非空）是两个字段**，别合并。
- **动 `SCHEMA` 必须把 `SCHEMA_VERSION` +1**（当前 4），索引是可重建的派生数据。
- **桌面端只显示一句人话的错误**（`summary.rs` 的 `status_hint` / `transport_hint`），
  原始 URL / 状态码 / 响应体只进日志；弹窗按钮打开**日志文件**而不是目录。
- **错误归类不能只看状态码**：地址写错时请求会打到 CDN/WAF/网关，它们照样回 401/403/404/405。
  必须先 `looks_like_api_error(响应体)` 判断是不是模型服务给的错误，再决定措辞。
  ⚠️ 也不能靠 Content-Type 判断（OpenAI 用 `text/plain` 返回 JSON）。
- **`cancel` 模块的单测必须串行**（`SERIAL` 锁）—— 全局状态 + 并行测试会互相踩。
- **日志只记能回答具体排查问题的东西**：ASR 的 stderr 成功时**不要记**
  （一次 258 段转写有 5 万字符的 `building graph` 噪音），失败时才记。
  但纪要的响应要记 `finish_reason` + 正文开头 200 字符 —— 模型偶尔回「全是无」的空壳。
- **纪要 `temperature` 固定 0**，且转写长而纪要短（<80 字符）时重试一次。
- **详情页是 `<pre>`**：写进 `summary.md` 的空行会原样显示，落盘和读回都要 `trim()`。
- **导出格式按目标路径扩展名分流**（`export::export`），后端不认前端按钮。
  认不出的后缀一律 Markdown。
- **DOCX 里每开一篇列表都要发一套独立编号**，否则两篇会连号（1,2,3…）；
  中文要单独指定 `eastAsia` 字体；样式用 Word 内置 `Heading 1/2`。
  加 `docx-rs` 时用 `--no-default-features`。

## 打包产物（2026-10-17）

对外只发两个：`npm run build:universal` → `Robin_0.1.0_x64-setup.exe`（243.87 MiB）；
`npm run build:cuda` → `Robin (CUDA)_0.1.0_x64-setup.exe`（615.00 MiB）。
都在 `src-tauri/target/release/bundle/nsis/`。release 全量编译约 7 分钟。

**通用版的 `productName` 就是 `Robin`**（不带括号后缀）；只有 CUDA / Vulkan 这类特定版本带后缀。
`identifier` 各变体仍独立（`com.robin.desktop.universal` 等）——它决定配置与历史数据目录，别乱改。

**最新安装包（2026-10-17 17:10）**：`Robin_0.1.0_x64-setup.exe`，256,170,040 B（244.30 MiB），
SHA256 `d285368d328de1b4b8280820c3f73abbe76c607985efed2e8d41a06755d0c1f3`。
CUDA 变体**未重打**（用户没要求）。

## 默认提示词：必须兼容「不是会议」的音频

用户丢进来的音频常是课程 / 演讲 / 播客 / 口述文稿。早期默认提示词只认会议格式
（三个小节），模型就真的回三个「无」—— 用户完全分不清是模型偷懒还是内容不值得总结。

现在默认提示词让模型**先判断体裁**：

- 会议 → `## 会议结论 / ## 待办事项 / ## 待确认事项`
- 非会议 → `## 主要内容 / ## 要点`

并明确禁止「把本该有内容的一节写成无」。`map_prompt` 同样要兼容两种体裁。
用户改了自定义 `summary_prompt` 后默认提示词不生效，要「恢复默认」。

## ⚠️ 裸 `cargo build --release` 不会拷 Vulkan 兄弟引擎

`npm run build:exe` 只按**基座** `tauri.conf.json` 的 `externalBin` 拷主引擎，
通用版多出来的 `llama-funasr-sensevoice-vulkan.exe` 不会进 `target/release`。
要给用户测通用版（走 Vulkan），必须用：

```bash
npx tauri build --no-bundle --config src-tauri/tauri.universal.conf.json
```

## 用户偏好

- **不要自动打包安装包**；CUDA 版必须等他明确要求再打。平时只重建 `target/release/robin.exe` 让他实机测。
- 要**独立思考**，明确说过「不要我说什么就是什么」——有判断直说并给理由。

## 磁盘占用

C 盘上属于本项目的：`~/.cargo/registry` ≈ 1.0 GB（crate 缓存）、`%LOCALAPPDATA%\tauri\NSIS` 7.9 MB。
可回收：删 `~/.cargo/registry` 或 `npm cache clean --force`（下次构建会重新下载）。
