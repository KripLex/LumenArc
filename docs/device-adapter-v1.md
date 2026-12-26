# LumenArc v1 适配器兼容规范

这份文档可以单独交给大模型。适配器负责厂商协议和硬件通信，晨昏线负责展示、授权、轮询及回报率调度。新增设备无需改动或重新编译晨昏线。现有 v1 设备可继续使用。新开发建议阅读[统一接口 v2](device-adapter-spec.md)，两款官方设备已使用 v2 常驻模式。

## 可直接复制给大模型的需求

```text
请按照本文 v1 规范，为下面的 Windows 外设创建独立的 LumenArc 适配器。
设备型号和固件：[填写]
连接方式和唯一标识：[填写 USB / 2.4G / 蓝牙、VID/PID 或序列号等]
已有资料：[提供厂商文档、可用 SDK、示例输出或现有读取程序]
所需字段：[电量、充电、回报率，按需选择]
运行环境：[已有 JSON 数据源 / Python 3 / 独立 EXE]
默认只读。交付一个可直接放到 devices 下的完整目录，含 device.toml、
入口源码、依赖和运行说明、离线模拟测试、预期 JSON、断连和超时测试。
不要修改 LumenArc，不要请求管理员权限，不要上传数据或收集键鼠输入。
没有协议依据时请列出缺失信息，不要猜测硬件指令或冒充真实读数。
仅当我明确要求写入并提供了可验证的协议时，才增加写入、备份和恢复。
先展示模拟结果，任何实际硬件写入都必须另外取得我的明确同意。
```

## 先运行一个示例

在「外接设备 → 管理适配器 → 打开设备目录」中打开 `%LOCALAPPDATA%\LumenArc\devices`。安装版和便携版使用同一目录。每个子目录只代表一个设备。最多放入 16 个子目录，不要把整个样例父目录当成一台设备。

从仓库根目录或解压的便携包根目录打开 PowerShell 7。以下示例均使用虚构数据，不访问实际硬件。目标目录已存在时请先检查旧文件。

### 文件模式，零依赖

复制 [file-demo 配置](adapters/file-demo/device.toml) 和 [状态文件](adapters/file-demo/status.json)，给状态文件设置新的修改时间。

```powershell
$root = Join-Path $env:LOCALAPPDATA 'LumenArc\devices'
New-Item -ItemType Directory -Force $root | Out-Null
Copy-Item ./docs/adapters/file-demo $root -Recurse
(Get-Item "$root/file-demo/status.json").LastWriteTimeUtc = [DateTime]::UtcNow
```

点击「刷新设备」。卡片应显示蓝牙耳机、电量 76%、充电中。示例没有后台生产者，90 秒后会过期。实际使用时由你已有的程序定期在同一目录写临时文件、关闭并原子替换 status.json。即使读数没变化也要更新修改时间。设备断开时直接发布 `{"connected":false}`。

### Python 模式，最短的独立读取程序

复制 [python-demo 配置](adapters/python-demo/device.toml) 和 [Python 脚本](adapters/python-demo/adapter.py) 所在目录。把 interpreter 改成本机实际的 python.exe 完整路径，使用 TOML 单引号避免转义。可以运行 `python -c "import sys; print(sys.executable)"` 查看。选择可信的 Python 安装或专用虚拟环境，预先安装所需依赖。

```powershell
$root = Join-Path $env:LOCALAPPDATA 'LumenArc\devices'
New-Item -ItemType Directory -Force $root | Out-Null
Copy-Item ./docs/adapters/python-demo $root -Recurse
Set-Location "$root/python-demo"
# 这里的路径和 device.toml 中的 interpreter 需要一起修改
& 'C:\Python312\python.exe' -I -B ./adapter.py status
```

脚本应返回 94% 电量和 1000 Hz。点击「刷新设备 → 允许运行」，核对路径再确认。将示例的 read_status() 替换成你自己的设备读取代码。使用隔离模式运行 Python，脚本目录和用户级 site-packages 不会自动加入模块搜索路径。

### EXE 模式，模拟写入和恢复

从 [mouse-demo 配置](adapters/mouse-demo/device.toml) 和 [Rust 源码](adapters/mouse-demo/adapter.rs) 构建示例。只依赖 Rust 标准库。实际 EXE 也可以使用 C#、C++、Go 或其他语言编写。

