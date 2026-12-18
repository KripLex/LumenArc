# 晨昏线 · LumenArc 安全政策

## 私下报告安全问题

如果问题可能导致未经授权的操作、个人数据泄露或其他安全影响，请使用 [GitHub 私密漏洞报告](https://github.com/KripLex/LumenArc/security/advisories/new) 联系维护者。也可以从仓库的 **Security → Advisories** 页面选择 **Report a vulnerability**。

请勿在公开 Issue、Pull Request 或评论中披露尚未修复的安全问题。普通功能故障和使用建议可以提交到 [Issues](https://github.com/KripLex/LumenArc/issues)。

## 适用版本

安全修复优先面向 [最新正式版](https://github.com/KripLex/LumenArc/releases/latest)。如果问题出现在旧版或开发分支，请注明版本号或提交编号。无法确认最新版是否受影响时，仍可直接报告。

## 报告内容与隐私

请尽量提供以下信息：

- LumenArc 版本、Windows 版本和安装来源。
- 问题出现的条件、已观察到的行为、预期行为及可能影响。
- 可选的脱敏截图、错误提示或使用模拟数据的最小复现步骤。

请勿上传密码、令牌、真实经纬度或未经处理的个人数据。`config.toml`、`state.json` 和配置备份可能包含位置信息。导出的诊断报告也可能包含运行时间和页面使用记录，分享前请检查并只保留必要内容。

## 处理与披露

维护者会在私密报告中核对影响范围、讨论修复方案和披露时间。请在协调完成前保持报告内容私密。修复发布后，可通过 [安全公告](https://github.com/KripLex/LumenArc/security/advisories) 或 [发布说明](https://github.com/KripLex/LumenArc/releases) 查看受影响版本和升级建议。
