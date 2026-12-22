# 晨昏线 · 显示与电源复核

[开发与测试](development.md) · [发布验收](validation.md)

## 隔离回归

准备好 Python 3，在仓库根目录用 PowerShell 7.4 或更高版本运行。脚本使用调试构建和隔离数据，适合复查计划、恢复和状态保存逻辑。

```powershell
cargo build --locked --bin lumenarc
./scripts/tests/review-power.ps1
./scripts/tests/review-capacity.ps1
./scripts/tests/probe-display.ps1 -Python (python -c "import sys; print(sys.executable)")
./scripts/tests/probe-brightness.ps1
```

## 复核要点

- **显示器重连**　断开外接屏后，内屏计划应继续运行。重连时核对目标标识，避免将其他屏幕的亮度或刷新率应用到新设备。
- **供电切换**　分别检查插电和电池模式。修改一个模式的待机时间后，确认另一个模式的设置未变。
- **恢复原值**　核对恢复前的备份、写入后的读数和重启后的状态。设备离线或核验失败时，应保留尚未确认恢复的记录。
- **中断与重试**　模拟状态文件写入失败或程序退出，重启后检查待处理操作是否可重试，以及手动调整是否仍按计划生效。

## 真机验证

隔离测试不能确认显示器固件或驱动是否支持具体档位。实机测试前记录当前值，每次只改一项，试用后核对实际读数和恢复结果。将设备型号、连接方式和供电状态与结果一并记录。
