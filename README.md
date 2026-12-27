# LiAphotos

Windows 桌面图库与 Pixiv 阅读器。选择一个图片文件夹，就能在瀑布流里浏览子目录中的图片，按作者、文件大小或标签整理作品。只使用本地图库时无需登录。

**[下载 Windows x64 便携版](https://github.com/io445636597/LiAphotos/releases/latest)** · [第一次打开图库](#第一次打开图库) · [Pixiv 阅读器](#pixiv-阅读器) · [反馈问题](https://github.com/io445636597/LiAphotos/issues)

![LiAphotos 本地图库，顶部可以切换分级、按文件大小与作者排序](docs/screenshots/photos.png)

*实际运行截图。示例图库使用 Windows 自带壁纸，账号和连接状态已遮挡。下载包不含示例图库或账号凭据。*

## 第一次打开图库

1. 从发行页下载 Windows x64 ZIP，完整解压后运行 `LiAphotos.exe`。
2. 选择一个可写的图片文件夹。首次连接会扫描子目录，在图库根目录创建 `.photohub` 索引。首次扫描不会移动原图。
3. 选择顶部的分级标签，点击图片查看大图、作者、尺寸和文件大小。用「编辑标签」给图片增加分类。
4. 在资源管理器中增删图片后，点击「同步」重新扫描磁盘。「刷新」用于重新读取当前视图。

**扫描完成却没看到图片？** 默认视图是 G。没有分级元数据的普通图片默认被归入 R-13，请切换到该标签查看。分级是图库中的分类标记，不能自动判断图片内容。

## 日常整理

| 功能 | 用法 |
| --- | --- |
| 浏览和排序 | 瀑布流保留不同图片的长宽比。点击「大小」或「作者」切换排序方向。 |
| 标签和分级 | 在详情里添加或移除标签，把图片归入 G、R-13 或 R-18。部分元数据编辑会写回图片，请先备份重要原件。 |
| 复制图片 | 通过剪贴板把图片粘贴到其他应用。大图的剪贴板位图可能会缩小，保留原始分辨率请使用原文件。 |
| 目录扫描 | 支持 JPG、JPEG、PNG、GIF 和 WebP。以点开头的目录会跳过，不跟随目录链接。 |

> **删除操作会尝试直接删除磁盘上的原图和缓存。** 仅想调整显示范围时请使用分级或标签。

## Pixiv 阅读器

阅读器可以浏览推荐、排行、关注和指定画师的作品。推荐页可按最低收藏数和收藏率筛选，支持把作品导入本地图库。关注和收藏取决于账号权限，应用中的收藏操作为公开收藏。

发行版不内置 Pixiv 客户端凭据。要使用联网功能，请在启动应用前为自己的进程提供有效的 `PIXIV_CLIENT_ID` 和 `PIXIV_CLIENT_SECRET`，两项需同时设置。打开 Pixiv 页面并按界面提示完成授权。没有凭据时可以继续使用本地图库。

- 登录后，刷新令牌会保存到当前 Windows 用户的 `PIXIV_REFRESH_TOKEN` 环境变量。不要分享授权回调地址、令牌或带有这些内容的日志。
- 可选的自动捕获功能会临时调整 `pixiv://` 协议关联。也可以手动粘贴回调地址。
- 联网功能依赖第三方服务的可用性和访问限制。请遵守平台规则和作品授权范围。

## 图库迁移与备份

| 位置 | 内容 |
| --- | --- |
| `.photohub/photomanager.db` | SQLite 索引、标签及图片记录 |
| `.photohub/derivatives/` | 按需生成的缩略图和预览缓存 |
| `%APPDATA%\PhotoHub` | 本机设置 |
| `PHOTOHUB_LIBRARY` | 优先使用的图库根目录 |

迁移时先退出应用，把整个图库连同隐藏目录 `.photohub` 一起复制，再选择新目录。如果仍然打开旧库，检查 `PHOTOHUB_LIBRARY` 指向的位置。便携包无需安装，但设置和索引会保存在上述位置。

## 从源码构建

`photohub-app` 使用 GPUI 构建桌面界面，`photohub-core` 负责 SQLite 索引、扫描、图片派生与联网服务。安装稳定版 Rust 和 Windows C/C++ 编译工具，使用 GNU 工具链时请确保 MinGW-w64 可用。已有 Cargo 配置时请合并示例中的着色器路径。

```powershell
if (!(Test-Path .cargo/config.toml)) { Copy-Item .cargo/config.example.toml .cargo/config.toml }
cargo test --locked -p photohub-core
cargo build --release --locked
.\target\release\LiAphotos.exe
```

构建时也支持从环境读取客户端凭据作为回退值。发布前请确保构建环境和本机 Cargo 配置均未提供这两项值，以免写入二进制文件。
