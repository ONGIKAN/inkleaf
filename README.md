# InkLeaf 0.6 — Inkscape 思路的 Rust 矢量绘图器（安卓触屏/触控笔版）

> 仓库：<https://github.com/ONGIKAN/inkleaf> ｜ 许可：MITNC-1.0 ｜ 平台：Android arm64，优先适配 Xiaomi Pad 9 Pro Max
>
> ```bash
> git clone https://github.com/ONGIKAN/inkleaf.git
> ```

第六个测试版：补上画矢量图最缺的两件事——**贝塞尔曲线/钢笔（A11）**和**画布平移抓手（B9）**。仍优先针对 Xiaomi Pad 9 Pro Max（13.3" / 3408×2272 / 3:2 / 144Hz）。核心（文档模型、几何、撤销、SVG 读写、工具状态机）全部是 Rust，UI 用 Tauri 2 承载，
安卓端以 WebView 渲染画布（方案里的"阶段 A"），为后续换成 Skia 原生直绘（阶段 B）保留了边界。

---

## 1. 现在能做什么

| 能力 | 状态 | 说明 |
|---|---|---|
| 手绘（压感变宽） | ✅ | 采样 → 平滑 → 简化 → 变宽轮廓，抬笔成一条闭合路径对象 |
| 压感曲线 | ✅ | `w = base × (0.32 + 0.68 × p^1.8)`，压感来自 `PointerEvent.pressure` |
| 平滑与去抖 | ✅ | EMA(α=0.55) + Douglas–Peucker(ε=0.45)，末点回正避免拖尾 |
| 矩形 / 椭圆 | ✅ | 拖拽实时预览，松手落对象 |
| 选择 / 移动 | ✅ | 命中框 6px 宽容，拖动走"先改后提交"的 Replace 命令 |
| 贝塞尔曲线 / 钢笔 | ✅ 0.6 新增 | 点按落锚点、按下拖动拉出对称控制点（平滑锚点）；点回首锚点闭合、双击或回车结束开放路径、Esc 放弃；绘制中实时显示锚点与预览段 |
| 画布平移 | ✅ 0.6 新增 | 抓手工具（工具条 ✥）、按住空格临时抓手、鼠标中键；双指平移与滚轮缩放照旧，抓手不动文档 |
| 多选 / 框选 | ✅ 0.5 新增 | 空白处拖出虚线框，边拖边高亮命中对象；Shift/Ctrl 点选加减、面板「加选」开关、全选（Ctrl+A）；整批拖动与批量删除都只占一条撤销 |
| 描边样式 | ✅ 0.5 新增 | 实线/虚线/点线/点划线四档；端点（平/圆/方）、拐角（尖/圆/斜）三态；SVG 写 `stroke-dasharray` / `stroke-linecap` / `stroke-linejoin` 并可回读 |
| 描边转路径 | ✅ 0.5 新增 | 把描边轮廓烘成填充路径（原对象被替换、可一次撤销），给布尔运算打地基 |
| 节点编辑 | ✅ | 选中路径后显出锚点，拖动锚点连带入控制点，保持切线 |
| 橡皮 | ✅ | 圆形涂抹删除，多对象删除合并成一条 Batch 命令 |
| 撤销 / 重做 | ✅ | 增量命令栈（Insert / Delete / Replace / Batch），上限 200 步 |
| 平移 / 缩放 | ✅ | 双指缩放+平移（以双指中心为锚点）、滚轮缩放、桌面单指拖动 |
| 手掌误触 | ✅ | 笔落下后 1.2 秒内，手指只当导航，不落笔 |
| SVG 导出 | ✅ | 保真写 transform / fill / stroke / opacity，含私有结构可回读 |
| SVG 打开 | ✅ 基础 | 支持 path / rect / circle / ellipse / line / g / transform / 基础样式 |
| PNG 导出 | ✅ | 画布位图导出 |
| 颜色 / 粗细 | ✅ | 7 色预设 + 1–24 粗细滑杆 |
| 图层 | ✅ 0.2 新增 | 底部图层面板：新建 / 切换当前层 / 显隐（眼睛）/ 删除整层，全部可撤销 |
| 对象层级 | ✅ 0.2 新增 | 上移一层 / 下移一层，改动走 ShapeMove 命令 |
| 视口裁剪 | ✅ 0.2 新增 | 显示列表按包围盒裁掉视口外对象，大文档不再全量传 JSON |
| 适配画面 | ✅ 0.2 新增 | ⛶ 一键缩放到内容充满画布 |
| 渐变填充 | ✅ 0.3 新增 | 线性 / 径向，走对象包围盒归一化坐标；可反向；导出 `linearGradient`/`radialGradient` |
| 变换手柄 | ✅ 0.3 新增 | 8 个缩放手柄 + 旋转柄；一次拖动只产生一条撤销记录（`push_committed`） |
| 对象再制 | ✅ 0.3 新增 | 偏移 16px 复制，Ctrl+D 或面板按钮 |
| 平板布局 | ✅ 0.4 新增 | ≥1024 CSS px 切换为左侧竖向工具条 + 右侧常驻属性面板 + 内嵌画布，横竖屏自动重排 |
| 手写笔优先 | ✅ 0.4 新增 | 首次检测到手写笔后，手指自动降级为「只导航」，可手动开回 |
| 布尔 / 文字 | ❌ | 尚未实现（下一步） |

