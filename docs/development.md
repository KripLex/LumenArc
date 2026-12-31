# 晨昏线 · 开发与测试

[返回首页](../README.md) · [界面设计](design.md) · [发布验收](validation.md) · [显示与电源复核](power-review.md)

## 依赖和打包检查

- 运行 `pwsh -File scripts/tests/dependencies.ps1` 检查 Windows 构建依赖和完整锁文件。运行 `cargo deny --locked check advisories` 核查所有目标的 RustSec 公告。Linux 的桌面门户和 Web 的图标请求也纳入检查。
- Windows 工作流在推送 main、提交拉取请求或手动触发时检查格式、依赖、打包链接、Clippy 和单元测试。GitHub CodeQL 使用仓库默认配置扫描 Rust。
- 运行 `pwsh -File scripts/tests/portable-links.ps1` 检查链接处理。便携包中已有的文档和截图使用本地相对路径，仅在源码包内的文件改用对应提交的 GitHub 链接。离线阅读时可解压随附源码并打开其中的 docs。打包时若目标缺失或越出目录则停止。

## 项目结构

- `src/` 放置 Rust 源码和单元测试，`examples/` 放置独立实验。
- `docs/` 收录[产品目标](product.md)、设计、使用、开发和验收资料，`docs/images/` 保存首页截图。
- `scripts/tests/` 放置隔离回归，`scripts/common/` 提供文件模拟和测试进程管理。计划恢复与命令回执测试现分别命名为 `plan-recovery-test.ps1` 和 `ipc-recovery-test.ps1`。
- `scripts/performance/` 放置性能实验，`scripts/report.ps1` 汇总诊断报告，`scripts/release/` 负责构建、隐私检查和归档核验。

Rust 2024 主工作区与独立的官方适配器工作区。src/main.rs 管理单例、隐藏顶层窗口和原生托盘。后台只使用隐藏的 Win32 工具窗口收取通知，不创建任务栏代理窗口。src/shell.rs 负责管理窗口图标和退出确认。管理页用 GPUI 绘制，使用 Segoe Fluent Icons 和 WinUI 3 风格控件。--background 静默启动，--settings 打开管理界面。ipc.rs 使用拒绝远程连接的本地命名管道、所有者 ACL 和客户端会话检查。background.rs 串行处理命令、注册表变化及一次性接收超时，系统时间变化、电源和设置通知触发重算。后台不主动唤醒电脑。设置窗口使用一个刷新计时器，普通页面每 5 秒检查后台版本，连接正常的概览和三个设备页每 500 毫秒检查。概览离线时退回 5 秒重试。仅时间戳变化不触发刷新，设备读数时间对应最近一次发布的快照。手动扫描、恢复原值和该页保存后，首次检查提前至 350 毫秒。IPC 回执包含该次状态的版本号。已连接时仅在版本变化或跨分钟时获取完整状态。窗口关闭后停止轮询。

core.rs 使用 jiff 和本地太阳坐标算法，按 UTC 计算并在本地日期筛选，跨日排序。南北纬 65° 及以上按 UTC 日自适应细分接近地平线的时段，以秒为单位查找升落事件，同一半天内的日出和日落也分别计入。夏令时缺失时刻向后找到首个有效分钟，重叠取第一次。后台和设置窗口收到 Windows 时间或设置变更通知时会清除 jiff 系统时区缓存。旧配置与运行记录继续使用原有 Unix 时间戳单位。native.rs 仅差量修改 HKCU\Software\Microsoft\Windows\CurrentVersion\Themes\Personalize 中 AppsUseLightTheme 和 SystemUsesLightTheme 的 DWORD，再回读。后台线程广播 WM_SETTINGCHANGE / ImmersiveColorSet。未启用 WindowsThemeElement 补充通知，保留在兼容性复测后决定，避免无依据地重复广播。不会重启 Explorer 或更改壁纸、强调色。登录启动通过 HKCU Run 的 LumenArc 值实现。

## 导航与自动化记录

界面使用 Page 枚举，页面顺序与诊断采样 ID 分开。旧采样 ID 5 保留，屏幕亮度、待机设置、电源模式分别使用 6、7、8。设备页之间共享最近一次检测，同时保留各页编辑的供电来源和草稿。单屏即时调节传入显示器标识、检测版本和增减方向。后台在该版本内按标识排序定位目标，设备线程重新核对设备集合后，根据最新硬件读数逐次调整。

src/activity.rs 管理仅限本机的 500 条有界历史。设备线程只向后台发送本次变更，后台合并颜色事件并原子写入 activity.json。管道只携带记录版本及读写错误标志，管理窗口在版本变化或后台更换时读取历史。运行 scripts/tests/ui-test.ps1 -Dashboard 检查概览、手动调整及记录隐私，scripts/tests/power-test.ps1 验证设备来源、重启和激活失败。

## 显示与电源

