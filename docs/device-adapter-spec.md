# LumenArc 统一设备适配器接口 v2

这份文档可以直接交给大模型。主程序负责授权、轮询、界面、计划、临时覆盖和写入回读。适配器负责设备发现、固件检查、协议、原值备份和实际读写。新增设备只需交付一个目录。旧版文件、Python 和 EXE 仍按 [v1 兼容规范](device-adapter-v1.md) 运行。

## 复制给大模型

```text
按随附的 LumenArc v2 规范开发独立的 Windows 外设适配器。
型号与固件：[填写]    连接方式与身份标识：[填写]
协议依据：[厂商 SDK、文档、已有数据源或实际报文说明]
需要展示的字段：[电量、充电、回报率等]    开发语言：[填写]
优先实现只读版本。没有协议依据时列出缺失资料，不要猜测读写命令。
交付唯一设备 ID 的 device.toml、源码、依赖、运行说明、离线模拟测试和预期 JSON。
不要修改 LumenArc，不要索要管理员权限，不要采集输入内容或上传设备数据。
已有 JSON 生产者使用 file。需要保留连接、监听事件时使用 persistent。
只有我明确要求且硬件协议经过核对时才支持写入。确保断连、换机、休眠、
固件不符、无法备份或会话失效时均不误写。实际写入前另行征得我同意。
```

## 最短验证路径

1. 在「外接设备 → 管理适配器 → 打开设备目录」打开 `%LOCALAPPDATA%\LumenArc\devices`。每台设备占用一个子目录，最多 16 个社区目录，另有两款官方适配器。
2. 复制 [v2-demo 清单](adapters/v2-demo/device.toml)和 [Python 模拟器](adapters/v2-demo/adapter.py) 到同一子目录。把 interpreter 改为可信 Python 3 的绝对路径。点击「刷新设备 → 允许运行」，确认后查看模拟鼠标。模拟器只使用本地文件。
3. 单独授权写入。切换至 2000 Hz，随后在模拟器目录的 link.txt 中写入 `receiver` 并刷新，接收器应显示 500 Hz，且没有 2000 Hz 档位。写入 `usb` 切回有线。还可以测试 `sleep`、`bt`、`off`。将 mode 改成 oneshot 可测试同一程序的单次调用。
4. 无 Python 时可使用 [v2-file 清单](adapters/v2-file/device.toml) 和 [蓝牙耳机状态](adapters/v2-file/status.json)。保存一次状态文件以更新修改时间。程序展示 76% 电量。静态示例在 90 秒后过期。

## 清单

目录内必须有 UTF-8 的 device.toml，最大 16 KiB。以下示例与 Python 模拟器配套。

```toml
schema_version = 2

[device]
id = "demo.dual"
name = "双连接鼠标（模拟）"
category = "mouse"
author = "LumenArc"

[adapter]
type = "python"
path = "adapter.py"
interpreter = 'C:\Python312\python.exe'
mode = "persistent"
interval = 5
timeout = 3

[capabilities]
battery = true
charging = true
polling_rate_read = true
polling_rate_write = true
restore = true
linked = false

[connections]
usb = [125, 500, 1000, 2000]
receiver = [125, 500, 1000]
```

| 字段 | 要求 |
| --- | --- |
| device.id | 1–48 个小写英文字母、数字、点、短横线或下划线，首字符不能为点。保持稳定，不能重复，不能占用 cherry.mx83 或 keychron.m6-1k |
| name、category、author | 名称必填，最多 72 字节。类别必填，最多 24 字节，可用 mouse、keyboard、headset 或其他类型。作者可省略，最多 64 字节 |
| adapter.type、path | file、python、executable 分别对应 .json、.py、.exe。仅接受当前目录的普通文件名，最多 80 个 ASCII 字母、数字、点、空格、短横线和下划线。不能以点开头、空格结尾或使用链接。程序和脚本各不超过 128 MiB |
| interpreter | 仅 python 必填，盘符开头并以 python.exe 结尾，最多 220 字节。按 python.exe -I -B adapter.py 运行，依赖请装入相应环境 |
| mode | 默认 oneshot。程序模式也可使用 persistent。file 只使用默认模式 |
| interval、timeout | 完成后等待 5–3600 秒，默认 30。每个请求超时 1–15 秒，默认 5。一次写入还包括写前和写后状态查询 |
| capabilities | 默认全部 false。写入依赖 polling_rate_read，restore 依赖写入。linked 表示单次写入会同时修改两个连接档位，两个档位列表必须相同。external_power=true 表示 flag 代表外接电源，未满电时推断充电 |
| connections | usb 和 receiver 各自最多 12 个不重复的 1–32000 Hz 整数。空列表禁止该连接写入。两种连接相同也可使用 [polling_rate] 的 options，不能与 connections 并用 |