---

## 2. 代码结构

```
inkleaf/
├── Cargo.toml                 # workspace（src-tauri 已 exclude）
├── crates/
│   ├── ink-geom/              # 采样平滑、变宽轮廓、Douglas–Peucker、path→d
│   ├── ink-core/              # 单一对象图、样式、视口、显示列表、命中
│   ├── ink-cmd/               # 命令 + 增量撤销栈（含 Batch）
│   ├── ink-io/                # SVG 读写（自写 path d 解析器 + transform 解析）
│   └── ink-wasm/              # 引擎（工具状态机）+ wasm 绑定
├── web/                       # 前端：画布、工具栏、指针/手势、wasm 加载
│   └── pkg/                   # wasm-bindgen 产物（构建生成）
└── src-tauri/                 # Tauri 2 壳（含 gen/android Gradle 工程）
```

关键设计（与方案文档一致）：

- **不做双树镜像**：只有一个对象图，SVG 只在导入导出时派生。Inkscape 的 XML 树 + SPObject 树同步问题在这里不存在。
- **撤销记增量**：拖动期间直接改对象、`pointer_up` 才落一条 `Replace`，长会话不会 OOM。
- **渲染指令中立**：`DisplayItem` 只描述"画什么"，前端用 `Path2D` 消费；换成 Skia 时这一个结构不用动。

---

## 3. 怎么跑

### 前端（浏览器，最快验证）

```bash
cd inkleaf
cargo build -p ink-wasm --target wasm32-unknown-unknown --release
wasm-bindgen --target web --out-dir web/pkg --no-typescript \
  target/wasm32-unknown-unknown/release/ink_wasm.wasm
python3 -m http.server 8811 --directory web
# 打开 http://127.0.0.1:8811/?demo=1 看演示，?selftest=1 跑自检
```

### 安卓 APK

```bash
export JAVA_HOME=/usr/lib/jvm/java-17-openjdk-amd64
export ANDROID_HOME=$HOME/android-sdk
export NDK_HOME=$ANDROID_HOME/ndk/28.1.13356709
cd inkleaf
npx tauri android build --apk --target aarch64     # release
npx tauri android build --apk --debug --target aarch64
```

产物：`src-tauri/gen/android/app/build/outputs/apk/universal/{release,debug}/*.apk`

---

## 4. 已验证到什么程度

**Rust 侧：49 个单元测试全绿**（`cargo test --workspace`）

- ink-geom 5：平滑端点保持、压感宽度单调、轮廓闭合、共线简化、path 字符串
- ink-core 6：颜色解析、命中、变换后包围盒、视口往返、路径布局、椭圆包围盒不膨胀
- ink-cmd 6：插入/撤销/重做、替换回滚、删除按索引复位、批量合并
- ink-io 9：path 解析、相对坐标与曲线、transform 矩阵、保存回读、`fill="none"`、渐变往返、虚线/端点往返
- ink-wasm 23：钢笔落笔成三次贝塞尔并可闭合、抓手平移不改文档/缩放、手绘成型、撤销重做、拖拽造矩形、选择移动、橡皮批量撤销、SVG 往返、缩放锚点、渐变、变换一次撤销、框选多选、Shift 加减选、批量删除、全选与批量再制、虚线/描边转路径

**页面侧：44 项自检全 PASS**（无头 Chromium，`?selftest=1`，在 1704×1136 与 500×913 两个视口分别跑）

```
PASS 框选时输出框选矩形 :: [-30,-30,220,100]
PASS 框选命中多个 :: 2 个
PASS 多选整体拖动 :: 0,120 → 20,140
PASS 整批拖动一次撤销 :: 0,120
PASS 全选 :: 2
PASS 批量删除 :: 0
PASS 批量删除一次撤销 :: 2
PASS 描边可开启 / 端点拐角默认圆
PASS 虚线写入显示列表 :: [10,6]
PASS 虚线写入 SVG :: stroke-dasharray="10,6"
PASS 虚线可回读
PASS 描边转路径 :: conv=1 stroke=no fill=yes
PASS 转路径可一次撤销
PASS 钢笔锚点可见 :: 3 个
PASS 钢笔落笔成路径 / 开放曲线有描边 / 曲线是三次贝塞尔
PASS 抓手平移画布 :: 0 → 60
PASS 抓手不改文档 / 抓手不改缩放
```

**打包侧**：APK 内已确认嵌入 `index.html`、`app.js`、`pkg/ink_wasm_bg.wasm`，
包名 `com.inkleaf.app`，minSdk 26 / targetSdk 37，arm64-v8a。

---

## 5. 交付物与安装

| 文件 | 说明 |
|---|---|
| `InkLeaf-0.1-arm64.apk` | 已签名，可直接侧载。11 MB |
| `inkleaf-界面预览.png` | 首次打开的演示画面 |

