# 同版本 GPUI 引擎补丁

## 来源与范围

源码归 [wenxb/beckon-kit](https://github.com/wenxb/beckon-kit) 独立仓库维护。
发布包为 crates.io `gpui-fast* = 0.1.24`，基于官方独立 `gpui 0.3.0`
（`zed-industries/gpui`，上游提交 `b0c463b`）。十一个 vendor crate 保留 Apache-2.0
许可证和原 package/version；只引入文本源码与清单，没有复制图片/字体资源。

这是实时毛玻璃与窗口根容器所需的同版本引擎扩展，不切换 Bezel fork，也不移植任何 Bezel 实现。
Bezel 仅参考公开材质行为文档；`beckon-kit` 的组件、状态和新增模糊模块独立设计。

| 本地 crate | 本次职责 |
| --- | --- |
| `gpui-fast` | 核心 standalone `gpui` 与 `fast/` 增量渲染；scene 原语/屏障/重放；Window API；test-support |
| `gpui-fast-platform` | 同版本平台入口，连接库内各平台后端 |
| `gpui-fast-linux` / `gpui-fast-apple` / `gpui-fast-macos` / `gpui-fast-windows` / `gpui-fast-web` / `gpui-fast-ios` | 平台后端实现与窗口/输入/显示能力 |
| `gpui-fast-wgpu` | WGPU 渲染器、backdrop/display-color 合成、离屏 headless 与快照捕获 |
| `gpui-fast-d3d11` | Windows Direct3D 11 渲染器 |
| `gpui-fast-macros` | 派生与元素宏 |

`gpui-fast-linux` 原有 Wayland 身份初始化修复是前序工作，升级时不得误删。
窗口扩展另补运行时最小尺寸、Wayland 状态变化通知与输入区域能力区分。

## 窗口裁剪与装配扩展

- `RoundedClip` / `Window::with_rounded_clip`：不改变布局的身份化分组裁剪；同时约束
  应用内命中测试。缓存 paint operations 与 deferred draws 保留原始作用域。
- WGPU 的 `backdrop/clip.rs` / `clip.wgsl` 在组开始保存背景，结束时只应用一次圆角覆盖；
  WGPU 已实现的文字、图片、路径、quad 与场景模糊共用此屏障，不分别累积边缘 alpha。
  模糊仍在未裁剪场景中采样 halo；外投影由 Root 在裁剪外绘制。WGPU 上游本身不绘制
  嵌入视频 surface，本补丁没有新增该后端。
- 仅存在圆角组时分配额外纹理，按尺寸 / 设备复用；嵌套最多 8 层，裁剪纹理总预算
  256 MiB，表面改变或窗口销毁时释放。原生窗框不启用整窗组裁剪。
- Metal / DirectX 暂不支持精确分组裁剪；平台能力保持 false，Kit 拒绝强制客户端路径。
- `App::try_open_window` 使用可失败的首次根实体构造；构造失败清理窗口身份和原生表面。
  原有 `App::open_window` 委托此入口，保持原签名。
- `Window::set_window_min_size` 接收含 client inset 的逻辑尺寸；X11 转设备像素，
  Wayland 转为不含 inset 的 xdg geometry 尺寸。Kit 仅在 Linux 客户端动态协调此能力。
- `Window::is_window_decoration_active` 在 Wayland 顶层窗口读取 `xdg_toplevel` 的
  `activated` 状态，供客户区阴影使用。状态变化通过窗口外观通知传递，键盘焦点单独处理。
- TestWindow 只记录移动、缩放、最小化、zoom、菜单、最小尺寸和 inset 请求，不伪造
  系统回复；测试显式注入 decoration / tiling / fullscreen / maximized 状态。
- `Window::set_native_caption_buttons_visible` 在 macOS 主线程隐藏原生窗控，保留原生
  外框、阴影与缩放；Windows 的透明标题栏和 Linux 客户端装饰不另显示系统按钮。
- test-support 为带稳定 id 的 div 记录完成帧布局与可访问性事实，缓存 paint replay
  同步重放记录；宿主测试不再依赖旧组件库的观测层。普通构建不保存这些测试记录。
- 宿主通过 kit 的 `gpui` 重导出和模块内同名别名使用宏；无需修改宏包或新增引擎身份。
- `PlatformWindow::capture_scene_rgba` / `Window::capture_rendered_rgba` 与 WGPU
  `wgpu_renderer/snapshot.rs` 提供按需单次离屏 RGBA8 回读，供 `window::capture_region_image`
  生成离散动作缩略图；不新增常驻纹理，也不在常规帧内执行。
- `PlatformWindow::set_pointer_lock` / `is_pointer_locked`、`Window::set_pointer_lock` 与
  `MouseRelativeMoveEvent` 提供窗口原地指针锁定与相对位移流：Wayland 使用
  `zwp_pointer_constraints_v1` + `zwp_relative_pointer_v1`，X11 使用
  `grab_pointer(confine_to = window)` + 中心锚点回弹，macOS 使用
  `CGAssociateMouseAndMouseCursorPosition(false)` + `NSEvent.deltaX/deltaY`，Windows 使用
  `ClipCursor` + 中心锚点回弹；失焦与窗口销毁时自动解锁。
- `BackdropBlur::mask_tile` 与 `Window::paint_backdrop_blur_masked` 支持以 sprite atlas 中
  已光栅化的任意形状 alpha 遮罩单次合成毛玻璃高斯模糊，供异形/扇形毛玻璃复用且避免二次模糊。
- 外投影 `Shadow` 图元新增 `element_bounds`（同步 WGPU / WebGL / D3D11 布局与平移、缩放、瓦片哈希），
  WGPU 片元按元素本体而非偏移/spread 后的 `shape_bounds` 裁掉投影内部，修复半透明元素外投影在
  元素边缘出现亮缝与底部亮带的问题。
- `Path::translated`：新上游将 `Path` 改为非泛型并以私有曲线存储；补充逻辑像素平移构造入口，
  供宿主的缓存路径重放复用时不必重建路径。
- `gpui-fast-linux` 的 Wayland `wl_pointer` 轴事件由上游 `fast::wayland_wheel` 在
  `wl_pointer::Event::Frame` 内统一解析；升级后保留该路径，并保留指针锁定、颜色 LUT / ICC
  profile 与窗口记录能力。
- `Window::with_element_opacity` 由 `pub(crate)` 放开为 `pub`，供材质与自定义绘制元素复用 GPU
  级元素透明度乘算（`PolychromeSprite` 等图元无需 CPU 重算纹理）。
- `gpui-fast-wgpu` 的默认字体渲染参数在非线性 `Bgra8Unorm` 表面上启用光学 Gamma（`1.8`）与
  对比度增强（`0.5`，仍可由 `ZED_FONTS_*` 环境变量覆盖），消除深底细笔画发虚与浅底边缘发脏；
  `gpui-fast` 的 `Window::should_use_subpixel_rendering` 在 `PlatformDefault` 下保持透明窗禁用
  子像素渲染，但当宿主显式设置 `TextRenderingMode::Subpixel` 且 GPU 支持 dual-source blending
  时放行（适用于仅客户端外框圆角/阴影透明、内部画布全不透明的 Linux 窗口）。

尚未经过真实 macOS / Windows 设备验收；补丁不把默认 Server decoration 当成系统
圆角半径证据，不承诺任意原生阴影参数。

## 透明描边的抗锯齿合成

WGPU / Metal / DirectX 描边内缘先将覆盖率乘到描边 alpha，再做 source-over。
不能在直通 RGB 与透明黑之间直接插值后再乘 alpha，否则空心描边会在圆角内侧出现黑缝。
两层 alpha 都为零时返回透明黑，避免 `0 / 0`。Linux 通过 WGPU 离屏像素测试验证
四角透明外部、灰白内缘和不透明内容；Metal / DirectX 同步公式，尚未在原生设备验证。

## 控件弹簧时钟

`SpringAnimationElement` 使用 `cx.background_executor().now()` 与 GPUI 调度器共用时钟。
运行时仍是平台单调时钟；test-support 的 `advance_clock` 可以确定性驱动弹簧，
无需 sleep，也不会把真实时间误差当作控件运动。弹簧积分、速度连续性和减少动态效果
逻辑仍使用 GPUI 原有实现。当前 Kit 控件已改用有限 ease-out，共用调度器时钟与原生
动画帧请求，不依赖这段弹簧实现；该补丁保留为引擎能力，不修改其他调用方。


## 增量渲染、布局复用与瓦片层（`gpui-fast` 0.1.24）

在 `gpui-fast 0.1.24`（官方独立 `gpui 0.3.0`，上游提交 `b0c463b`）基线上合入 `longbridge/gpui-fast` 的 `fast/` 增量渲染与布局管线，并与上述毛玻璃、分组圆角裁剪与 `test-support` 观测层打通：

- **视图保留与局部拼接（Retained Subtrees & Splicing，`gpui-fast/src/fast/retained.rs`、`splice.rs`、`dependencies.rs`）**：自动追踪每个 `Entity<V: Render>` 读取的实体、全局状态、滚动/列表版本及悬停状态；未变更子树直接复用上一帧布局、hitbox、dispatch 节点、绘制原语与 `test-support` `element_snapshots`；父视图仅因嵌套子视图更新而变脏时，仅重绘变脏子视图并拼接前后区间。
- **Taffy 节点跨帧保留与文本测量 Carry/Replay（`gpui-fast/src/fast/layout.rs`、`text.rs`）**：跨帧保留 Taffy 树节点与缓存，仅在样式指纹、子节点列表或测量结果实际变化时写回；文本未变或尺寸约束结果不变时不触发祖先重新布局。
- **滚动瓦片层（Scroll Layers，`gpui-fast/src/fast/layers/`、`gpui-fast-wgpu/src/fast/layers/`）**：满足不透明纯色底的滚动容器在连续滚动时将内容栅格化为 GPU 瓦片并在偏移变化时直接合成；含 `BackdropBlur` 或 `StartRoundedClip` / `EndRoundedClip` 屏障的子树自动回退至 `Bypass` 直接渲染，保证毛玻璃实时采样当前帧背景。
- **容器级滚动悬停冻结（`gpui-fast/src/fast/layers/hover_freeze.rs`、`elements/div.rs`、`elements/list.rs`）**：仅当滚动容器经边界 clamp 后实际产生偏移变化（含 `ScrollHandle` 平滑滚动帧）时，冻结**该容器子 hitbox 区间**内的 hover 与 tooltip 直至指针真实移动，并回收滚出虚拟视口的 `on_hover` 监听；容器外元素、祖先控件与 `deferred` 浮层零闪烁。
- **WGPU 帧图与分组光栅化（`gpui-fast-wgpu/src/fast/frame.rs`）**：按 planned scene graph 批量上传实例与瓦片，在 `draw_scene` / `record` 内原生接入 `PrimitiveBatch::RoundedClips`、`PrimitiveBatch::BackdropBlurs`、display color 1D LUT 与 `backdrop.present`；`wgpu_renderer/snapshot.rs` 保留单次离屏 RGBA 捕获。
## 维护边界

- 普通根 package 的 `Cargo.toml` 与十一个 vendor 包的相对 path 依赖是接线点；库内和消费者均无 `[patch.crates-io]`，不修改 Cargo registry 缓存。
- `scene/`、`window/backdrop.rs`、`window/rounded_clip.rs`、`window/inherited_scope.rs`、`app/test_context/backdrop.rs`、WGPU 的 `backdrop/`、`display_color/` 以及 `wgpu_renderer/snapshot.rs` 为拆分后的聚焦模块，均不超过 600 行。
- 上游遗留大文件仍保持上游主体；不为行数口号重构无关平台代码。
- 普通场景不建模糊 pipeline/纹理，仍走直接渲染。模糊资源只在需要时创建并复用。
- 基本 GPU 测试不依赖资产。因为没有 vendored 图片/字体，完整上游 examples/test
  不能默认视为可运行；验收使用 kit 的真实 GPUI test-support / headless integration。

## 升级清单

1. GPUI / 平台包同时升级，对照发布包文本差异；保留原许可证，不换成组件库 fork。
2. 检查所有 PrimitiveBatch 消费者的完整 match，以及每个平台的能力声明。
3. 重跑场景屏障/重放测试，尤其父 batching layer 内的 halo 邻居和嵌套 order。
4. 重跑真实 GPU：当前帧更新、线性滤波、透明 alpha、圆角/裁剪、小数 DPI、大 sigma、resize。
5. 重跑缓存 glass + 真实字体/控件、gallery 输入及既有业务消费方编译。
6. 验证资源上限脚本、边界检查、格式和 Clippy；不能把测试跳过当成通过。

```sh
just test
```

平台能力缺失仍实心降级。尚无真实 Metal/DirectX/Web 模糊或帧耗时基准，不能据此宣称
已经在架构/性能上全面超过其他库。
