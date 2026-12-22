# 晨昏线 · 发布验收

[返回首页](../README.md) · [开发与测试](development.md) · [更新记录](../CHANGELOG.md)

## 0.1.1 · Windows 11 x64

验收对应[提交 `8d830d8`](https://github.com/KripLex/LumenArc/commit/8d830d8f168d090be07a201278c9e288508faee8)。[Windows 回归检查](https://github.com/KripLex/LumenArc/actions/runs/51069746285)通过。

| 检查项 | 结果 |
| --- | --- |
| Rust 测试 | 主程序通过 176 项，忽略 12 项。官方适配器通过 10 项，忽略 6 项。无失败。 |
| 程序资源 | 产品版本为 0.1.1，11 种尺寸的 Windows 图标均通过检查。 |
| 安装与卸载 | 隔离副本通过占用拦截、首次安装、覆盖安装、卸载和重装测试，保留用户文件及无关启动项。 |
| 便携包 | 内含的主程序与独立 EXE 一致，首页和概览截图与发布提交一致。 |
| 发布附件 | 安装包、便携包、独立 EXE、源码包和校验清单的 SHA-256 均与 GitHub 记录一致。 |

安装测试使用独立的目录、注册表项和快捷方式。安装包未签名。设备兼容性请分别参阅[显示与电源复核](power-review.md)和[外设说明](peripherals.md)。
