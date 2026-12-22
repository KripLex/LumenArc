# GPUI 依赖维护

LumenArc 直接使用 Windows 后端、GPUI Component 和 GPUI Kit Assets。组件初始化、根视图、图标来源沿用 GPUI Kit 0.13.0 的行为。构建只需要本仓库和 Cargo 依赖，开发机上的其他项目与全局 Cargo 缓存无需修改。

## 来源

以下库来自 crates.io 的原始 `.crate`，解包前按原 Cargo.lock 核验 SHA-256。各目录保留上游的 `LICENSE-APACHE`。仓库保留编译库所用的源码、资源和构建脚本，省略上游独立测试、示例和基准目标。改过的 Rust 文件在开头标明修改。根目录 `Cargo.toml` 通过 `[patch.crates-io]` 指向这些目录。

| 包 | 原始归档 SHA-256 |
| --- | --- |
| [gpui-pre 0.3.16](https://crates.io/crates/gpui-pre/0.3.16) | `1187be100b89c72fde97a3cff45523ea097e8bce74e798d9395f96fdda0ff01c` |
| [gpui-pre-windows 0.3.16](https://crates.io/crates/gpui-pre-windows/0.3.16) | `04e1ede9f667cf0963cd268c308f547e66a23b66f756ef55bf638c097b516504` |
| [gpui-base 0.13.0](https://crates.io/crates/gpui-base/0.13.0) | `32a77e3d0a9fd6527d9616a1ede22460a8e7f94b5ce3b4873aa2c7aa2c823856` |
| [gpui-component 0.13.0](https://crates.io/crates/gpui-component/0.13.0) | `e2e4f712c3556b092e2865b46ad21f24f991161420ecdba3ca86ad065c3e9406` |
| [gpui-kit-assets 0.13.0](https://crates.io/crates/gpui-kit-assets/0.13.0) | `74055c3cbad7e5a496ba680d688854d63684bda070af782ebeeba655b3259eb1` |

## 补丁范围

- gpui-base 的 Linux 动画偏好监听使用 ashpd 0.14.3 及 zbus 6，保留原有桌面门户的读取与订阅逻辑。
- gpui-kit-assets 仅保留 default-icons.txt 列出的 106 个默认 SVG。Windows 仍使用原生内嵌资源。Web 端只通过浏览器发出 GET 请求，关闭了不需要的原生 TLS 和其他可选功能。图标许可见 [LICENSE-LUCIDE](gpui-kit-assets/LICENSE-LUCIDE)。
- gpui-base、gpui-component 使用 `web_time::Instant` 和 `web_time::Duration`。颜色方法宏改用 `pastey::paste!`。表格文档中的示例邮箱改为普通文本，避免触发公开仓库的邮箱检查。
- gpui-pre 的 SVG 字体回退使用 `skrifa` 的 `FontRef::from_index` 和字符映射，保留字体集合索引，缺字时不接受字形 0。
- gpui-pre-windows 对 Windows 凭据读取结果统一判空并以作用域守卫释放，测试和库代码共用同一转换路径。
- gpui-pre 与 gpui-pre-windows 均去掉 `image/rayon`。该特性会使锁文件经可选的 `ravif → rav1e` 链保留 `paste`。保留原有图片格式，图片解码不再通过该特性请求并行执行。
- 更新上游时，重新核验包来源、许可证与本地补丁的差异。上游能直接满足要求后，删除对应补丁和目录，重新生成 Cargo.lock，运行依赖检查、界面及发布回归。