```powershell
$root = Join-Path $env:LOCALAPPDATA 'LumenArc\devices'
New-Item -ItemType Directory -Force $root | Out-Null
Copy-Item ./docs/adapters/mouse-demo $root -Recurse
Set-Location "$root/mouse-demo"
rustc --edition 2024 ./adapter.rs -o ./adapter.exe
./adapter.exe status
./adapter.exe set-polling-rate 500
./adapter.exe status
./adapter.exe restore
```

示例用目录内的文本文件模拟原值和当前值，依次应看到 1000、500、500、1000 Hz。刷新后依次确认「允许运行」和「允许写入」。可手动切换档位、恢复原值、启用配置中定义的计划。调试真实硬件前，先用模拟后端验证接口。

## 目录和清单

```text
devices/
  acme-mouse/
    device.toml
    adapter.exe
```

每次启动、进入外接设备页或点击「刷新设备」会重新发现配置。保存修改后建议主动刷新。配置文件名固定为 `device.toml`，UTF-8 编码，最多 16 KiB。未知字段、越界参数、失效入口和冲突 ID 都会被拒绝。ID 重复时不加载冲突双方。不同连接或同型号多台设备请分配不同的稳定 ID，适配器必须自行确认物理设备身份。

```toml
schema_version = 1

[device]
id = "acme.mouse-1"
name = "示例鼠标"
category = "mouse"
author = "Community"

[adapter]
type = "executable"
path = "adapter.exe"
interval = 30
timeout = 5

[capabilities]
battery = true
charging = true
polling_rate_read = true
polling_rate_write = true
restore = true

[polling_rate]
options = [125, 250, 500, 1000]

[schedule]
mode = "fixed"
times = [420, 1140]
hz = [1000, 500]
```

| 字段 | 约定 |
| --- | --- |
| schema_version | 必填整数 1 |
| device.id | 1–48 个小写英文字母、数字、点、下划线或短横线，不能以点开头 |
| device.name、category、author | 名称必填且非空，最多 72 字节。类别必填，最多 24 字节，mouse、keyboard、headset 有专用图标，其他值用通用图标。作者可省略，最多 64 字节 |
| adapter.type、path | 必填。file 对应 .json，executable 对应 .exe，python 对应 .py。只接受本目录下的文件名，最多 80 个 ASCII 字母、数字、空格、点、短横线或下划线，不能以点开头或空格结尾。扩展名小写 |
| adapter.interpreter | 仅 Python 模式必填。本地盘符开头、以 python.exe 结尾的绝对路径，最多 220 字节。不要使用商店别名。程序和脚本文件各不超过 128 MiB |
| adapter.interval、timeout | 整数秒。每轮完成后间隔 5–3600 秒，默认 30。每个命令超时 1–15 秒，默认 5 |
| capabilities | 各字段均可选，默认 false。只读取明确声明的状态字段。file 模式不支持写入。写入要求 polling_rate_read，恢复要求 polling_rate_write |
| polling_rate.options | 声明写入时必填，1–12 个不重复的整数档位，每个为 1–32000 Hz |
| schedule | 可省略。仅写入型程序适配器支持。hz 是日间和夜间两个档位，都必须出现在 options 中 |

v1 的 schedule 用作初始规则。保存到本机后可以从统一设备卡片分别编辑有线和接收器计划。改动 v1 清单会重新导入声明的计划，重新授权后仍须手动启用。

固定计划使用 `mode = "fixed"`，times 表示本地午夜后的分钟数，两个值均在 0–1439，不能相同。上例在 07:00 和 19:00 切换。按日出日落切换时，替换整个 schedule 表。

```toml
[schedule]
mode = "solar"
offsets = [-15, 20]
hz = [1000, 500]
```

offsets 分别是日出、日落偏移分钟，各为 −120 到 120，默认 [0, 0]。此例在日出前 15 分钟、日落后 20 分钟切换。缺位置或时刻冲突时不写入。计划需在卡片上单独启用，遵循全局暂停。手动调整和恢复原值会先停用该设备计划。若操作明确延后且计划未被再次修改，宿主会尝试恢复原计划。暂停不会停止状态读取。

## v1 命令和 JSON 协议

程序模式一次调用启动一个进程，工作目录为设备子目录。直接传递参数，不经过命令行解释器，不提供标准输入。Python 按 `python.exe -I -B adapter.py <命令> [参数]` 执行。程序需自行关闭设备句柄并退出，不要依赖常驻子进程。成功时退出码为 0，标准输出只含一个无 BOM 的 UTF-8 JSON 对象，最多 8192 字节，不能混入日志或其他字段。普通进程错误返回非零退出码。若要报告下文的延后状态，须以退出码 0 返回有效 JSON。晨昏线不采集标准错误，请自行保留必要的本地诊断。

