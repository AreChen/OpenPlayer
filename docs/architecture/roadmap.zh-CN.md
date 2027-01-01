# OpenPlayer 4.x 路线图

[English](roadmap.md) · [当前架构图与构建](README.md) · [4.4.0 开发计划](roadmap-4.4.zh-CN.md) · [插件 SDK](../plugins/native-sdk.md) · [回归检查](regression-checks.md)

**已发布 [4.4.0](../releases/v4.4.0.md)。** 播放器、SDK 和插件独立版本化。[Rust SDK 3.11.0](../../crates/openplayer-plugin-sdk/Cargo.toml) 保留 API 2 和 API 3 插件兼容性。

## 4.x 已交付

| 版本 | 用户能感受到的变化 | 已知边界 |
| --- | --- | --- |
| [4.0.0](../releases/v4.0.0.md) | 默认隔离本地媒体处理 | 网络播放和插件自身另有权限边界 |
| [4.1.0](../releases/v4.1.0.md) | Windows 减少缓存驻留，Mac 和 Linux 上符合条件的本地播放可用 GPU 缩放和色彩转换 | 取决于硬件、驱动和安装包，保留软件回退 |
| [4.2.0](../releases/v4.2.0.md) | 播放顺序与结束行为可组合，插件和 AI 可按授权操作队列 | 无痕期间阻止外部队列读写 |
| [4.3.0](../releases/v4.3.0.md) | 连按方向键更快反馈，续播与启动提速，Mac 可直接采样共享画面，Linux 可复用画面布局 | 播放历史和媒体库使用不同的读取路径。媒体库重开仍会加载完整索引 |
| [4.4.0](../releases/v4.4.0.md) | 媒体库按页读取，快进调度三端共用，性能监视器在后台采样 | [实测记录](../../tools/benchmarks/4.4.0.md)列出测试范围与限制 |

## 4.4.0 验证与分发

[实测结果与限制](../../tools/benchmarks/4.4.0.md) · [插件接口预览](../plugins/sdk-3.11-plan.md) · [商店资料](../store/windows/README.md)

Windows 商店版通过 Microsoft Store 更新。GitHub 保留直接安装与更新渠道，Linux 提供 AppImage 和 .deb。

```mermaid
flowchart TD
    A["4.3.0 基线与回归样本"] --> B["快进决策迁入 core"]
    A --> J["区分安装来源和主程序更新渠道"]
    J --> K["Windows · Microsoft Store MSIX"]
    J --> L["Linux · AppImage / .deb"]
    K --> M["验证安装和同渠道更新"]
    L --> M
    A --> C["共享帧统计与监视器开销对照"]
    A --> D["SDK 权限、兼容与取消规则"]
    C --> E["macOS 帧交付优化与 Linux 对照"]
    C --> F["性能面板与授权只读快照"]
    D --> F
    D --> G["用字幕缩放和截图验证通用调用"]
    D --> H["插件索引与媒体库首屏"]
    B --> I["三端回归与旧插件复测"]
    E --> I
    F --> I
    G --> I
    H --> I
    M --> I
```

| 工作 | 验证结果应能回答的问题 |
| --- | --- |
| [分发计划](roadmap-4.4.zh-CN.md#6-分发计划) | Windows 商店版能否独立安装和更新？Linux 两种包能否在默认隔离下播放并按原包型升级？ |
| 播放核心 | 同一组输入能否在无窗口测试和三端播放器中得到一致的跳转目标？ |
| 插件操作 | 独立插件能否用自己的 ID 完成与官方插件相同的已授权操作？ |
| 通用索引 | 媒体库和另一种插件能否仅读取首屏所需的数据，各自安全重建索引？ |
| 性能监视器 | 打开面板、插件或 MCP 读取时，播放线程是否仍能按原节奏提交画面？ |
| 平台性能 | macOS 最容易在哪一步错过画面？Linux 是否也有可重复的等待？Windows 能否保持现有体验？ |

[分阶段开发与验收](roadmap-4.4.zh-CN.md) · [SDK 设计提案](../plugins/sdk-3.11-plan.md) · [测量计划](../../tools/benchmarks/4.4.0-plan.md)

## 架构约定

- 保留 Rust、GPUI Fast 原生界面和唯一播放内核 libmpv。共享播放决策、授权与测量口径，保留各平台适合的渲染和同步方式。
- 依照 [Cargo 工作区](../../Cargo.toml)和 [CI 依赖检查](../../.github/workflows/ci.yml)逐项迁移。每一步保持可构建。先验证行为，再移除旧路径。
- 官方和第三方插件共用公开接口。按需启用运行库和模型。旧包兼容、用户授权、无痕行为与沙盒回退都要单独验证。
- 优先保证音画同步、画质和输入响应。任何降级都应可诊断，不能为提速静默降低用户选择的分辨率或放宽权限。

## 性能参考

用 [4.3.0 实测记录](../../tools/benchmarks/4.3.0.md)选场景，按[同机测量方法](regression-checks.md#performance-comparisons)重新跑正式版与候选版。分别报告首帧、后续帧间隔、掉帧、内存和监视器自身开销。软件提交帧数不能证明屏幕实际显示了多少帧。数字用于比较，卡死、持续泄漏、权限越界或用户数据丢失按功能缺陷处理。

## 历史版本

[v4.3.0 标签中的旧版设计文档](https://github.com/AreChen/OpenPlayer/tree/v4.3.0/docs/architecture) · [历次版本说明](../releases/)