v2 不接受 schedule。用户在设备卡片上编辑日夜回报率、固定时间或日出日落偏移，按连接方式保存并启用。计划暂停时仍可手动调整。已启用计划下的手动档位保持到下一切换点，「恢复此项」提前解除覆盖。「恢复原值」调用适配器的 restore，停用设备计划。v1 手动调整仍按旧行为停用计划。恢复确认会绑定当前连接、会话和档位。确认期间任一项改变都需要重新核对。宿主先读取设备核验确认信息，匹配后保存停用状态，实际写入前再次核验。首次核验不符时原计划保持不变。停用计划保存失败时不会执行恢复。若第二次核验拒绝操作，或适配器明确回复未写入，宿主恢复两个连接的原计划及临时覆盖。补偿写盘失败时，宿主会在授权记录中保留恢复信息并重试。结果不明时继续锁定写入。

发现设备、查看默认值和授予权限均不会占用社区设备的历史计划名额。首次保存或启用计划时才建档，旧版已授权且已启用的清单计划可迁移。达到 1024 个设备的上限后仍可编辑已有档案。撤销权限或改为只读后，如果停用计划未能写盘，界面会提示部分成功，后台会重试保存。

自动写入被延迟时，刷新和系统显示通知可以触发状态读取，同一设备、连接和目标的重试仍需等到退避期结束。v1 没有设备提供的会话标识，预检未通过后会作废本地令牌，重新读取后需使用新令牌。

## 通信

工作目录是设备子目录。请求串行。成功输出必须是单个 UTF-8 JSON 对象，无 BOM，最多 8192 字节。标准输出不能混入日志。使用本地文件记录必要诊断，主程序不保留标准错误。

| 模式 | 调用约定 |
| --- | --- |
| file | 外部程序定期原子替换状态文件。文件修改时间超过三倍间隔后状态过期。永不执行命令 |
| oneshot | 每次启动一次程序。参数依次为 `status`、`set-polling-rate <Hz> <slot> <session> <from>` 或 `restore <slot> <session> <from>`。数字使用十进制。成功退出码 0 |
| persistent | 无附加启动参数。从 stdin 依次读取单行 JSON，每条请求向 stdout 写一行响应并立即刷新。不要主动推送。监听线程可以缓存最新状态。收到 EOF 退出。超时、无效响应、撤销授权或主程序退出时进程可能被终止 |

### 状态

常驻请求为 `{"op":"status","refresh":true}`。refresh 为 true 时主动复核设备，为 false 时可以返回最新监听结果。文件模式与两种程序模式返回相同结构。

```json
{"readings":[{"present":true,"session":42,"supported":true,"percent":85,"flag":false,"rates":[1000,500]},{}]}
```

readings 必须正好两个对象。索引 0 是 USB，索引 1 是接收器或蓝牙。返回两个空对象表示断开，同时在线优先 USB。每个对象缺失字段按 false、0 或 null 处理。

| 字段 | 含义 |
| --- | --- |
| present、ambiguous | 是否在线、是否存在无法区分的多个候选。多候选禁止写入 |
| bluetooth、other | 蓝牙标记只放在槽 1。蓝牙和其他连接只读 |
| percent、flag | 整数 0–100 或 null。flag 是充电布尔值或 null，外接电源语义见 external_power |
| rates | 长度为 2 的数组，分别为有线和无线保存的 Hz。未知用 null。不要返回测得的瞬时频率 |
| supported、session | 当前型号、协议、固件和设备身份均可安全调整时才设为 true。session 为非零 u64，连接重建后必须更换。在 oneshot 下也要能跨调用验证身份，不能可靠验证时保持只读 |
| waiting、listening | 休眠、低电量等暂时不可写时设置 waiting。接收器等待设备事件时可设置 listening。不要把缓存当作已就绪的设备 |
| at | 可选 Unix 秒。社区响应由主程序记录接收时间 |

