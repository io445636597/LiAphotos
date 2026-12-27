# LiAphotos

Windows 本地图库，使用 Rust、GPUI 和 SQLite 构建。支持瀑布流浏览、按作者筛选、按尺寸排序，以及从 Pixiv 获取作品。

![LiAphotos 的本地图库和分级筛选栏](docs/screenshots/photos.png)

截图来自实际运行的客户端。示例图库使用 Windows 自带壁纸，账号区域和连接状态已遮挡。

## 构建与运行

安装稳定版 Rust 和 Windows C/C++ 编译工具。首次克隆后，在 PowerShell 中运行以下命令。已有本地 Cargo 配置时请保留原文件，合并示例中的着色器目录设置。

```powershell
if (!(Test-Path .cargo/config.toml)) { Copy-Item .cargo/config.example.toml .cargo/config.toml }
cargo build --release --locked
.\target\release\LiAphotos.exe
```

## 图库与账号

- 在应用中选择可写的图库目录，或在启动前设置 `PHOTOHUB_LIBRARY`。图库索引保存在该目录下的 `.photohub` 中。
- Pixiv 登录需要在编译前提供 `PIXIV_CLIENT_ID` 和 `PIXIV_CLIENT_SECRET`。可通过环境变量或本机 `.cargo/config.toml` 的 `[env]` 节设置。未配置时仍可浏览本地图库。
- 编译时提供的凭据会嵌入可执行文件，请勿分发含有私人凭据的构建产物。