当待机超时索引达到 2,147,483,647 秒时，程序按异常值处理。这是本应用的保守写入保护。恢复旧备份时跳过异常原值，先写入本机 `power-skipped-*.json`，成功后才能缩减原值清单。若存档失败，保留活动备份。应用设置范围以外的普通自定义秒数仍可原样恢复。

`src/power.rs` 复用 `core::schedule`，每个分区有独立的时段设置，数值按插电白天、插电夜间、电池白天、电池夜间排列。旧配置缺少整个 power 字段时默认关闭。独立工作线程串行执行硬件操作，后台通过内部消息接收读数和临时覆盖。系统发出电源和显示通知时重新核对，计划启用且未暂停时另有 30 秒兜底检查。暂停期间跳过例行检查，手动重新检测和设备事件仍可刷新读数。后台复用同一份未变化的配置，避免每次 IPC 查询都复制所有历史屏幕配置。恢复先持久化停用，再逐项回写核验。

`src/power/hardware.rs` 与 `hardware/wmi.rs` 处理电源计划、模式偏好、WMI 和 DDC/CI。设置了隔离测试目录时仅操作模拟文件。运行 `scripts/tests/power-test.ps1` 检查真实后台与模拟设备的联动，使用 `scripts/tests/ui-test.ps1 -Power` 检查三个独立页面及紧凑窗口。两者都可用 `-Binary` 指定本地构建产物。真机验收需另行核对真实插拔、休眠可用性、显示器重连以及恢复后各原始读数和活动方案标识。

内屏亮度由同一可执行文件的 `--wmi-worker` 子进程处理。每轮扫描按需启动一次，通过匿名管道返回内屏列表、当前亮度和档位。同一批设备共享该进程，按本轮索引请求复查或写入，写后回读仍在子进程内完成。最后一个内屏对象释放时关闭管道并等待退出。每次请求最多等 30 秒，通信失败后不复用该通道。外接屏幕继续使用 DDC/CI。低亮度试用仍由 `--brightness-worker` 负责确认和恢复，通信失败时仅为恢复重新识别设备，核对标识、档位和当前值，避免再次试写。

以下只读检查默认跳过。单元测试程序使用独立入口，因此需指定本次构建的应用程序路径。若设置了 `CARGO_TARGET_DIR`，相应调整路径。第一项枚举硬件、读数并构造 WMI 写入参数。第二项需要支持 WMI 的内屏，连续扫描 50 次，核对子进程退出及父进程句柄数。两项均不调用硬件写入方法。

```powershell
cargo build --locked --release
$env:LUMENARC_WMI_TEST_EXE = (Resolve-Path ./target/release/lumenarc.exe).Path
cargo test --locked power::tests::windows_read_only_probe -- --ignored --nocapture
cargo test --locked windows_wmi_sessions -- --ignored --nocapture
```

原始设置保存在 `power-originals.json`，`power-guard.json` 保存需要保护的目标标识。新增时先将新项标为 `provisional` 并保存，再写清单，最后保存正式原值。同一分区的新增原值和待写超时会一起提交。三个步骤全部成功后才允许执行依赖该备份的设备写入。分区之间独立处理，写入前还会核对计划是否已变更。重启时先从清单清理未提交项，再丢弃这些临时原值。旧版未带此标记的记录仍按正式备份处理。恢复核验通过后先缩减清单再删除对应记录。若清单包含原值文件中缺少的目标，停止写入并提示用户。旧版没有清单时，使用运行状态中的目标辅助核对。

超时写入前先将原值记录的 `applied` 设为 `false` 并持久化。成功重新应用同一活动电源计划后，才记录生效或完成恢复。即使 `state.json` 未能写入，重启后也会依据原值记录重试。旧版原值记录缺少此字段时按待确认处理。

亮度历史记录当前时段首次观察、手动覆盖开始或最近一次手动修改的时间，以及是否已确认设备离线。读数稳定时沿用原时间，避免周期性重写 `state.json`。读取失败和枚举不完整时不推断离线。已保存的分屏配置移除设备后，清除其运行历史并保留原值。日照事件以实际跨越为准。单次最多扫描 16 台显示器，配置允许保存 64 台，超限时先提示清理历史设备。停用时跳过新设备登记。

确认框固定显示该次备份清单。后台用分区记录的版本核对确认内容，按设备范围和数值重新校验显示文本。新亮度记录保存原始范围，旧记录在设备可读时核对。超时记录中的 `intent` 标注本次拟写入的值，待生效的索引即使遇到旧的手动保持也会重试。待生效时将已核实的读数、手动保持和到期边界保存到 `checkpoint`，重启后可覆盖滞后的 `state.json` 记录。方案生效后只保留尚未到期的手动覆盖。批量恢复结束时重新核对活动方案与各项读数，保留发生冲突或读取失败的备份。

接受恢复前在本地创建 `power-restore-{g}.pending`。仅在该分区原值全部核验并从备份中移除后清理标记。退出时等待工作线程最多 1200 毫秒，给 IPC 回执留出时间。若中断，下次启动提示用户重试。普通停用不会创建标记。供电通知到达时立即采集状态，队列合并时同时保留插电与电池的观察结果。显示器刷新请求序号和页面版本分开记录。普通轮询发现可调设备集合、不可读设备或枚举完整性变化时也会更新版本。分屏保存时校验版本和移除对象。