### 控制

以下示例是三种独立的常驻请求。slot 是连接索引，from 是调用前确认的档位。

```json
{"op":"set-polling-rate","slot":0,"session":42,"from":1000,"to":500}
{"op":"restore","slot":0,"session":42,"from":500}
{"op":"cancel"}
```

- 设置成功回复 `{"success":true,"polling_rate":500}`。恢复成功必须返回实际恢复的档位。主程序重新查询，核对会话、当前档位和联动一致性。
- 仅在确定没有修改任何硬件时才能返回 `{"success":false,"deferred":true}`，主程序将至少等待一次轮询间隔再刷新状态，连续延后时最长等待 32 个间隔。手动刷新可以提前重新检测。普通失败返回 `{"success":false}`。结果不确定时保留备份和待确认标记，禁止盲目重试。
- cancel 表示排队中的自动任务已失效。它没有独立响应。写入前撤销原任务并对原请求回复 deferred。已进入硬件事务时完成核验并对原请求返回真实结果。长耗时适配器应在独立线程接收取消。Python 模拟器只演示同步文件操作。
- 适配器必须在实际操作前再次验证物理身份、会话、当前值、就绪状态和目标范围。先可靠保存原值，只改目标字段，再读回完整配置。设备协议不明确时关闭写入。第三方适配器自行维护备份，禁止复用官方设备的备份文件。

## 官方适配器源码和分发

- [CHERRY MX 8.3 配置](../src/peripherals/official/cherry-mx83/device.toml)与[入口](../src/peripherals/official/cherry-mx83/main.rs)。有线最高 8000 Hz，无线最高 1000 Hz，写入不改另一连接。
- [Keychron M6 1K 配置](../src/peripherals/official/keychron-m6-1k/device.toml)与[入口](../src/peripherals/official/keychron-m6-1k/main.rs)。有线与接收器使用相同的 125、500、1000 Hz，写入会联动。
- 两个独立 EXE 共用 [JSON Lines 服务](../src/peripherals/official/src/lib.rs)、[HID 发现和监听](../src/peripherals/official/src/hid/mod.rs)、[设备配置备份与核对](../src/peripherals/official/src/hid/config.rs)。详细说明见[官方工程](../src/peripherals/official/README.md)。

LumenArc.exe 嵌入两份清单和两份 EXE。运行时释放到用户数据目录 official-adapters 的内容版本子目录。启动前比对主程序内嵌指纹，不依据作者名或目录声明信任。更新与回滚分别使用各自主程序对应的版本。官方程序的硬件写入与回读使用独立的 90 秒事务时限，宿主额外预留清单中的超时时间。社区适配器仍按清单执行。不要直接修改缓存。复制官方源码开发自己的适配器时更换 ID、使用独立备份和目录，避免多个程序同时写同一设备。

## 授权和故障排查

第三方程序按当前用户权限运行，即使设置窗口关闭也会继续轮询。程序模式先确认运行，再另行确认写入，计划还需主动启用。只读限制约束主程序发出的请求，无法隔离程序自身。请核实整个目录和依赖，避免运行不可信程序。

清单、入口或解释器的指纹变化后，旧授权失效，请刷新并重新核对。指纹不覆盖 DLL 或 Python 依赖。同一 ID 出现多个有效清单时撤销该 ID 的旧授权。未授权或档位不兼容的清单仅影响当前显示，保存其他设备时保留原有规则。重复 ID、非法字段、链接、过期文件或超时会显示错误。第三方写入结果不确定时锁定写入，核对实物和备份后再授权。移除前按需要恢复原值、撤销授权，再移出目录并刷新。

## 撤销授权的存储恢复

撤销运行权限或改为只读时，程序会先记录限制操作，再保存授权表。授权表暂时无法替换时会暂停第三方程序并重试，重启时先处理 adapter-restriction.json，再加载适配器。请勿删除待处理记录。若两处都无法写入，请先恢复磁盘可写状态再退出，强制终止进程可能使原权限在下次启动时恢复。
