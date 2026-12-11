# 7paws 任务通知

此扩展给 Tauri 版本的 7paws 增加只读气泡。没有配对文件时不联网。猫咪退出后不会影响 Hub 或其他电脑。

## 配对

1. 在主机的 Hub 为每台设备生成单独的配对文件。通过安全渠道交给对应设备，不要把配对文件提交到 Git 或聊天中。
2. 在增强版 7paws 中右键小猫，找到「AI 任务通知」，选择「导入配对文件并连接」。确认显示「已连接 · 只接收通知」。
3. 从 Hub 发送一条测试通知。「接收通知」开关可暂停连接。彻底撤销访问时，请在 Hub 撤销设备凭据。

设置窗只显示状态。导入会替换该用户之前的连接配置，并将令牌保存到本机独立 JSON 文件中。macOS 文件路径为 `~/Library/Application Support/7paws/ai-link.json`，仅当前用户可读写。Windows 文件位于 `%APPDATA%\7paws\ai-link.json`，使用当前用户的目录权限。程序启动时也会从此位置加载配置。直接编辑文件后，请重启 7paws。

配对 JSON 包含 `enabled`、`url`、`device_id` 和 `token`。同机测试地址为 `ws://127.0.0.1:17654/v1/events`。其他电脑需使用 `wss://主机名:端口/v1/events`，主机名必须匹配证书，且客户端系统须信任签发机构。地址中禁止携带凭据、查询参数和片段。设备标识允许 1 至 64 个 ASCII 字母、数字、点、下划线或连字符，令牌为 32 至 512 个可见 ASCII 字符。

## 展示与隐私

- WebSocket 只发送首次认证和保活帧。没有聊天输入、执行命令或远程审批功能。
- 仅处理版本 1 的已知事件。摘要作为纯文字显示，最多 100 个字符，不朗读，不保留消息历史。是否允许发送摘要由 Hub 控制。
- 同一回合只保留最新状态。最近 512 个事件 ID 用于去重，排队上限为 32 条。等待授权、等待回答的提醒优先，直到同一回合收到处理或结束信号。并发等待轮流展示。
- 中断只撤下对应回合的气泡。连接断开会清空会话提醒。断线后重连间隔逐步延长至 30 秒，认证失败后每 30 秒重试。定时提醒保留原有的 10 秒显示时间。
- 小猫隐藏时不会强制显示。配对文件含密钥，泄露时请在 Hub 撤销并重新配对。端口和证书由主机配置，客户端不开放监听端口。

## 验证与维护

在仓库根目录运行

```sh
cargo test --locked --manifest-path extensions/ai-link/Cargo.toml
cargo clippy --locked --manifest-path extensions/ai-link/Cargo.toml --all-targets -- -D warnings
npm run build
cargo check --locked --manifest-path src-tauri/Cargo.toml
```

只在合成数据环境运行端到端示例。以下命令认证后输出 READY，随后将两条测试事件的来源、状态和摘要打印到终端。超时时间为 40 秒。

```sh
cargo run --locked --manifest-path extensions/ai-link/Cargo.toml --example smoke -- /path/to/test-profile.json 2
```

`src/lib.rs` 管理协议、端点验证、鉴权和心跳，`src/queue.rs` 管理并发队列。这两部分不依赖 Tauri。Tauri 生命周期、重连和配置写入位于 `src-tauri/src/ai_link.rs`。前端入口是 `settings.ts` 和 `bubble.ts`，接入原设置面板及提醒窗口。原生版需另接生命周期和绘制接口。

## 跟进上游

保留 main 与上游同步，增强版从 enhanced 构建。先用以下只读比较预判冲突。merge-tree 只创建 Git 对象，不改动工作区。

```sh
git fetch upstream main
git log --oneline main..upstream/main
git merge-tree --write-tree enhanced upstream/main
```

更新时先把 main 快进到已审核的上游提交。基于 enhanced 建立新的 sync/upstream-* 分支，再合并上游、解决冲突。不要强推增强分支。针对合并后的分支执行 AI Link compatibility 工作流和真机冒烟测试，检查连接、重连、双会话等待、普通提醒、鼠标穿透和上游渲染，再通过 PR 合入 enhanced。工作流手动运行时会额外检查与当前上游的可合并性，不自动发布。

使用锁定的前端依赖，增强版打包命令如下。

```sh
npm ci --ignore-scripts --replace-registry-host=always --registry=https://registry.npmjs.org
npm run tauri -- build --config extensions/ai-link/tauri.ai.json --bundles app
```

Windows 把最后一个参数换成 nsis。macOS 的增强版有独立应用标识，仍与原版共用猫咪外观配置。建议切换前从菜单栏退出原版。请勿同时运行两份全局键鼠监听程序。

检查更新仅在用户点击时访问 byttao/7paws 的正式 Release，接受 ai-v0.6.0-ai.1 格式的增强版标签。基础版本源自上游，修订号在 releases.ts 中维护。增强版使用 ai-v 前缀，避免触发上游 v* 发布任务。Native 版本尚未启用此逻辑。

## macOS 权限引导与测试模式

普通启动保留键鼠动画。右键猫咪，设置首屏的「打字动画」会分别检测设备控制（旧版系统称为辅助功能）和输入监控。「打开」跳转至对应的系统设置页面，授权仍由用户本人完成。未授权时小猫上方还有通往下一项的快捷入口。切回应用会重新检测。两项授权完成后仍未启动监听，请彻底退出并重新打开这个版本。应用不会自动更改隐私开关。

- `--notifications-only` 仅接收通知，不注册全局键鼠监听，不显示打字动画。普通双击启动不需要此参数。
- `--show-settings` 在 macOS 启动后显示设置面板。
- `SEVENPAWS_NOTIFY_PROFILE` 接受一个独立的绝对目录，测试偏好和凭据写入下面的 7paws 子目录。启动增强版不会自动把旧版开机项改指向自己。

## 分设备显示

在主机端 2.3 或更高版本的「推送内容」中，为已配对设备分别选择会话名称、项目名称、执行耗时和结果摘要。旧版客户端仍能展示兼容文本，本版将用时放在状态行右侧，名称、项目与摘要分行排版。只在服务端已授权时才会收到对应内容。摘要由本机自动提取，可能包含敏感内容，建议仅在可信设备上开启。

## 气泡停留时间

右键打开设置，可为 AI 任务结果和本机定时文字提醒分别选择 3–60 秒，默认 8 秒和 10 秒。拖动滑块后松手即保存，下次弹出时生效。「恢复默认」同时还原两项。该设置写在本机偏好目录的 `bubble-timing.json`，独立于密钥、Hub 和提醒间隔。进度状态维持 3 秒；等待授权和回答的提醒保留至处理结束，并发等待轮流展示。

## macOS 授权排查

设置页显示的是当前应用进程检测到的可用权限。猫咪上方的快捷入口可关闭，8 秒后也会自动收起，之后仍可在设置内查看。新版只在你点击对应权限时请求该项，不会代替你开关系统权限。

原版和增强版使用不同的标识。请在设备控制和数据访问（旧版系统为辅助功能）、输入监控两处都检查 **7paws AI.app**。应用采用本机临时签名，升级会改变代码签名标识。若系统保留旧开关而进程检测不到权限，请对当前安装路径重新确认授权，随后点「重启猫咪」。不要为解决此问题给其他应用或整个磁盘额外授权。