运行 `pwsh -File ./scripts/tests/power-regression-test.ps1 -Idle` 验证中断恢复、过期手动保持、备份一致性、设备重连、高对比度及两轮空闲写盘。运行 `scripts/tests/events.ps1` 验证停用时的设备通知与过期保存拦截。两轮空闲检查约需 62 秒，省略 `-Idle` 可跳过该部分。

第三轮复核运行 `pwsh -File ./scripts/tests/power-boundary-test.ps1` 检查清单写入失败、批量恢复冲突、配置与运行状态不同步、切换统一亮度时移除离线屏幕。另运行 `pwsh -File ./scripts/tests/events.ps1` 检查设备读取恢复和工作线程繁忙时的供电往返。两者都使用隔离模拟设备。

运行 `pwsh -File ./scripts/tests/power-io-test.ps1 -Idle` 检查分区备份写入次数。脚本监听模拟目录内 `power-originals.tmp` 和 `power-guard.tmp` 的创建事件。每次原子保存创建一个临时文件，写入并同步到磁盘后再替换正式文件。`-Idle` 额外等待 32 秒，验证暂停期间例行检查停止、手动刷新可用、恢复后立即执行计划。

主题注册表变化和主题消息触发颜色检查，只有到期或收到相关系统通知时才刷新电源设备。常规设备检测的报告和运行历史都与上次相同时，工作线程无需再次通知后台。显式扫描和恢复始终返回处理结果。后台同时检查设备之外的可见变化，包括高对比度、颜色、托盘和采样状态。版本包含后台进程标识，避免重启后沿用旧窗口的版本。

运行 `pwsh -File ./scripts/tests/events.ps1 -Burst` 检查混合设备通知合并、显式检测和唤醒接手、供电切换及过期保存拦截。测试还会模拟屏幕从 120 Hz 变为 60 Hz，验证检测期间拒绝基于旧读数的操作，重新检测后允许调整。Windows CI 已包含此项。

完成 Debug 构建后，运行 `pwsh -File ./scripts/tests/probe-display.ps1 -Python (python -c "import sys; print(sys.executable)")` 检查外设重试。测试会添加一个模拟耳机。只有重扫发现耳机、原鼠标会话重新返回有效读数，且重试期限前仍只有一次写入尝试，检查才通过。

运行 `pwsh -File ./scripts/tests/dashboard-test.ps1` 检查短时间重开概览与关窗后的三次资源采样，实际等待约 5 分钟。此脚本与 `events.ps1` 均可通过 `-Binary` 指定测试程序。

运行 `pwsh -File ./scripts/tests/events.ps1 -Refresh` 检查重复通知、主题和亮度状态隔离、空闲刷新及下一次轮询是否仍能发现变化。运行 `pwsh -File ./scripts/tests/ui-test.ps1 -Power` 检查设备读取晚于首次刷新时页面能否显示新值。

## 显示器重连、恢复冲突与云母刷新

后台用 `screens_scanned` 区分未扫描和已扫描的空列表。扫描前拒绝分屏保存并触发扫描。`power_scan_requested` 单独记录当前后台是否已收到完整扫描请求。仅启用亮度时也会读取屏幕，但其他分区仍需要完整扫描。电源页连接新后台后通过 `EnsurePowerScan` 补扫，恢复对显示器变化的监听。自动请求保留用户命令的消息和回执，重复请求不会再次扫描。扫描完成后，窗口把重新上线、暂时不可读或枚举不完整且仍有已保存配置的屏幕补回草稿，保留其他屏幕的编辑。

同一后台首次由统一亮度切换到分屏时，未建档屏幕的手动保持可沿用到新配置，仍需通过时段、供电和当前目标检查。旧分屏记录不能跨配置版本复用。

完整扫描后，唤醒、显示设备变化和供电切换会立即使旧设备列表失效，并刷新包括停用分区在内的读数。唤醒不依赖额外的显示变化消息。普通检查先读到供电变化时也会刷新全部分区。移除屏幕配置时，后台保留原请求的回执通道，由设备线程执行只读的 VerifyRemoval，读完屏幕即返回 VerifiedScreens，不执行计划、重试超时写入或修改运行历史。核验期间到达的设置或设备通知会使结果失效。窗口通过 verifying_removal 跟踪操作编号，管道等待超时后继续轮询同一操作，直至收到最终回执或确认后台更换。只有配置、设备列表、扫描请求和供电仍匹配，且待删除设备均确认离线时，才提交配置。供电不匹配时拒绝保存，并将现场采集的供电样本传给刷新任务，以识别设备线程繁忙期间的短暂切换。若通知已确认供电切换而工作线程读不到供电，先解除旧覆盖，等工作线程读到供电后再写设备。