| 调用 | 参数 | 成功输出 |
| --- | --- | --- |
| status | 无 | 状态对象，所有程序必须支持 |
| set-polling-rate | 一个十进制 Hz 整数 | `{"success":true,"polling_rate":500}` |
| restore | 无 | `{"success":true,"polling_rate":1000}`，必须包含实际恢复的档位 |

### 状态对象

文件模式和 status 共用同一格式。只有 connected 必填。未知项可省略或填 null，不能填猜测值。数字必须是整数，不带单位。

```json
{"connected":true,"connection":"2.4G","battery":85,"charging":false,"polling_rate":1000}
```

| 字段 | 类型和范围 |
| --- | --- |
| connected | 布尔值，断开时其他状态被清空 |
| connection | 区分大小写的 usb、2.4G、bluetooth 或 other |
| battery | 整数 0–100 |
| charging | 布尔值 |
| polling_rate | 整数 1–32000 |

文件最后修改时间超过三倍轮询间隔就视为过期。读取失败时不保留上次在线状态。单个适配器超时或输出无效不会阻塞其他设备。

### 控制与失败处理

1. 仅对 USB 或 2.4G、在线且当前档位在 options 内的设备开放写入。文件模式、蓝牙和未知连接只读。
2. 写入前晨昏线记录待确认状态并重新执行 status。主程序对观察到的断开、重连和连接类型切换重新分配会话，旧请求失效。v1 无法识别两次采样之间同接口替换实物的情况，适配器仍须自行复核。已经是目标档位时跳过写入。
3. 适配器必须自行验证设备身份、保存原始值并保护其他设置。无法确认目标时拒绝写入。restore 使用适配器自己的备份。不要操作晨昏线的原生设备备份。
4. 成功响应后晨昏线再次查询 status。设置时以请求值为目标，恢复时以响应中的 polling_rate 为目标。仅当实际值和连接通过核对时确认成功。
5. 若已确认**完全没有修改硬件**，且设备只是暂时未就绪，可返回 `{"success":false,"deferred":true}`。宿主会重新查询状态。自动设置档位的请求会按轮询间隔退避，计划仍有效且设备就绪时才重试。手动操作不保证自动重发，请刷新并核对状态。
6. 如果可能已经写入，或无法判断写入结果，**不要返回 `deferred`**。保留原始备份并报告失败。写入失败、超时或回读不一致会锁定写入并停用计划。进程异常中断后若存在待确认记录，重启也会保持锁定。请先核实硬件当前状态和备份，再决定是否重新授权。晨昏线无法替第三方驱动回滚硬件。

## 授权与排错

只运行经过核对的程序。程序以晨昏线当前用户权限执行，关闭设置窗口后后台仍会调用它。只读授权只限制晨昏线发出的命令，第三方程序本身可以执行任意用户权限操作。超时和进程管理不构成安全沙箱。不要信任不明来源的脚本、EXE、DLL 或依赖。

运行授权保存在用户数据目录的 adapter-access.json，绑定目录名、清单原始内容、入口文件及 Python 解释器的 SHA-256 指纹。每次调用前核对，不匹配会拒绝执行。更换文件后刷新并重新授权。不会对附加 DLL、Python 包或下载内容做完整性担保。撤销授权会停止后续调用。删除设备前，按需恢复原值、撤销授权，再移出目录并刷新。

v1 和 v2 共用授权存储。撤销运行权限或改为只读时，宿主会尝试先把限制写入 `adapter-restriction.json`，再更新 `adapter-access.json`。若限制已记录但授权表暂时无法保存，宿主会暂停第三方程序并重试，重启时先处理待办记录。请勿删除该文件。若两处写入均失败，请先恢复目录写入权限或可用空间，确认撤权成功后再退出，否则重启时可能恢复旧权限。

- 卡片没出现时，检查是否多套了一层目录、ID 是否重复、入口是否存在，以及是否用了链接或目录联接。
- 电量没显示时，检查 capabilities.battery、JSON 类型、文件修改时间和输出编码。
- 看不到回报率按钮时，检查运行与写入授权、连接方式、当前回报率和 options。
- 不要让多个适配器同时控制同一物理设备。
