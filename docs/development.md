# 晨昏线 · 开发与测试

[返回首页](../README.md) · [界面设计](design.md) · [验收记录](validation.md)

## 项目结构

- `src/` 放置 Rust 源码和单元测试，`examples/` 放置独立实验。
- `docs/` 收录[产品目标](product.md)、设计、使用、开发和验收资料，`docs/images/` 保存首页截图。
- `scripts/tests/` 放置隔离回归，`scripts/common/` 提供文件模拟和测试进程管理。计划恢复与命令回执测试现分别命名为 `plan-recovery-test.ps1` 和 `ipc-recovery-test.ps1`。
- `scripts/performance/` 放置性能实验，`scripts/report.ps1` 汇总诊断报告，`scripts/release/` 负责构建、隐私检查和归档核验。

单包 Rust 2024 Cargo Workspace。src/main.rs 管理单例、隐藏顶层窗口和原生托盘。后台只使用隐藏的 Win32 工具窗口收取通知，不创建任务栏代理窗口。src/shell.rs 负责管理窗口图标和退出确认。管理页用 GPUI 绘制，使用 Segoe Fluent Icons 和 WinUI 3 风格控件。--background 静默启动，--settings 打开管理界面。ipc.rs 使用拒绝远程连接的本地命名管道、所有者 ACL 和客户端会话检查。background.rs 串行处理命令、注册表变化及一次性接收超时，系统时间变化、电源和设置通知触发重算。后台不主动唤醒电脑。设置进程打开时每 5 秒检查后台窗口的变更计数。计数变化或进入下一分钟时才通过命名管道获取完整状态，关闭后不再轮询。

core.rs 使用 chrono 和本地太阳坐标算法，按 UTC 计算并在本地日期筛选，跨日排序。南北纬 65° 及以上按 UTC 日自适应细分接近地平线的时段，以秒为单位查找升落事件，同一半天内的日出和日落也分别计入。夏令时缺失时刻向后找到首个有效分钟，重叠取第一次。native.rs 仅差量修改 HKCU\Software\Microsoft\Windows\CurrentVersion\Themes\Personalize 中 AppsUseLightTheme 和 SystemUsesLightTheme 的 DWORD，再回读。后台线程广播 WM_SETTINGCHANGE / ImmersiveColorSet。未启用 WindowsThemeElement 补充通知，保留在兼容性复测后决定，避免无依据地重复广播。不会重启 Explorer 或更改壁纸、强调色。登录启动通过 HKCU Run 的 LumenArc 值实现。

## 启动和体积优化

双击时由当前进程打开管理窗口，后台按需启动，数据读取与图形平台初始化重叠。时间和经纬度控件在首次进入各自页面时分别创建，切页保留草稿。图标在构建时生成，16 到 64 像素保留位图，96 像素及以上各档使用无损 PNG。无需解包 EXE、附带资源目录或另装 GPUI。

管理窗口启动时，先为 GPUI Kit 指定等宽字体，再加载内置浅色与深色主题。品牌名优先使用 Segoe UI Variable。DirectWrite 找不到该字体时，直接使用 GPUI 原先回退的 Segoe UI 常规字重。程序不会安装或修改机器字体。日照预览以秒、时区偏移、计划与坐标为条件，最多复用三条结果。后台调度和保存校验始终独立计算。

Release 使用 Rust 的 z 级体积优化、跨依赖完整 LTO 和单代码生成单元。优化构建的链接较耗时。Release 采用 panic=abort，遇到未处理的 Rust panic 会终止发生错误的进程。普通输入、定位和文件错误仍由程序处理。调试与测试保留展开能力。

## 构建和验证

需要 x64 MSVC Rust、Visual Studio C++ 工具及 Windows SDK 的资源编译器。rust-toolchain.toml 固定 1.100.1，Cargo.lock 固定依赖，GPUI Kit 0.13.0 匹配 gpui-pre 0.3.16，在管理进程内初始化；后台进程不创建界面组件。工程不引用同级项目。首次构建需要下载依赖。若全局 Cargo 镜像缺包，可在当前 PowerShell 进程中单独指定 CARGO_HOME。