运行状态和超时检查点用 `supply_epoch` 记录供电版本，旧文件默认为 0。首次确认供电后版本至少为 1，每次确认供电切换或明确执行「恢复计划」时递增，使已解除的手动设置不会在检查点清理失败后重新生效。启动时若保护清单暂不可读，先用 `startup_sample` 和 `startup_reset` 记录本次启动实际观测的供电与重置操作，待基线核实后再合并。同一次启动的暂存样本共用 startup_id，重复读到相同供电不会触发额外的状态写盘。连续启动都无法读取保护清单时，`earlier_starts` 最多记录 16 批历史观察。达到上限时优先合并供电相同且后一次没有重置的相邻记录。若没有可合并的记录，则保守地标记重置。超时检查点用 `resolved_startup` 和 `resolved_prefix` 保留最近一次及之前最多 16 次已处理的启动编号。检查点版本较高时，跳过已匹配的历史前缀，继续核对后续真实供电变化。正常运行期间若保护清单暂时不可读，后台用 `reset_pending` 标记待解除的覆盖，同时保留设备标识以便核对备份。旧重置标记只作废其版本及更早的记录。启动时先比较两个文件的供电版本，再按当前供电、分区版本、目标和时段核验手动保持。工作线程暂时无法读取供电时，保留最新的供电历史，等待可靠读数。首次把供电版本从 0 升为 1 时，供电未变则保留其他分区的手动设置。两个旧文件供电冲突时，仅在超时仍待激活、供电及分区版本匹配、写入意图与当前时段目标一致且设备读数与手动记录一致时，才允许该检查点优先。若旧格式待激活的手动超时尚未确认供电，只推迟超时检查点的合并与回写。继续记录可靠的外屏离线状态、计算各分区日程并允许其他分区恢复原值。如果供电已确认但旧超时索引暂不可读，有冲突的候选记录标记为 `needs_readback`。恢复读取后还要核对实际值、目标、分区版本和时段。亮度配置单独记录，以便在等待期间识别首次分屏建档。备份暂不可读时仍记录完整枚举确认的离线屏幕，禁止写入设备。两个文件都无法记录变化时，重启后只能依据最后成功保存的信息判断。

启动编号列表在运行状态中只保存一份。原值备份将列表附在当前供电版本中按键排序最后一条有效超时检查点上，与启动选择最新检查点的顺序一致。旧版 state.json 可在 128 KiB 内读取，加载时移除各索引重复的编号列表。新写入的状态仍限制为 64 KiB。管道回复超过 65,532 字节时，省略窗口不需要的内部电源历史，保留设备报告、配置和操作回执。

保护清单暂不可读时，重连后的首次亮度可能是开机默认值。后续可靠读数发生变化时，立即记录新的手动亮度，避免再次断连后恢复旧值。此期间也会跟踪已在统一模式下检测到的屏幕，以便首次保存分屏时核对配置版本。旧超时运行记录与检查点一致时沿用手动变更检测。两者冲突时才需要验证候选值。多次启动读到相同供电且没有重置时，仍允许延后核对。真实切换或主动恢复会使旧保持失效。

窗口提交 `RestoreChecked` 时，后台先核对已发布的版本，再确认设备线程没有待处理或正在执行的任务，并只读核对磁盘备份、分区版本和保护清单。任一检查失败时，后台保持配置和已有恢复标记不变，通过命令回执的 `msg` 提示原因，并发起扫描。等扫描结束后，用户可以重新确认。设备线程实际恢复前仍会再次核对版本。

本地配置中的 `screen_versions` 保存递增序号、当前独立配置的版本及三个电源分区的计划/启用版本，并在加载时校验一致性。新增或重新添加设备时分配新序号，修改已有档位不改变序号。配置导出不包含版本，导入时按本机设备列表与分区变化更新版本。运行历史的 `profiled` 用于识别已移除的独立配置，`profile_revision` 与 `group_revisions` 分别用于识别已重新添加的设备和已变更或重启用的分区。旧配置和旧历史的版本默认为零。重启时丢弃与新配置不符的手动覆盖，其他设备的覆盖和原始备份不受影响。

恢复写入前和删除原值备份前，工作线程通过原先的 WMI 实例、DDC/CI 句柄、供电模式或电源方案与索引重新读取目标。写入前只接受初次读数或原始值，最终核验只接受原始值。遇到冲突或读取失败，会保留对应原值并提示重试。

Windows 设置窗口对 `WM_SETTINGCHANGE` 和 `WM_THEMECHANGED` 使用容量为 1 的异步通道合并通知。窗口在启动、外观通知和后台刷新时更新缓存的高对比度、透明与云母状态，任一状态变化时触发重绘，渲染帧不再重复查询系统接口或注册表。后台也将透明开关纳入版本判断，重复通知不会单独引发刷新。

