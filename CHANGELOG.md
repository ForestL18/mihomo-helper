## mihomo-helper 0.2.0

- Rust 实现的 Windows 原生托盘，可配置图标、菜单、唤起参数和内核退出行为。
- 新增 `serve`、`inspect`、`stop-core`，提供版本化交接协议和带身份校验的命名管道。宿主重启后可以查询和收回托盘，无需重启内核。
- 通过 Windows 事件监听内核退出和旧版标记文件删除，取消每秒轮询。
- 保留 0.1.0 的 `identify`、`tray`、`stop`、`trim`，旧客户端继续使用原协议。新协议需在宿主端接入。

下载与 Windows 架构匹配的可执行文件，用 SHA256SUMS 校验。客户端接入示例见仓库中的 examples/client.mjs。
