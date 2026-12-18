## mihomo-helper 0.2.2

- 交接协议新增可选布尔字段 `tray.hidden`。设为 `true` 时不注册托盘图标，保留内核退出通知、认证重连和交还流程。
- 省略该字段时继续显示图标。隐藏模式无需 Windows 任务栏，客户端应允许用户通过快捷方式恢复窗口。

## mihomo-helper 0.2.1

**同版本重新发布，含不兼容变更。** 请重新下载可执行文件和 SHA256SUMS。固定哈希的客户端需要更新校验值。

- 删除 `identify`、`stop`、`tray`、`trim` 四个旧命令及标记文件监听。Helper 不再收缩宿主工作集。
- 通过 `inspect PID` 识别内核，使用 `serve` 传入托盘配置并完成双向交接。重连、查询与收回托盘使用认证命名管道。
- `stop-core PID STAMP` 要求内核路径、进程身份和创建时间全部匹配。
- Windows x64 和 ia32 测试覆盖托盘交接。ARM64 在系统托盘不可用时只验证命令、进程管理和失败回滚。

## mihomo-helper 0.2.0

- Rust 实现的 Windows 原生托盘，可配置图标、菜单、唤起参数和内核退出行为。
- 新增 `serve`、`inspect`、`stop-core`，提供版本化交接协议和带身份校验的命名管道。宿主重启后可以查询和收回托盘，无需重启内核。
- 通过 Windows 事件监听内核退出和旧版标记文件删除，取消每秒轮询。
- 保留 0.1.0 的 `identify`、`tray`、`stop`、`trim`，旧客户端继续使用原协议。新协议需在宿主端接入。

下载与 Windows 架构匹配的可执行文件，用 SHA256SUMS 校验。客户端接入示例见仓库中的 examples/client.mjs。
