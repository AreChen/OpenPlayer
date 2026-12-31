# macOS 本地媒体隔离（4.0.0）

[架构](README.md) · [回归检查](regression-checks.md) · [Windows](windows-isolation.zh-CN.md)

## 边界

沙盒工作进程在接收任何媒体之前，先[初始化系统 libcurl](https://curl.se/libcurl/c/curl_global_init.html)，随后立即应用 Seatbelt 策略。mpv 0.42 处理本地文件时也可能初始化 libcurl。如果系统 LibreSSL 首次读取系统配置时已被拒绝，工作进程会退出。这一步只调整初始化顺序，不给解码器新增文件或网络权限。初始化或加载策略失败时，主程序不交付媒体。

这是本地媒体子进程策略，不是给整个应用开启 Apple App Sandbox。GPUI、文件选择、授权、设置、插件权限和输出发布仍由宿主负责，不改变插件 API。启动同一可执行文件的工作进程入口，先清除继承的环境并设置私有工作目录，再在子进程内加载 [Seatbelt 策略](../../crates/openplayer-isolation/src/macos.rs)。收到角色和模式的双向确认前不交付媒体。启动失败提示错误；没有自动切换为宿主直接解码或完全访问的路径。

- 复用宿主的类型化控制协议、超时监控和 mpv 适配层。独立 Unix 数据报通道通过 SCM_RIGHTS 传递只读普通文件及通知套接字，用编号配对。libmpv 经 `oplocal` 和 `pread` 读取。授权的外置字幕也通过此路径交付。预览进程可复用，不承诺每个文件有独立进程。
- 预览角色负责本地媒体信息、缩略图和进度条；播放角色负责主窗口和插件本地视频视图。Apple Silicon 本地播放采用私有 IOSurface。GPUI 的 Metal 队列可直接采样 BGRA 画面，按窗口的物理像素尺寸申请空间，支持横竖 4K 输出。插件视频视图和软件回退仍按宿主指定的尺寸传回像素。播放进程写截图、录像，导出进程处理内置转码和字幕服务所需的分段 PCM。
- 播放和导出进程对各自的 0700 临时目录有文件数据读写权限，无新建、删除、改名权限。宿主预建文件并从持有的描述符回收结果。权限覆盖该目录内同时存在的文件，并非逐文件撤销。异常断电可能遗留临时文件。预览无输出目录。
- [外部 FFmpeg](../../apps/desktop/native/src/player/capture/encoder/macos.rs) 不支持私有媒体协议，本地任务单独用 sandbox-exec 限制到规范化的输入、可选字幕和已创建的输出路径。faststart 需要回读输出。另允许工具本身、系统动态加载规则和两个 Homebrew Cellar 根目录。缺少工具或策略不可用时报错，不改用无策略执行。
- “设置 → 播放 → 媒体安全”默认沙盒。只有原生确认框明确允许才保存完全访问并触发重启，繁忙时推迟；取消或仅确认首次提示不授权。新进程用独立的 macOS 偏好恢复，运行中不修改策略。完全访问使用当前账户权限，传入的文件描述符仍是只读。

系统库、系统字体、随机设备等有读取例外；文件元数据、sysctl 读取、Mach 服务查找、IOKit 打开和 POSIX 共享内存有较宽的授权。没有授予直接网络访问。不能由回环 TCP 实测推断所有协议、系统服务代理、继承资源或网络挂载均被隔绝。宿主、网络播放、认证中继、第三方服务、插件自身、AI 推理、更新器不是此沙盒的范围。也不保证恶意文件安全。

本实现依赖已弃用的 sandbox_init、sandbox-exec 和系统私有配置（包括 dyld-support.sb），不新增签名权限。系统升级后需复测。若要采用签名的独立 App Sandbox/XPC helper，需要另行协调签名身份、entitlements、文件授权与完全访问模式。

## 4.3.0 的画面传递

[宿主](../../apps/desktop/native/src/player/isolation/software/apple.rs)控制六个私有槽位，只允许界面同时持有三个。渲染线程完成写入后，宿主用 CVPixelBuffer 标记实际图像区域。界面通过[固定版本的 GPUI Apple 补丁](../../vendor/gpui-fast-apple/OPENPLAYER.md)采样 BGRA，保留原有 420f 分支。应用和 GPU 都用完图像后才归还槽位，避免新帧覆盖仍在显示的帧。

启动时只创建 256×128 的探测池。按窗口大小和缩放系数计算实际输出，每边至多 4096 像素，先按 128 像素对齐，必要时改用 64 像素。单槽 BGRA 像素预算为 36 MiB。横竖 3840×2160 和 3456×2234 均可容纳。拖动时合并连续尺寸变化，稳定 140 毫秒后可重试。目标面积降至当前容量的一半或更小时才缩池。

换池时，宿主重新核对工作进程 PID，CGL 线程在成功绑定后丢弃旧帧，旧槽仍在使用时限制下一次换池。暂停时也能在调整结束后唤醒重绘。槽位紧张或不能创建像素缓冲时才按需分配 Metal 读回资源。输出超出容量或换池失败时，工作进程仍按原输出尺寸传回像素。诊断时可设 `OPENPLAYER_MACOS_VIDEO=readback` 或 `software`，两者都不改变权限。详见[实机对比](../../tools/benchmarks/4.3.0.md)与[可选 Finder 缩略图](desktop-thumbnails.md#finder)。

## 复现和实测

Apple M3 Ultra，macOS 27.3.1 (26C91)，Rust 1.101，Homebrew mpv 0.41。仅用仓库夹具和生成素材，以下命令在仓库根执行：

```sh
cargo test --locked -p openplayer-isolation sandbox_workers -- --nocapture
cargo test --locked -p openplayer-isolation full_access_workers -- --ignored --nocapture
cargo test --locked -p openplayer-desktop --lib local_tool_reads
dir=$(mktemp -d)
ffmpeg -f lavfi -i testsrc2=size=1920x1080:rate=30 -f lavfi -i anullsrc=r=48000:cl=stereo -t 35 -c:v libx264 -pix_fmt yuv420p -c:a aac "$dir/chart.mp4"
OPENPLAYER_CLIP_SOURCE="$dir/chart.mp4" cargo test --locked -p openplayer-desktop --lib -- --ignored isolated_av_playback rotated_movies --nocapture
```

在 Apple Silicon 上单独运行下面的 GPU 测试。最后一项只测离屏交付，按每个尺寸预热 1 秒、采样 3 秒。验证 Retina 实际显示时，还需记录显示器缩放、窗口物理尺寸和可见帧间隔。

```sh
dir=$(mktemp -d)
ffmpeg -f lavfi -i testsrc2=size=3840x2160:rate=60 -f lavfi -i anullsrc=r=48000:cl=stereo -t 36 -c:v libx264 -preset ultrafast -pix_fmt yuv420p -c:a aac "$dir/gpu.mp4"
printf '1\n00:00:00,000 --> 00:00:35,000\nOpenPlayer GPU\n\n' > "$dir/gpu.srt"
OPENPLAYER_CLIP_SOURCE="$dir/gpu.mp4" cargo test --locked -p openplayer-desktop --lib -- --include-ignored --test-threads=1 --nocapture apple_gpu_capture apple_direct_capture apple_surface_leases rejected_gpu_offer apple_resize_recovery retina_transport_probe
```

| 实测操作（三种内置角色分别执行） | 沙盒 | 完全访问（单独的测试进程） |
|---|---|---|
| 读传入文件 / 写同一描述符 | 允许 / 拒绝 | 允许 / 拒绝 |
| 按路径重开素材、读取与写入相邻文件、在相邻位置新建 | 拒绝 | 允许 |
| 连接宿主 127.0.0.1 临时 TCP 监听端口 | 拒绝 | 允许 |
| 写预建输出 | 播放、导出允许，预览不分配 | 同左 |

外部工具用 cat 和 tee 验证允许读源与字幕、写预建输出，拒绝读取相邻文件、覆盖源或字幕及新建文件。未单独测外部工具联网。初始最小策略下 sandbox-exec 启动 /bin/cat 在 dyld CacheFinder 处 SIGABRT，导入 dyld-support.sb 后通过。

- 实机：AVFoundation 音频输出、VideoToolbox-copy、时钟推进与取帧；未人工听辨。进度条预览、快速两次 Enter 和拖角缩放恢复窗口；用 `open -a .../OpenPlayer.app .../portrait.mov` 走 Launch Services，已有 1280×720 窗口切到 405×720，非手点 Finder。临时配置下先取消、再确认完全访问，进程重启后恢复暂停位置。ARM64 ad-hoc DMG 通过挂载、签名、依赖和安装后视频及音频启动、退出、重开与历史检查。
- 自动化：本地循环、外置字幕切换、旋转 MOV、插件软件视频视图、媒体探测、预览、截图格式、录像、分段 PCM 和超时退出。插件测试不代表市场中所有第三方插件。
- 外部导出需匹配 FFmpeg 能力。生成本地片段及 TS，设置 OPENPLAYER_CLIP_SOURCE、OPENPLAYER_LIVE_TS，运行 `cargo test --locked -p openplayer-desktop --lib -- --ignored real_video_export real_clip_export export_between_frames`。7.1 通过 H.264/HEVC/AV1/GIF/WebP 和选轨烧录，但帧间起点用例得到 1.958333 而非 2 秒，暂停恢复计时也不满足断言。8.1.1 通过后两项、片段、认证定位与直播缓存，本机该构建缺少 libass 和 WebP。不能将两套结果算作单一发行环境全部通过。
- 并发运行 `cargo test --locked -p openplayer-desktop --lib` 曾间歇报 Audio decoding timed out，独立运行 speech_reads_selected_interval_from_authenticated_relay 正常。三秒 WAV 已读完 96044 字节，定位后解复用与播放线程均等待、编码 0 字节。仅 macOS 中继音频改为同步解复用，保持 15 秒期限及内容断言。另见过废弃临时文件测试在并发启动进程时仍持锁，夹具显式解锁后再检查清理。
- 从 4.0 起，macOS 的构建、CI 和发布仅面向 Apple Silicon。已在 M3 Ultra 上测试本地签名的安装包和 1× 显示器。Retina、Developer ID 签名与公证、Gatekeeper、网络卷、长时播放和多显示器仍需验证。

## 同机基线

Apple M3 Ultra，1920×1080 1× 屏幕，release 开发构建，每轮使用独立临时配置、同一 1080p30 H.264/静音 AAC 合成片、1280×720 窗口和 VideoToolbox-copy。启动对照轮换三版各五次，统计中位数。用 ScreenCaptureKit 限定测试进程的窗口，记录首次列出窗口，以及 160×90 采样图中线首次检测到彩条的时间。包含抓屏开销，不是解码时间。另各播放一次，约 2 秒后开启性能面板，每秒用 ps 合计宿主及直接子进程，12 次均值，100% 为一颗核，RSS 可能重复统计共享页。约 16 秒读取累计掉帧。

| 版本 | 首窗 ms | 可见画面 ms | CPU | RSS MiB | 掉帧 |
|---|---:|---:|---:|---:|---:|
| 3.10.5 | 301 | 500 | 36.0% | 235.7 | 0 |
| 4.0.0 沙盒 c8f120f | 291 | 825 | 39.7% | 294.0 | 1 |
| 4.0.0 沙盒独立渲染 | 265 | 586 | 39.0% | 288.9 | 0 |

复现：用上述文件启动新进程，对照工作进程的 mpv 详细日志及控制请求耗时。热启动样本中工作进程启动约 43 ms，Seatbelt 约 5 ms，mpv 初始化约 90 ms，与窗口准备重叠；加载后 VideoToolbox 初始化约 125 ms，音频设备探测约 105 ms。原来查询 current-tracks/video/demux-rotation 占用控制通道约 208 ms，mpv 等待同一通道的渲染请求，约 205 ms 后报告 “mpv_render_context_render() not being called or stuck.” 并丢帧。改为子进程独立处理渲染回调，仅保留最新尺寸匹配的一帧，控制通道只取结果。诊断样本中首次渲染等待降至约 10 ms。回归测试 `cargo test --locked -p openplayer-desktop --lib macos_paused_frame` 在暂停后暂不取帧，检查零丢帧、变尺寸重绘、跳转与进程中断。

数据不作为 CI 或发布门槛。首帧、CPU 和内存仍有额外开销。未验证 Retina 2×；短时零掉帧不代表长时播放或所有设备。