```
包名      com.inkleaf.app
版本      0.1.0 (versionCode 1000)
ABI       arm64-v8a
minSdk    26（Android 8.0）
targetSdk 37
签名      CN=InkLeaf，自签名（不能上架，只能侧载）
SHA-256   9b3d6cb1d2299bb289b779f1b9bf6d9db9fb1eba2bb930948987043c9d8cf243
```

安装：手机传过去点开安装，允许"从未知来源安装"。首次打开会看到一条带压感的示范曲线、
一个矩形和一个椭圆，直接就能上手画。

试这几件事最能验证体验：

1. 用笔在手绘模式画一条线，看粗细是否随手压力度变化；
2. 双指捏合缩放、双指拖动平移；
3. 切到"节点"，点选那条手绘线，拖一个锚点；
4. 切到"橡皮"抹一下，再点左上角撤销；
5. 右上角 ⤓ 导出 SVG（存到应用私有目录），或"导出 PNG"。

## 平板适配（Xiaomi Pad 9 Pro Max）

实测参数（来自官方参数页）：13.3 英寸 LCD、3408×2272、3:2、308 PPI、最高 144Hz、16384 级压感、支持磁吸笔与悬停。
按 density 2.0 折算，横屏 CSS 视口约 1704×1136 —— 已经超过很多笔记本，所以不能沿用手机竖版布局。

已做的适配：

| 项 | 做法 |
|---|---|
| 版面 | `@media (min-width: 1024px)` 切换：工具条竖排在左（52→60 px），属性面板常驻右侧（308→324 px），画布内嵌成带圆角与投影的画板 |
| 画布尺寸 | 画布不再是全屏，`resize()` 改用 `getBoundingClientRect()` 取布局盒；注意 `<canvas>` 是替换元素，`width:auto` 会退回属性宽 300，必须用 `calc()` 显式算 |
| 触点尺寸 | 图标 40→44 px，色块 26→30 px，变换手柄 7→9 px、命中半径 16→24 px，旋转柄离顶边 34→44 px |
| 手掌抑制 | 首次检测到 `pointerType=pen` 后自动关掉手指绘制，并同步开关状态与提示 |
| 方向 | 清单 `screenOrientation="fullSensor"`，`resizeableActivity`/`xlargeScreens` 打开，`orientationchange` 后延迟 120ms 重排 |

## 6. 已知限制（这一版明确不做的事）

1. **笔延迟受 WebView 限制**：预期 30–50 ms，跟手性达不到专业手写应用。这是方案里预留"阶段 B"（`SurfaceView` + `skia-safe` 直绘）的原因，核心 crate 不需要改。
2. **手掌误触是启发式**：靠"最近用过笔"的时间窗，不是系统级 `TOOL_TYPE` 判定；戴手套或笔长时间悬停时可能失灵。
3. **SVG 打开是尽力而为**：不支持 `text`、`image`、`use`、`pattern`、渐变、滤镜、`A` 圆弧指令（降级为直线）。
4. **还没有布尔 / 文字 / 图案 / 滤镜**；渐变只有两个色标（当前色 → 透明），多色标编辑未做。
5. **曲线工具还不能改已有曲线的控制点**：画完的路径只能用节点工具拖锚点（连带切线），拉手柄微调还没做。
6. **安卓安装包未做商店签名**，用调试/本地密钥签名可直接侧载，不能上架。
7. **未在真机验证**：本机构建环境无 KVM，无法跑模拟器；验证依赖同代码的浏览器自检 + APK 内容核对。

---

- 旋转过对象后，渐变按轴对齐包围盒计算，方向不跟随旋转
- 渐变只有两个色标（当前色 → 透明），还不能自定义多色标

## 7. 下一步优先级

1. 真机试笔，量化延迟与误触率，决定是否启动阶段 B。
2. 若上 B：`ink-render` 增加 Skia 后端 + Android 插件挂 `SurfaceView`，同时换 `requestUnbufferedDispatch`。
3. 布尔运算（A3，`lyon` + `clipper2` 已在方案里选型）——描边转路径已经打通，剩下的关键是路径求交/并/差与结果简化。
4. 文件管理接 SAF（现在导出到应用私有目录）。
5. 大文档性能：显示列表分块 + 视口裁剪，避免每帧全量 JSON。
## 8. 许可证

本项目以 **MIT + NO CLAUDE License (MITNC-1.0)** 开源，全文见仓库根目录的 [`LICENSE`](./LICENSE)，第三方声明见 [`NOTICE`](./NOTICE)。

MITNC-1.0 基于 MIT 许可，允许个人与商业使用、修改与分发，要求保留版权与许可声明；它**不提供商标许可**，"InkLeaf" 名称与图标不在授权范围内，并排除 Anthropic 及其 Claude 系产品用于训练、评测等用途。

Inkscape 本身是 GPL-2.0-or-later：本项目是**独立重写的 Rust/TypeScript 实现**，未复制、未链接 Inkscape 的 C++ 源代码，因此不继承其 GPL 传染性；仅在功能语义与交互习惯上参考其开源实现。