运行 `scripts/tests/ui-test.ps1 -DisplayChanges` 验证普通重连、后台重启后重连、空闲窗口透明开关和高对比度切换。云母测试在支持的系统上读取测试窗口的 DWM 属性，使用模拟开关。`scripts/tests/power-boundary-test.ps1` 验证三个分区的恢复冲突、未扫描时拒绝删除、重新添加设备后运行状态写入失败的重启行为。`scripts/tests/events.ps1 -Refresh` 检查后台是否只发布一次透明开关变化。

## 启动和体积优化

双击时由当前进程打开管理窗口，后台按需启动，数据读取与图形平台初始化重叠。时间和经纬度控件在首次进入各自页面时分别创建，切页保留草稿。图标在构建时生成，16 到 64 像素保留位图，96 像素及以上各档使用无损 PNG。无需解包 EXE、附带资源目录或另装 GPUI。

管理窗口启动时，先为 GPUI Kit 指定等宽字体，再加载内置浅色与深色主题。品牌名优先使用 Segoe UI Variable。DirectWrite 找不到该字体时，直接使用 GPUI 原先回退的 Segoe UI 常规字重。程序不会安装或修改机器字体。日照预览以秒、时区偏移、计划与坐标为条件，最多复用三条结果。后台调度和保存校验始终独立计算。

Release 使用 Rust 的 z 级体积优化、跨依赖完整 LTO 和单代码生成单元。优化构建的链接较耗时。Release 采用 panic=abort，遇到未处理的 Rust panic 会终止发生错误的进程。普通输入、定位和文件错误仍由程序处理。调试与测试保留展开能力。

## 构建和验证

### 工具与依赖

使用 Windows x64 MSVC 工具链、Visual Studio C++ 构建工具和 Windows SDK 的资源编译器。完整回归使用 PowerShell 7.4 或更高版本。运行 Python 适配器用例前，用 `python -c "import sys; print(sys.executable)"` 确认 Python 3 解释器能启动。

[rust-toolchain.toml](../rust-toolchain.toml) 固定 Rust 1.100.1。GPUI Component 0.13.0 匹配 gpui-pre 0.3.16。请将 [vendor 依赖补丁](../vendor/README.md) 与源码一同保留。工程不引用同级项目。管理进程初始化 Windows 后端、组件与图标资源，后台进程不创建界面组件。

主程序和[官方适配器](../src/peripherals/official/README.md)各自维护一份 `Cargo.lock`。[build.rs](../build.rs) 会以 `--release --locked --offline` 编译两个适配器并嵌入主程序。即使主程序允许联网，嵌套构建也必须能从同一个 Cargo 缓存读取适配器依赖。

### 准备缓存与离线检查

从仓库根目录运行。若要使用项目缓存，在当前 PowerShell 会话中设置 `CARGO_HOME`。已有完整缓存时跳过两条 `fetch` 命令。改用其他缓存或更新锁文件后，先在联网环境中补齐依赖。

~~~powershell
$env:CARGO_HOME = "$PWD\.cargo-home"
cargo fetch --locked --target x86_64-pc-windows-msvc
cargo fetch --locked --target x86_64-pc-windows-msvc --manifest-path src/peripherals/official/Cargo.toml
~~~

以下命令禁止联网和更改锁文件。主程序的 `check` 不执行完整链接或回归测试。适配器常规测试默认跳过真实设备探测。

~~~powershell
cargo check --frozen --all-targets
cargo test --frozen --manifest-path src/peripherals/official/Cargo.toml --all-targets
~~~

单独运行 Cargo 检查时，如果嵌套构建在很深的临时路径中失败，可将 `CARGO_TARGET_DIR` 指向较短的独立目录后重试。只有提供 `-Binary` 或 `-Exe` 等参数的脚本才能显式指定其他程序路径。

完整回归建议使用默认的 `target/`。`review-power.ps1`、`probe-display.ps1`、`edges.ps1` 和 `build-delay.ps1` 直接读取 `target/debug/lumenarc.exe`，通用测试宿主默认读取 `target/release/lumenarc.exe`。如在当前会话中改过输出目录，先执行 `Remove-Item Env:CARGO_TARGET_DIR -ErrorAction SilentlyContinue` 清除该会话的环境变量，再按下节重新构建。此命令不会删除编译目录。

### 常用构建与回归

完整的持续集成步骤见 [Windows 工作流](../.github/workflows/windows.yml)。下列命令还包括本地 Release 构建和界面回归。

