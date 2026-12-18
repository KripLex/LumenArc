# 晨昏线 · LumenArc

[![最新正式版](https://img.shields.io/github/v/release/KripLex/LumenArc?sort=date&label=Release&color=0969da)](https://github.com/KripLex/LumenArc/releases/latest)

**[下载 Windows x64 便携包](https://github.com/KripLex/LumenArc/releases/download/v0.8.2-r1/LumenArc-0.8.2-r1-windows-x64.zip)** · [最新 Release 与其他下载](https://github.com/KripLex/LumenArc/releases/latest)

晨昏线可以为 Windows 11 的应用和系统界面**分别设置浅色与深色切换计划**。例如，让应用每天 7 点切到浅色、19 点切回深色，让任务栏和开始菜单跟随当地日出日落。

[从源码构建](#从源码构建) · [使用指南](docs/guide.md) · [更新记录](CHANGELOG.md)

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/overview-0.8.2-dark.png">
  <img src="docs/images/overview-0.8.2-light.png" alt="晨昏线 v0.8.2 概览，应用使用固定时间，Windows 界面跟随日出日落">
</picture>

## 快速开始

解压便携包后，双击 `LumenArc.exe` 即可运行，无需管理员权限。升级前请在托盘菜单选择「退出晨昏线」，再替换旧程序。

1. 在「自动计划」中，分别为「应用」和「Windows 界面」选择手动、固定时间或日出日落。
2. 使用日出日落时，在「位置」授权 Windows 定位或手填经纬度。两次切换都可以提前或延后最多 120 分钟。
3. 在「自动计划」中点击「保存计划」。关闭窗口后计划仍在后台运行，可从托盘重新打开窗口。

**临时切换**可以直接在「概览」或托盘菜单完成。手动选择会保持到下一次计划切换，也可以点击「恢复此项」提前恢复。

## 从源码构建

GitHub 仓库提供源码、文档和测试。安装 Rust MSVC 工具链、Visual Studio C++ 构建工具和 Windows SDK 后，在项目根目录打开 PowerShell 7。

~~~powershell
pwsh -NoProfile -File .\scripts\release\build.ps1
.\target\release\lumenarc.exe
~~~

## 数据与隐私

日出日落在本机计算。配置和定位缓存保存在 `%LOCALAPPDATA%\LumenArc`。诊断报告不含坐标，配置备份可能包含手填坐标。性能采样默认开启，可在「诊断」中关闭并清除记录。

[开发与测试](docs/development.md) · [性能记录](docs/performance.md) · [验收记录](docs/validation.md) · [GPL-3.0-only](LICENSE) · [版权声明](NOTICE)
