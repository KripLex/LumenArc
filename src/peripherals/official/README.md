# LumenArc 官方适配器

这个独立 Cargo 工作区生成两个 Windows x64 程序。各入口和 device.toml 放在同名子目录。两个程序走相同的 v2 常驻协议，共用安全检查和 HID 传输实现。CHERRY 入口选择型号 0，Keychron 入口选择型号 1。协议入口及硬件事务位于 src/lib.rs 与 src/hid/config.rs。

在本目录执行以下命令。首次构建需要 Rust 2024 工具链、MSVC 和 Windows SDK，以及可下载锁定依赖的环境。

```powershell
cargo build --locked --release
cargo test --locked --all-targets
```

常规测试不访问设备。标记为 ignored 的测试可能直接访问实物，请勿批量执行。应用构建会在自己的 OUT_DIR 中使用这份锁文件离线构建两个程序，嵌入的设备清单与协议支持档位必须一致。

## 隔离验证

在新开的 PowerShell 7 窗口中运行下列脚本。它给两个程序传递测试目录，使用模拟设备。测试目录没有 mock-official 标记时，模拟模式返回未连接。不要对真实设备运行模拟写入示例。

```powershell
$previous = $env:LUMENARC_TEST_DIR
try {
    $env:LUMENARC_TEST_DIR = (New-Item -ItemType Directory (Join-Path $env:TEMP ([guid]::NewGuid()))).FullName
    New-Item -ItemType File "$env:LUMENARC_TEST_DIR/mock-official" | Out-Null
    '{"op":"status","refresh":true}' | ./target/release/cherry-mx83.exe
    '{"op":"status","refresh":true}' | ./target/release/keychron-m6-1k.exe
} finally {
    $env:LUMENARC_TEST_DIR = $previous
}
```

## 作为参考实现

- src/protocol.rs 定义状态和允许的回报率。src/hid/mod.rs 完成身份、接口、会话和就绪检查，监听接收器。src/hid/bluetooth.rs 只读取已连接设备的 Windows 电池缓存。
- CHERRY 仅改变目标连接的配置段。Keychron M6 1K 经典版的双档位必须一致，写入后同步变化。接收器的配对和无线通信检查见 src/hid/radio.rs。
- 事务开始前允许取消。之后必须完成硬件协议并核验整个配置快照。沿用原 peripheral-backups 目录和四个历史接口编号。未确认写入保留 pending 文件，不能直接删除。
- 运行正式程序会访问真实设备。参考实现中的型号和固件限制只适用于列出的设备。开发社区适配器时必须更改 ID、隔离备份位置并按实际设备重做身份及可逆性检查。不要让第二份程序控制相同设备。
