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