~~~powershell
$env:CARGO_HOME = "$PWD\.cargo-home"
cargo fmt --check
cargo test --release --locked
pwsh -NoProfile -File .\scripts\release\build.ps1
cargo clippy --release --locked --all-targets -- -D warnings
pwsh -NoProfile -File .\scripts\release\branding-test.ps1
pwsh -NoProfile -File .\scripts\tests\smoke.ps1
# 检查自启、部分写入后重启和定位刷新。省略 -WaitForEvent 可跳过实际整分等待
pwsh -NoProfile -File .\scripts\tests\plan-recovery-test.ps1 -WaitForEvent
# 测试读取恢复、位置来源、慢响应与断开后退出
pwsh -NoProfile -File .\scripts\tests\ipc-recovery-test.ps1
# 模拟恢复失败、备份占用、跨重启退出高对比度和定位缓存更新
pwsh -NoProfile -File .\scripts\tests\recovery-test.ps1
# 验证连续超时后的回执同步，保留另一项未提交的计划
pwsh -NoProfile -File .\scripts\tests\ui-test.ps1 -Recovery
# 调试构建同时检查首帧、确认按钮、选中分段和时间弹层的 GPUI 断言
cargo build --locked
pwsh -NoProfile -File .\scripts\tests\ui-test.ps1 -Binary .\target\debug\lumenarc.exe
# 模拟首次连接失败和延迟授权，检查草稿及位置选择
pwsh -NoProfile -File .\scripts\tests\ui-test.ps1 -P2
# 仅阻止测试窗口写入采样，核对诊断导出和恢复
pwsh -NoProfile -File .\scripts\tests\ui-test.ps1 -P3
pwsh -NoProfile -File .\scripts\tests\migration-test.ps1
# 可用 -LegacyBinary 指定原始 Solume 0.7.0 EXE，以旧版实际生成的测试数据验证升级。
pwsh -NoProfile -File .\scripts\tests\events.ps1
pwsh -NoProfile -File .\scripts\tests\ui-test.ps1
pwsh -NoProfile -File .\scripts\tests\ui-test.ps1 -Support
pwsh -NoProfile -File .\scripts\tests\ui-test.ps1 -Reconnect
pwsh -NoProfile -File .\scripts\tests\stability.ps1
# 使用独立副本验证任务栏按钮仅随管理窗口出现
pwsh -NoProfile -File .\scripts\tests\taskbar-test.ps1
pwsh -NoProfile -File .\scripts\performance\idle.ps1 -Seconds 305
pwsh -NoProfile -File .\scripts\tests\sampling-test.ps1
pwsh -NoProfile -File .\scripts\performance\handles.ps1 -Rounds 50
# 独立组件实验只创建和释放定位对象，不申请权限或读取坐标
cargo run --release --locked --example handle-lab
# 反复打开与关闭隔离窗口，每轮先测从无后台启动，再测后台存活时重新打开
pwsh -NoProfile -File .\scripts\performance\startup.ps1 -Runs 5
# -Compare 指定旧版 EXE 路径。下例在打开后多观察 8 秒，再用两项日照计划测试唤起
pwsh -NoProfile -File .\scripts\performance\startup.ps1 -Runs 5 -HoldSeconds 8 -SolarReopen
# 通过隔离托盘左键回调唤起，包含宿主创建进程的时间
pwsh -NoProfile -File .\scripts\performance\startup.ps1 -Runs 7 -SolarReopen -TrayReopen
# ui-test.ps1 可传 -Binary 指向其他版本，截图前同时记录各页私有工作集和提交内存
~~~

输出 target\release\lumenarc.exe。build.rs 生成图标并嵌入版本资源。smoke.ps1 需 PowerShell 7，在隔离目录启动真实后台和管道，用文件替代主题，用文件代替登录启动项、定位和高对比度，关闭主题广播，等待下一个整分钟检查调度。测试脚本使用 LUMENARC_TEST_DIR，并同步设置旧版兼容变量 SOLUME_TEST_DIR。正常使用时请勿设置这两个变量。测试产生的目录留在 target 下。详见 [验收记录](validation.md) 和 [性能分析](performance.md)。

## 发布前隐私检查

使用 PowerShell 7 在仓库根目录运行发布构建脚本。脚本会对工作目录、Cargo 缓存和构建目录应用 Rust 路径重映射，编译完成后核对 Windows 资源并检查 EXE。使用本地依赖缓存时可加 `-Offline`。直接运行 Cargo 默认构建不包含这些发布检查。

在 GitHub 邮箱设置中确认专用的 noreply 地址，并仅对当前仓库设置 `git config --local user.email`。发布前检查实际待推送的分支。本地归档分支含有历史交付物，只推送通过检查的公开分支。以下示例中公开分支名为 `github`，普通 GitHub 克隆可改用 `main`。

~~~powershell
.\scripts\release\privacy-test.ps1 -Ref github
.\scripts\release\privacy-test.ps1 -Binary .\target\release\lumenarc.exe
.\scripts\release\privacy-test.ps1 -Archive .\dist\LumenArc-0.8.2-r1-windows-x64.zip
~~~

检查范围包括可达历史中的提交邮箱和敏感文件名、发布文件内的个人目录与常见邮箱特征，以及便携包内嵌的源码 ZIP。检查不会上传文件。截图、文档内容和自定义文件仍需人工复核。

## 发布归档

重建 0.8.2-r1 发布包时，请使用 `pwsh -NoProfile -File .\scripts\release\package.ps1 -Ref v0.8.2-r1 -Revision r1`。修订号同时用于便携包与内嵌源码包的文件名，EXE 版本仍为 0.8.2。先核对草稿中的四个附件与摘要，再发布正式版。

GitHub 分支提供源码、文档、测试脚本和界面截图。验收及性能记录中的 `dist/` 路径指向本地发布归档。构建 EXE 不会自动更新归档。

在已有交付图标的本地归档仓库中，先完成发布构建并准备好公开提交，再运行 `pwsh -NoProfile -File .\scripts\release\package.ps1 -Ref github`。脚本从指定提交导出源码，核对构建输入、内嵌图标和 EXE，在新的临时目录生成便携包、独立源码包和发布专用 SHA-256 清单。打包不会改动已发布的文件。

在含有完整发布归档的本地仓库中，可以运行 `pwsh -NoProfile -File .\scripts\release\distribution-test.ps1`，对照 `dist/SHA256SUMS.txt` 核对已跟踪的交付文件。GitHub 检出和独立源码包不含这些归档，构建和常规测试均可跳过此项。