~~~powershell
cargo fmt --all --check
cargo fmt --manifest-path src/peripherals/official/Cargo.toml --check
cargo test --manifest-path src/peripherals/official/Cargo.toml --locked --all-targets
cargo clippy --manifest-path src/peripherals/official/Cargo.toml --locked --all-targets -- -D warnings
pwsh -NoProfile -File .\scripts\tests\dependencies.ps1
# 检查本机状态文件的 Git 忽略与发布归档过滤规则
pwsh -NoProfile -File .\scripts\tests\local-files.ps1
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
# 双屏极低亮度、刷新率取消与恢复、只读诊断、历史解锁及暂停恢复
pwsh -NoProfile -File .\scripts\tests\adjustment-regression.ps1 -Binary .\target\debug\lumenarc.exe
# 从全新配置通过实际窗口保存供电计划，无需定位
pwsh -NoProfile -File .\scripts\tests\ui-test.ps1 -SupplyOnly -Binary .\target\debug\lumenarc.exe
pwsh -NoProfile -File .\scripts\tests\ui-test.ps1 -Binary .\target\debug\lumenarc.exe
# 模拟首次连接失败和延迟授权，检查草稿及位置选择
pwsh -NoProfile -File .\scripts\tests\ui-test.ps1 -P2
# 仅阻止测试窗口写入采样，核对诊断导出和恢复
pwsh -NoProfile -File .\scripts\tests\ui-test.ps1 -P3
pwsh -NoProfile -File .\scripts\tests\migration-test.ps1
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
# -Compare 指定对照用的 EXE 路径。下例在打开后多观察 8 秒，再用两项日照计划测试唤起
pwsh -NoProfile -File .\scripts\performance\startup.ps1 -Runs 5 -HoldSeconds 8 -SolarReopen
# 通过隔离托盘左键回调唤起，包含宿主创建进程的时间
pwsh -NoProfile -File .\scripts\performance\startup.ps1 -Runs 7 -SolarReopen -TrayReopen
# ui-test.ps1 可传 -Binary 指向其他版本，截图前同时记录各页私有工作集和提交内存
~~~

输出 target\release\lumenarc.exe。build.rs 生成图标并嵌入版本资源。smoke.ps1 需 PowerShell 7，在隔离目录启动真实后台和管道，用文件替代主题，用文件代替登录启动项、定位和高对比度，关闭主题广播，等待下一个整分钟检查调度。测试脚本会自动设置隔离目录。正常使用时请勿手动设置测试环境变量。测试产生的目录留在 target 下。详见 [验收记录](validation.md) 和 [性能测试](performance.md)。

## Windows 安装包

在完整 Git 检出中使用 Inno Setup 7（已验证 7.1.1）和 PowerShell 7.4 或更高版本。安装包与便携包独立构建。当前为未签名版本，编译时显式关闭签名。正常安装仅面向当前用户，默认安装到 `%LOCALAPPDATA%\Programs\LumenArc`。首次安装可选择目录，覆盖升级复用已有路径。请先结束屏幕试用并从托盘退出旧版。卸载保留用户配置、记录及设备备份，若需恢复硬件原值请先在应用内操作。

卸载器在 `usAppMutexCheck` 调用安装目录的 `LumenArc.exe --quit-for-uninstall`。程序核对运行路径，有窗口时沿用托盘退出确认，仅后台运行时发送退出请求。卸载器最多轮询 20 秒，再由 AppMutex 拦截仍在运行的实例。该改动需要更新卸载器，应用内更新保留原卸载器。运行 `pwsh -File scripts/tests/ui-test.ps1 -Binary ./target/debug/lumenarc.exe -Uninstall` 可用本机 `target/inno-tools/compiler/ISCC.exe` 编译隔离测试包，验证自选安装目录、原位升级、托盘、窗口、未保存草稿和便携版共存场景。

~~~powershell
$compiler = 'C:\Program Files\Inno Setup 7\ISCC.exe'  # 按实际安装位置修改
$out = Join-Path $PWD "target/installer-$([guid]::NewGuid())"
pwsh -NoProfile -File scripts/release/installer.ps1 -OutputDirectory $out -Compiler $compiler
pwsh -NoProfile -File scripts/tests/installer-test.ps1 -PackageDirectory $out -Compiler $compiler
~~~

`installer.ps1` 默认调用发布构建，可用 `-Offline` 复用依赖缓存。也可传入同一提交已验证的 `-Binary` 和 `-Sha256`。若未找到图标，请用 `-Icon` 指定本次构建生成的 LumenArc.ico。输出目录必须尚不存在。

各入口查找 Inno Setup 7 编译器的方式不同。下表中的项目路径指 `target/inno-tools/compiler/ISCC.exe`，不随 `CARGO_TARGET_DIR` 改变。

| 入口 | 未指定编译器时 | 支持 `-Compiler` |
| --- | --- | --- |
| `scripts/release/installer.ps1` | 依次检查项目路径、当前用户和系统的 Inno Setup 7 安装目录、PATH | 是 |
| `scripts/tests/installer-test.ps1`、`scripts/tests/update-test.ps1 -Installed` | 仅使用项目路径 | 是 |
| `scripts/tests/ui-test.ps1 -Uninstall` | 固定使用项目路径，运行前确认该文件可用 | 否 |

安装器包括应用、许可证、NOTICE、图标许可和当前提交对应的源码归档，排除本地 dist 目录。构建目录中的 stage 保留供测试使用。回归脚本重新编译独立测试副本，替换安装标识、互斥量、快捷方式和注册表路径，不启动实际应用。对外发布前仍需对公开分支执行下方的隐私检查。

