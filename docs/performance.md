# 晨昏线 · 性能测试

[开发与测试](development.md) · [发布验收](validation.md)

在 Windows 11 x64 上完成[发布构建](development.md#一键更新发布与验证)后，从仓库根目录用 PowerShell 7 依次运行以下命令。默认测试程序为 `target/release/lumenarc.exe`。

| 目标 | 命令 | 怎样比较 |
| --- | --- | --- |
| 首次打开与再次唤起 | `./scripts/performance/startup.ps1 -Runs 5` | 将后台未启动和后台已运行的结果分开统计。首次打开指进程启动，系统文件缓存可能已预热。 |
| 日照计划与托盘唤起 | `./scripts/performance/startup.ps1 -Runs 5 -HoldSeconds 8 -SolarReopen -TrayReopen` | 与相同机器、相同显示缩放下的默认启动测试对照。 |
| 后台空闲 | `./scripts/performance/idle.ps1 -Seconds 600` | 分开观察初始化阶段和稳定阶段的 CPU、内存及句柄数。 |
| 句柄变化 | `./scripts/performance/handles.ps1 -Rounds 50` | 对比多轮操作前后及静置后的句柄数，关注是否持续增长。 |

记录结果时附上提交号、构建配置、Windows 版本和测试条件。原始采样留在本机，发布前检查是否包含设备信息或本地路径。

## 概览与关窗对照

运行 `./scripts/report.ps1 -Path .\report.json -Details` 查看同一后台进程内的配对结果。每类事件独立编号。

- `power_before` 和 `power_after` 覆盖工作线程合并请求后实际执行的完整电源扫描，从读取设备前到处理计划并释放本轮设备对象后。常规局部轮询和移除配置前的核验不计入。可查看 `PowerScanPairs`、`PowerScanSources` 和 `LastPowerScanDelta`。
- 明细中的 `ScanSource` 记录本轮完整扫描的主要触发来源。`device_change`、`display_change`、`topology` 分别表示设备变化、显示变化和混合通知。`resume`、`supply_change`、`supply_detected` 表示系统唤醒、供电通知触发和工作线程自行检测到供电变化后升级为完整扫描。
- `dashboard` 表示概览，`scan_power` 表示显式检测请求（含手动刷新和进入设备页），`reconnect` 表示重连补扫，`section` 表示打开指定页面，`safety` 表示调节安全检查或保存，`screen_validation` 和 `restore` 表示核验屏幕、恢复操作要求重新检测。
- `DeviceChanges` 和 `DisplayChanges` 分别统计本轮吸收的设备和显示通知数。比如手动刷新接手尚未到期的 3 条设备通知时，来源仍为 `scan_power`，设备通知数为 3。旧版样本没有来源，明细留空。
- `ui_closed` 是后台收到关窗通知时的基线。`ui_settled_120s`、`ui_settled_180s`、`ui_settled_300s` 分别在最后一次关窗约 120、180、300 秒后采集。三次都与同一关窗基线比较。重新开窗、停采和退出会取消剩余等待，睡眠跨过多个时点时只记录最近到期的一次。各阶段分别列出配对数和最后一次句柄差值，例如 `UiSettled300sPairs` 和 `LastUiSettled300sDelta`。窗口进程自己的 `ui_close` 不参与后台配对。
- `Delta`、`ThreadDelta`、`PrivateWsDeltaBytes`、`CommitDeltaBytes` 分别给出句柄、线程、私有工作集字节数和提交字节数的变化。读数覆盖整个后台进程，同期刷新率和外设活动也可能影响差值。判断持续增长需对比多轮静置结果。

## 主题切换对照

在设置中导出诊断后，运行 `./scripts/report.ps1 -Path .\report.json -Details`。同一后台进程内按事件类型和请求号配对，各类事件的编号互不影响。

- `theme_before` 为写入前的基线。报告明细的 `Before` 取自这条记录。
- `theme_after` 表示已提交异步通知，其他程序可能仍在处理。任一目标写入失败时改记 `theme_failed`。
- `theme_settled` 和 `theme_settled_60s` 分别记录最后一次操作约 10 秒和 60 秒后的值。两次都从提交操作时计时。连续操作会取消前一次尚未采集的样本，停采或退出也会取消等待。
- 两条明细的 `Delta` 都相对同一条切换前基线计算，`Changes` 列出各类句柄的变化。汇总中的 `LastThemeSettledDelta` 和 `LastThemeSettled60sDelta` 各取最近一条可配对记录，比较同一次切换时请核对明细中的请求号。

明细包含 PID 和 Created100ns，用于区分重启后的请求。PrivateSamples 表示私有工作集的有效样本数，缺失的读数不参与平均值或最大值计算。

比较多次静置后的句柄总数和类别。静置期间仍可能有定位、设备刷新等操作，单次正增量不足以判定泄漏。
