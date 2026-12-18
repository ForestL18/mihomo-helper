# Windows 交接协议 v1

所有帧都是一行 UTF-8 JSON，以 LF 结束。下文为便于阅读使用了缩进。字段名区分大小写，不支持未知字段。日志只写 stderr。示例密钥仅用于展示格式。

## 1. 启动与交接

宿主主进程直接启动 `mihomo-helper.exe serve`，为 stdin 和 stdout 创建专用管道。将 stderr 单独重定向。Helper 从父进程取得宿主路径，要求宿主和内核与自己属于同一 Windows 用户和登录会话。内核身份由 PID、可执行文件路径、进程创建时间共同校验。每帧上限 32768 字节，含 LF。

### hello → ready

在 5 秒内发送 hello。每次生成新的 16 字节密码学随机数，将它的小写十六进制文本用作 `sessionId` 和重连密钥。先执行 `inspect PID` 获取 `stamp`，保留前导零。

```json
{
  "version": 1,
  "type": "hello",
  "sessionId": "0123456789abcdef0123456789abcdef",
  "appId": "org.example.desktop",
  "core": { "pid": 1234, "stamp": "01dc0123456789ab" },
  "tray": {
    "tooltip": "Example Client",
    "doubleClick": "main",
    "onCoreExit": "main",
    "menu": [
      { "id": "main", "label": "打开", "args": [] },
      { "id": "settings", "label": "设置", "args": ["--page=settings"] }
    ]
  }
}
```

- 应用 ID 和菜单 ID 各为 1 至 64 个 ASCII 字符，可使用字母、数字、点、下划线和短横线。管道名不区分大小写，每个应用实例占用一个独立 ID。同名管道已存在时交接失败。
- tooltip 最长 127 个 UTF-16 代码单元。可选的 `tray.icon` 是宿主可执行文件同目录下的 .ico 文件名，使用与 ID 相同的字符和长度限制。省略时从宿主提取图标。
- 1 至 32 项菜单，ID 唯一。label 最长 128 个 UTF-16 代码单元。args 是最多 16 个非空参数的数组，每个参数最长 512 个 UTF-16 代码单元。宿主自行处理国际化和单实例转发。
- doubleClick 和可选的 onCoreExit 必须引用菜单 ID。省略后者时，内核结束后 Helper 直接退出。显式关闭内核前如需避免唤起宿主，先 release。
- Helper 创建托盘、为重连保留管道、处理消息队列中的探测消息后输出 ready。正式接管前忽略菜单操作。

```json
{"version":1,"type":"ready","sessionId":"0123456789abcdef0123456789abcdef","appId":"org.example.desktop","helperPid":5678,"core":{"pid":1234,"stamp":"01dc0123456789ab"}}
```

### commit → active

核对版本、应用、会话、子进程 PID 和完整内核身份。先安全保存这些信息，保留宿主托盘。在 ready 后 5 秒内发送：

```json
{"version":1,"type":"commit","sessionId":"0123456789abcdef0123456789abcdef"}
```

Helper 确认宿主与内核仍存活后切换为 active，输出与 ready 同结构的 active。宿主再次验证各字段，确认后才能退出。避免通过继承的管道、作业对象或退出钩子意外终止 Helper 或内核。

| 故障 | 宿主处理 |
| --- | --- |
| commit 之前超时、验证失败或取消 | 关闭输入并等待 Helper 退出，清理待交接记录，保留 GUI 和原内核 |
| commit 已发送，未收到 active | 使用保存的会话执行 status。返回 active 可完成交接，pending 需稍后重查。无法确认时保留 GUI，检查已记录的进程，避免重复启动内核 |
| 重新打开 GUI | 核验 status 和内核身份，重新连接现有控制器，准备好接管后执行 release |
| release 回复丢失 | 核实原 Helper 是否仍运行。若仍在运行，查询 status 并重试。清理会话前确认托盘已交还 |

## 2. 重连与交还

连接本地字节流命名管道 `\\.\pipe\mihomo-helper-v1-<appId>`。Helper 限制当前用户访问，拒绝远程客户端，并校验客户端进程的用户、Windows 会话和原宿主可执行文件路径。原生客户端还可以通过 `GetNamedPipeServerProcessId` 核对保存的 Helper PID。每次连接只接受一个请求，请串行操作。遇到管道忙时进行有限重试。

1. Helper 生成 16 字节随机数，发送 `{"version":1,"challenge":"<32 hex>"}`。
2. 客户端校验版本和 challenge，独立生成同样格式的 nonce。两秒内发送不超过 1024 字节的请求。type 为 `status` 或 `release`。
3. 双方使用 HMAC-SHA256。密钥为 sessionId 的 32 个 ASCII 字符，直接按文本使用。签名输入使用 UTF-8，无换行。所有摘要均编码为小写十六进制。
4. 客户端验证响应签名后才解析 data 字符串，并核对版本、PID、appId 和 core。及时关闭管道。错误请求会被断开。保密依靠系统访问控制，HMAC 只提供身份与完整性校验。

```text
请求签名输入   v1:req:<challenge>:<nonce>:<type>
请求帧         {"version":1,"type":"status","nonce":"<32 hex>","proof":"<64 hex>"}

响应签名输入   v1:res:<challenge>:<nonce>:<data>
响应帧         {"data":"<JSON string>","proof":"<64 hex>"}
```

data 使用外层 JSON 解码得到的完整字符串，验证前不要重新序列化。其字段与标准输出响应一致，省略 sessionId。交接未提交时，两种请求均返回 pending。提交后 status 返回 active，release 移除托盘并返回 released，随后 Helper 退出，内核继续运行。命名管道不接受终止进程或执行命令的指令。

完整互操作实现见 [client.mjs](examples/client.mjs)。旧版 `tray` 命令独立使用文件标记和单行回执，不创建命名管道。

## 3. 兼容命令

`identify PID`、`stop PID STAMP` 是 `inspect`、`stop-core` 的别名。宿主须直接启动 Helper，内核文件须位于宿主目录或其子目录内。PID、创建时间、用户名对应的 SID、Windows 会话和内核文件名校验沿用新版规则。`trim` 只对直接父进程操作。

`tray PID STAMP MARKER [LANG] [--tray-json JSON]` 保留原有的单行回执和标记文件生命周期。MARKER 是已存在的文件路径。LANG 仅为兼容旧调用保留，宿主负责本地化。JSON 是单个命令行参数，内容为上文 hello 中的 tray 对象，字段和校验规则相同。不要在参数中放置密钥。菜单只允许向直接父进程对应的可执行文件传参。自定义配置省略 onCoreExit 时内核结束后直接退出。未提供 JSON 时显示宿主程序名，以空参数唤起宿主。Windows 的命令行总长度另有限制，大型配置应使用 serve。