## 发布前隐私检查

使用 PowerShell 7 在仓库根目录运行发布构建脚本。脚本会对工作目录、Cargo 缓存和构建目录应用 Rust 路径重映射，编译完成后核对 Windows 资源并检查 EXE。使用本地依赖缓存时可加 `-Offline`。直接运行 Cargo 默认构建不包含这些发布检查。

在 GitHub 邮箱设置中确认专用的 noreply 地址，并仅对当前仓库设置 `git config --local user.email`。发布前检查待推送的提交和程序。

~~~powershell
.\scripts\release\privacy-test.ps1 -Ref HEAD
.\scripts\release\privacy-test.ps1 -Binary .\target\release\lumenarc.exe
~~~

检查范围包括可达历史中的提交邮箱和敏感文件名，以及发布文件内的个人目录与常见邮箱特征。[打包脚本](../scripts/release/package.ps1)还会检查便携包及内嵌的源码 ZIP。检查不会上传文件。截图、文档内容和自定义文件仍需人工复核。

## 统一适配器回归

主应用的 build.rs 使用 src/peripherals/official/Cargo.lock 构建两个独立 EXE。适配器使用主工程已有的依赖版本，在主程序 OUT_DIR 内独立构建，避免嵌套构建争用目标目录。单独构建请见[官方适配器说明](../src/peripherals/official/README.md)。原四个连接计划兼容保存，社区适配器按 ID 分别管理 USB 和接收器计划。

[适配器规范和样例](device-adapter-spec.md) 位于 docs 目录，便携包和安装包附带的源码归档均应包含这部分内容。测试只运行本地模拟代码。准备好主程序和 Rust 编译器后执行以下命令，Python 参数可省略，省略时跳过 Python 专项。

```powershell
$exe = (Resolve-Path ./target/debug/lumenarc.exe).Path
./scripts/tests/adapter-test.ps1 -Binary $exe -Python (python -c "import sys; print(sys.executable)")
./scripts/tests/adapter-v2-test.ps1 -Binary $exe -Python (python -c "import sys; print(sys.executable)")
./scripts/tests/ui-test.ps1 -Binary $exe -Adapters
```

### 跨连接、写入故障和容量回归

在仓库根目录用 PowerShell 7.4 或以上版本运行。以下场景使用 Debug 程序、文件模拟和独立的测试目录。构建记录测试需要 Git 检出。

```powershell
cargo build --locked --bin lumenarc
$python = python -c "import sys; print(sys.executable)"
./scripts/tests/review-v1.ps1 -Python $python
./scripts/tests/review-adapters.ps1 -Python $python
./scripts/tests/review-capacity.ps1
./scripts/tests/review-power.ps1
./scripts/tests/probe-v1.ps1 -Python $python
./scripts/tests/probe-adapters.ps1 -Python $python
./scripts/tests/probe-display.ps1 -Python $python
./scripts/tests/probe-capacity.ps1
./scripts/tests/probe-brightness.ps1
./scripts/tests/probe-history.ps1
./scripts/tests/probe-handoff.ps1
./scripts/tests/edges.ps1 -Python $python
./scripts/tests/incomplete.ps1 -Python $python
./scripts/tests/same-low.ps1
./scripts/tests/slow-exit.ps1
./scripts/tests/delay-exit.ps1
./scripts/tests/build-record.ps1
```

`edges.ps1` 比较两个连接模式完整的计划与临时覆盖，模拟写盘故障后重启、重复 ID 及替换清单。`incomplete.ps1` 检查扫描超限后同一请求的真实重试间隔。`same-low.ps1` 同时检查无备份和已有备份的同值试用。

`slow-exit.ps1` 模拟请求排队超时。`delay-exit.ps1` 调用 `build-delay.ps1` 在独立目录准备 Debug 副本和延迟标记，覆盖退出准备超时和读取准备回执后断开。该标记仅在隔离 Debug 后台生效。工作进程读到准备回执后，须通过同一管道提交退出确认。未确认时后台保留电源工作线程并恢复调度。交接完成后 UI 断管由 `probe-handoff.ps1` 验证旧版重启。

## 一键更新发布与验证

正式版使用标签 `vX.Y.Z`。从同一份干净的公开提交构建程序，然后按以下顺序生成附件。打包前检查 `dist/LumenArc.ico` 和 `dist/LumenArc.png` 是否存在且与本次发布匹配。主线忽略 `dist/`，全新检出时需另行准备这些资源。

```powershell
./scripts/release/build.ps1
$target = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { "./target" }
$exe = (Resolve-Path "$target/release/lumenarc.exe").Path
$installer = "$PWD/target/installer-$([guid]::NewGuid())"
./scripts/release/installer.ps1 -Binary $exe -Sha256 (Get-FileHash $exe).Hash -OutputDirectory $installer
./scripts/release/package.ps1 -Ref HEAD -InstallerDirectory $installer
```

### 构建输入和发布记录

