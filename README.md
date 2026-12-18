# mihomo-helper

Windows 原生托盘与 Mihomo 内核生命周期管理组件。适用于 Electron、Rust 等桌面客户端。宿主退出后，Helper 保留托盘并监听已有内核，重开客户端时可将托盘交还。Helper 不启动新的 Mihomo 实例，也不修改路由、代理或 TUN。

[下载 Windows 版本](https://github.com/ForestL18/mihomo-helper/releases) · [协议规范](PROTOCOL.md) · [Node / Electron 示例](examples/client.mjs)

## 接入

1. 选择 x64、ia32 或 arm64，使用 `Get-FileHash -Algorithm SHA256` 对照 Release 的 `SHA256SUMS`。将程序放在宿主信任的安装目录中。
2. 宿主启动独立内核。新版协议要求 `mihomo.exe` 或 `mihomo-alpha.exe` 位于宿主可执行文件所在目录或其子目录。内核需能独立于宿主运行，例如将日志重定向到文件，避免宿主退出时一并终止子进程的 Job Object。
3. 从宿主主进程直接启动 Helper，使用管道传递可信配置。宿主提供菜单翻译、页面参数、退出策略和会话存储。Helper 从父进程读取唤起路径。
4. 收到并验证 `active` 后，移除宿主托盘并跳过常规的停止内核、关闭代理和恢复 DNS 等退出清理。回到 GUI 时先验证内核和控制器，再收回托盘。

### Electron 主进程示例

```js
import { prepare, handoff, control } from './examples/client.mjs'

const hello = prepare(helperPath, core.pid, 'org.example.desktop', {
  tooltip: 'Example Client',
  doubleClick: 'home',
  onCoreExit: 'home',
  menu: [
    { id: 'home', label: '打开', args: [] },
    { id: 'settings', label: '设置', args: ['--page=settings'] }
  ]
})
const session = await handoff(helperPath, hello, savePrivateSession)
// 现在可以退出 GUI。不得终止已有内核。

// 下次启动时，从受保护存储读取同一会话。
const saved = await loadPrivateSession()
await control(saved, 'status')
// 核对 saved.core、恢复控制器连接并准备好 GUI 后再执行以下操作。
await control(saved, 'release')
await clearPrivateSession()
```

`helperPath` 为绝对路径。`savePrivateSession`、`loadPrivateSession` 和 `clearPrivateSession` 由宿主实现。建议采用 Windows DPAPI 或 Electron safeStorage 加密，在用户私有目录中原子保存。会话包含密钥，请勿写入日志、命令行或共享配置。不同配置实例应使用不同的 `appId`。

示例面向打包后的应用。不要将不受信任的配置、订阅内容或 URL 直接用作宿主命令行参数。菜单只唤起同一宿主，不启动 shell。使用普通用户权限，保护安装目录免遭替换。路径和进程时间检查无法证明文件签名。

### 升级旧客户端

从 0.2.1 起，四个旧命令可由不同客户端直接调用。旧的语言参数仍可传入。默认托盘只显示宿主程序名，双击、选择菜单项或内核退出时以空参数唤起宿主。需要特定页面或翻译时，由宿主通过 `--tray-json` 提供菜单。仅替换可执行文件会失去原有的专用快捷菜单。

下例复用新版协议的 `tray` 对象。以独立参数传递 JSON，避免 shell 转义。监测 `ready`、应用退出和标记文件删除的流程保持不变。

```js
const menu = {
  tooltip: 'Example Client',
  doubleClick: 'open',
  onCoreExit: 'open',
  menu: [
    { id: 'open', label: '打开', args: [] },
    { id: 'connections', label: '连接', args: ['--page=connections'] }
  ]
}
const child = spawn(helperPath, [
  'tray', String(pid), stamp, markerPath, '--tray-json', JSON.stringify(menu)
], { detached: true, windowsHide: true, stdio: ['ignore', 'pipe', 'ignore'] })
```

旧接口仅适合迁移，单行回执不提供新协议的双向确认和重连能力。需要这些能力时使用 `serve`。

| 命令 | 用途 |
| --- | --- |
| `serve` | 从 stdin 读取协议 v1 配置，创建原生托盘 |
| `inspect PID` | 校验宿主安装目录中的内核，输出 16 位十六进制创建时间 |
| `stop-core PID STAMP` | 校验同一进程后强制终止，最多等待 5 秒 |
| `trim` | 请求 Windows 收缩直接父进程工作集 |
| `identify PID`、`stop PID STAMP` | 分别与 `inspect`、`stop-core` 使用相同的宿主目录和进程身份校验 |
| `tray PID STAMP MARKER [LANG] [--tray-json JSON]` | 支持默认或自定义托盘，输出单行 `ready`，删除标记文件收回托盘 |
| `--version` | 打印版本 |

退出码为 0 表示成功。2 表示参数错误，3 表示打开进程失败，4 表示旧命令身份或路径校验失败，5 表示停止失败，6 表示其他初始化、协议或托盘错误。优先通过 Mihomo 自身的退出机制正常关闭，强制停止仅用于明确的停止操作。

## 构建与验证

使用稳定版 Rust、Windows SDK 和 MSVC 工具链。

```powershell
cargo test --locked
cargo clippy --all-targets --locked -- -D warnings
cargo build --release --locked
```

输出为 `target/release/mihomo-helper.exe`。Linux 和 macOS 仅可运行协议单元测试。GitHub Actions 在 Windows 上运行 [集成测试](tests/windows.mjs)，通过临时宿主与模拟内核验证交接，不会修改系统代理。工作流构建 x64、ia32、arm64 并生成 SHA256SUMS。推送与 Cargo 版本匹配的 `v*` 标签时发布附件。

真实客户端验收还应检查 TUN、长连接、托盘双击、菜单选项、多语言、Explorer 重启和切回 GUI。连接能否持续取决于宿主退出策略及内核自身状态。