1. [构建脚本](../scripts/release/build.ps1)检查暂存区和工作区中的受控输入，包括 `Cargo.toml`、`Cargo.lock`、`build.rs`、`rust-toolchain.toml`、`src/`、`vendor/` 和[适配器开发指南](adapters/适配器开发指南.txt)。普通 Markdown 改动不影响这个检查。发布前仍要检查完整工作区，确保要分发的文档已经包含在目标提交中。
2. 输入干净时，脚本从固定的 HEAD 提交导出输入快照，用独立的源码和输出目录编译，结束后清理临时目录。编译期间原工作区的短暂改动不会混入快照。输出目录位于 `CARGO_TARGET_DIR` 或默认的 `target/` 下，应预留全量编译空间。输入有本地改动时，脚本可在工作区编译，但不会为该次构建签发发布记录。
3. 写入记录前再次核对 HEAD 和输入。成功后在 `release/lumenarc.exe` 旁生成 `lumenarc.exe.build.json`，记录提交、输入摘要、锁文件、平台、构建配置、指南和程序哈希。记录必须指向真实提交。不同提交之间仅在受控输入相同且其他检查通过时才可复用记录。旧格式记录需要重新构建。
4. Rust 的 `include_str!` 保留指南的实际换行符。[Git 属性](../.gitattributes)固定该文件为 LF；即使 Git 差异为空，脚本也会比较工作区原始字节与提交中的文件。若出现换行差异，先保留自己的修改，将指南保存为 UTF-8、LF 后再核对。指南内容变化后需要重新构建。
5. 两个打包入口使用已验证记录中的程序哈希核对暂存 EXE，并核对源码 ZIP 中的指南。便携 ZIP 还会复核内部 EXE 和指南。安装包另查 `LICENSE` 和 `NOTICE`，并在调用 Inno Setup 时保持暂存 EXE 只读打开。

运行 `pwsh -NoProfile -File ./scripts/tests/build-record.ps1` 可在临时 Git 仓库中验证上述流程。测试用 Cargo 编译最小程序，并调用实际打包脚本。版本资源、品牌检查和 Inno Setup 使用测试替身。正式发布仍需对真实应用执行资源检查、安装与卸载回归及附件验收。

### 发布附件与在线更新

上传最后一条命令生成的便携 ZIP、源码 ZIP、LumenArc.exe、LumenArc-X.Y.Z-Setup-x64.exe 和 SHA256SUMS.txt。清单必须包含独立 EXE 和安装包的唯一校验值。未签名期间，发布权限和 GitHub HTTPS 是信任基础。

启用「自动检查更新」后，程序每天检查 GitHub Releases。用户也可在「设置」页的版本信息下方点击「立即检查」，或从托盘菜单选择「检查更新」。发现新版后，下载仍需用户确认。

更新下载使用 WinHTTP，单次接收超时为 60 秒，每个文件的下载预算为 15 分钟，重试沿用该预算。每次从 GitHub 原地址重新获取重定向地址。HTTP 206 只接受起点、终点和总长一致的剩余数据，200 替换已有数据，416 在重试额度内清空断点。断点仅保留在本次操作的内存中。运行日志记录文件、阶段、重试次数、字节数、耗时、HTTP 状态或 WinHTTP 错误号，不记录签名地址。

使用比最新正式版版本号低的已修复 Debug 构建作为 `-Current`，正式版主程序作为 `-Next`。运行 `scripts/tests/update-test.ps1 -Current <旧版> -Next <新版> -Online` 测试便携版，追加 `-Installed` 测试隔离安装版。官方安装包检查正在运行的正式版实例，请事先退出。使用 `scripts/tests/ui-test.ps1 -Binary <旧版> -UpdateNext <新版> -OnlineUpdate` 验证 GPUI 重试耗尽、手动重试及网络续传。在线用例实际下载并执行正式更新，请先核实目标版本，普通隔离测试仍使用本地文件。

安装版由当前用户的卸载项、安装路径与卸载器共同识别。安装包以 `/LUMENARCSTAGE=1` 解包到同卷临时目录，跳过注册、快捷方式和启动操作，更新进程再核验主程序、备份原文件并更新卸载项的显示版本。新增或移除安装文件、修改卸载逻辑时，需要同步维护更新文件列表和迁移策略。便携版只替换当前文件。两个候选进程在启动检查通过前等待更新进程放行，后台此时尚未启动设备调度。回滚覆盖替换及启动检查阶段，无法保证强制中断或放行后的运行时异常自动恢复。

使用两份可信的不同版本构建产物做本机隔离测试。以下命令中的 $old 和 $new 分别是旧版和新版 EXE 路径。

```powershell
./scripts/tests/update-test.ps1 -Current $old -Next $new
$compiler = 'C:\Program Files\Inno Setup 7\ISCC.exe'  # 按实际安装位置修改
./scripts/tests/update-test.ps1 -Current $old -Next $new -Installed -Compiler $compiler
./scripts/tests/ui-test.ps1 -Binary $old -UpdateNext $new
```
