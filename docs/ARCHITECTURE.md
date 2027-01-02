# StorPool HarmonyOS — 架构文档

> **基线**: main @ f934766（含 P1-7 页面拆分、P2-3 下载编排接线、P1-13 soak）
> **目标平台**: HarmonyOS NEXT
> **核心能力**: BEP 协议设备互联 — 注册/心跳/元数据同步/分片下载

> 行数为基线提交下的实测值（`git show main:<path> | wc -l` 口径）。

---

## 1. 分层总览

```
┌──────────────────────────────────────────────────────────────┐
│                    e2e 测试层（Python 3.12）                    │
│  e2e/e2e.py ─ 流程编排    e2e/hapctl.py ─ 设备控制              │
│  e2e/heal401.py ─ 401 自愈   e2e/soak.py ─ 长稳 soak          │
├──────────────────────────────────────────────────────────────┤
│                    ArkTS 应用层（entry/）                       │
│  pages/Index.ets ── @Entry 装配壳（仅路由+生命周期+四区块装配） │
│  sections/ ── NapiCheckSection / RegistrationSection /         │
│              KeepAliveSection（分区 UI）                       │
│  viewmodel/StorPoolViewModel.ets ── H1/H3 单一状态源(@Observed) │
│  components/NamespaceBrowser.ets ── H2 浏览 + H4 下载入口       │
│  net/ ── ControlPlaneClient（rcp.Session 复用）                 │
│          DownloadCoordinator（下载编排状态机，P2-3）            │
│  model/ ── DeviceIdentity / NamespaceStore / ChunkedDownloader │
│            BackgroundKeeper / StorPoolNapi                     │
├─────────────────── NAPI C ABI 桥接 ────────────────────────────┤
│  entry/src/main/ets/types/libstorpool_napi/index.d.ts          │
│  entry/src/main/ets/model/StorPoolNapi.ets ── reexport 封装层  │
├──────────────────────────────────────────────────────────────┤
│                 Rust NAPI 层（rust/storpool-napi/）              │
│  lib.rs ── 手写 OHOS NAPI C ABI (零框架) + .so 自动注册         │
│  调用 bep-protocol 真实 BEP 编解码                              │
├──────────────────────────────────────────────────────────────┤
│              Rust vendor 协议库（rust/vendor/）                 │
│  bep-protocol/ ── syncthing-rust v3.0.5 BEP 协议               │
│  syncthing-core/── 设备 ID / 类型 / 传输层 Trait              │
├──────────────────────────────────────────────────────────────┤
│              构建 & 校验工具链                                  │
│  build.sh ── Rust 双 ABI 编译 + .so 拷贝 + HAP 打包 + 契约检查 │
│  tools/contract_check.py ── OpenAPI 契约一致性检查              │
├──────────────────────────────────────────────────────────────┤
│              控制面 API 契约                                    │
│  docs/openapi.yaml ── 单一事实源（8 路径 / Bearer 鉴权）        │
├──────────────────────────────────────────────────────────────┤
│              控制面 Mock 实现                                   │
│  mock-control-plane/server.py ── ThreadingHTTPServer（9 路由）  │
│  mock-control-plane/selftest.py ── 端点 HTTP 语义自检（27 用例）│
└──────────────────────────────────────────────────────────────┘
```

---

## 2. 各层职责与文件引用

### 2.1 ArkTS 应用层

| 模块 | 文件 | 行数 | 职责 |
|------|------|------|------|
| **主页装配壳** | `entry/src/main/ets/pages/Index.ets` | 56 | @Entry 路由入口 + 生命周期绑定 + 四区块装配（P1-7 拆分后仅装配，不再持有业务逻辑） |
| **ViewModel** | `entry/src/main/ets/viewmodel/StorPoolViewModel.ets` | 190 | @Observed 单一状态源：H1 注册/心跳/401 自愈冷却（`SELF_HEAL_COOLDOWN_MS=30000`）+ H3 保活状态，供 section/组件 @ObjectLink 观察 |
| **H0b 区块** | `entry/src/main/ets/sections/NapiCheckSection.ets` | 109 | NAPI 全链路四项检查（自包含，无外部状态） |
| **H1 区块** | `entry/src/main/ets/sections/RegistrationSection.ets` | 81 | 注册/心跳 UI，状态与动作全部委托 ViewModel |
| **H3 区块** | `entry/src/main/ets/sections/KeepAliveSection.ets` | 60 | 保活 UI（申请保活按钮），状态委托 ViewModel |
| **目录浏览** | `entry/src/main/ets/components/NamespaceBrowser.ets` | 351 | H2 虚拟目录树浏览（@ObjectLink model）；H4 分片下载入口；拉取→SQLite 缓存→UI 渲染→下载调度 |
| **控制面客户端** | `entry/src/main/ets/net/ControlPlaneClient.ets` | 400 | 对接控制面 API：register/heartbeat/pullNamespace；rcp.Session 模块级复用（07c71a8）；统一超时；401 抛 HttpError |
| **下载编排** | `entry/src/main/ets/net/DownloadCoordinator.ets` | 270 | P2-3 下载编排状态机：串行队列（并发=1）、六类 DownloadErrorKind 失败处置、每任务重试上限 2；零 UI 依赖，只外发信号 |
| **设备身份** | `entry/src/main/ets/model/DeviceIdentity.ets` | 217 | P0-4 加密存储 deviceToken；旧版迁移；缓存预加载；401 自愈清除 |
| **目录缓存** | `entry/src/main/ets/model/NamespaceStore.ets` | 219 | SQLite (relationalStore) 存储 namespace 节点；upsert 语义 + 墓碑删除 + 版本回退保护 |
| **分片下载器** | `entry/src/main/ets/model/ChunkedDownloader.ets` | 251 | H4：blockRanges 规划→逐片 Range GET (206)→经 DownloadCoordinator 编排→内存重组→Rust sha256 全文件校验→fs 落盘 |
| **后台保活** | `entry/src/main/ets/model/BackgroundKeeper.ets` | 157 | dataTransfer 长时任务 + 实况窗进度 + 网络监听 |
| **保活单例** | `entry/src/main/ets/model/backgroundKeeperInstance.ets` | 3 | 模块级 singleton 导出 |
| **NAPI 封装** | `entry/src/main/ets/model/StorPoolNapi.ets` | 10 | 纯 reexport：从 `libstorpool_napi.so` 导入并重导出 6 个函数和 2 个接口 |
| **通用/UI 工具** | `entry/src/main/ets/common/{Format,Theme,UiKit}.ets` | 19/41/48 | 时间与大小格式化、色值主题常量、SectionHeader/LabeledRow 等通用组件 |
| **入口 Ability** | `entry/src/main/ets/entryability/EntryAbility.ets` | 54 | 应用入口，标准模板 |
| **备份 Ability** | `entry/src/main/ets/entrybackupability/EntryBackupAbility.ets` | 27 | 备份扩展，空操作桩 |

#### 类型声明

| 文件 | 职责 |
|------|------|
| `entry/src/main/ets/types/libstorpool_napi/index.d.ts` | NAPI 6 函数签名 + HelloInfo/BlockRange 接口声明（18 行） |

---

### 2.2 NAPI C ABI 桥接层

| 文件 | 行数 | 职责 |
|------|------|------|
| `entry/src/main/ets/types/libstorpool_napi/index.d.ts` | 18 | ArkTS 侧类型声明，声明 `bridgeVersion/ping/encodeHello/decodeHello/sha256Hex/blockRanges` |
| `entry/src/main/ets/model/StorPoolNapi.ets` | 10 | ArkTS 侧纯 reexport 封装，从 `libstorpool_napi.so` 导入 |

**桥接方式**：Rust `libstorpool_napi.so` 通过 `extern "C"` 直接调用 `libace_napi.z.so` 的 NAPI 函数（`napi_create_function`、`napi_get_cb_info`、`napi_create_string_utf8` 等），使用 `.init_array` 段在 `.so` 加载时自动注册模块。

> `libace_napi.z.so` 与 `libstorpool_napi.so` 均为运行/构建产物，不在源码树内；后者编译产物为 `entry/libs/arm64-v8a/libstorpool_napi.so` 与 `entry/libs/x86_64/libstorpool_napi.so`。

**导出函数**（6 个）：

| 函数 | 签名 | 说明 |
|------|------|------|
| `bridgeVersion` | `() => string` | 桥接层版本信息 |
| `ping` | `(name: string) => string` | 参数回显（`"pong: <name>"`） |
| `encodeHello` | `(dev, client, ver: string) => string` | BEP Hello 编码（调用 bep-protocol，输出 hex） |
| `decodeHello` | `(hex: string) => HelloInfo` | BEP Hello 解码（round-trip 验证） |
| `sha256Hex` | `(buf: ArrayBuffer) => Promise<string>` | Async work + buffer 通道，工作线程计算 sha256 |
| `blockRanges` | `(total: number, blockSize: number) => BlockRange[]` | BEP 语义分片规划（同步轻计算） |

---

### 2.3 Rust NAPI 实现层

| 文件 | 行数 | 职责 |
|------|------|------|
| `rust/storpool-napi/src/lib.rs` | 496 | 手写 OHOS NAPI C ABI 桥接核心。零框架依赖，直接链接 `libace_napi.z.so`；通过 `.init_array` 段构造函数自动注册；6 个导出函数全部实现；`sha256Hex` 使用 `napi_create_async_work` 异步工作线程 |
| `rust/storpool-napi/Cargo.toml` | — | cdylib 包定义，依赖 `bep-protocol`（workspace）+ `sha2` |

---

### 2.4 Rust vendor 协议库

| 库 | 路径 | 版本 | 职责 |
|----|------|------|------|
| **bep-protocol** | `rust/vendor/bep-protocol/` | syncthing-rust v3.0.5 | BEP 协议实现：Hello 握手（`rust/vendor/bep-protocol/src/handshake.rs` 262 行）、消息结构（`rust/vendor/bep-protocol/src/messages/mod.rs` 337 行）、连接封装（`rust/vendor/bep-protocol/src/connection.rs` 306 行）、消息转换（`rust/vendor/bep-protocol/src/messages/conversions.rs` 193 行） |
| **syncthing-core** | `rust/vendor/syncthing-core/` | syncthing-rust v3.0.5 | 核心类型与工具：设备 ID（`rust/vendor/syncthing-core/src/device_id.rs` 339 行，Base32+Luhn-32）、统一错误类型（`rust/vendor/syncthing-core/src/error.rs` 149 行）、设备身份（`rust/vendor/syncthing-core/src/identity.rs` 96 行）、传输层 Trait（`rust/vendor/syncthing-core/src/traits/transport.rs` 112 行） |

> ⚠️ 两个库均为 vendor 入库（P1-3），状态 UNVERIFIED，详见 `rust/vendor/bep-protocol/KNOWN_ISSUES.md`

---

### 2.5 Mock 控制面

| 文件 | 行数 | 职责 |
|------|------|------|
| `mock-control-plane/server.py` | 365 | Python 3.12 stdlib `ThreadingHTTPServer`：9 个路由处理（/devices/register、/devices/heartbeat、/devices、/namespace、/data/{id}、/admin/namespace/delete、/admin/namespace/rollback、/admin/namespace/add-file、/health），种子数据 10 个节点，文件内容确定性伪随机生成，Token 内存字典鉴权 |
| `mock-control-plane/selftest.py` | 244 | 协议层 HTTP 语义自检：27 用例覆盖全量/增量/墓碑/回退/Range 下载/边界（0B/1B/块±1B/sha256 篡改）/register 契约负例 |

---

### 2.6 e2e 测试层

| 文件 | 行数 | 职责 |
|------|------|------|
| `e2e/e2e.py` | 514 | 完整 e2e 流程编排：阶段 http（mock server + selftest，`SELFTEST_CASES = 27`）→ 阶段 device（安装 HAP + 六步验证 H0b-H4）→ 阶段 heal401（401 自愈设备层），支持 `--phase http|device|heal401|all` |
| `e2e/hapctl.py` | 529 | HAP 安装/uitest 设备控制（子命令 + Python API） |
| `e2e/heal401.py` | 209 | P0-2 401 自愈设备层用例：注册→心跳→服务端 token 失效→401→自愈→重注册 |
| `e2e/soak.py` | 533 | P1-13 长稳 soak：阶段 A 心跳 soak、阶段 B 401 自愈循环压力、阶段 C 静置观察；判定门参数化（`--gates`） |
| `e2e/release_check.md` | 53 | P2-7 release 全链路验证规程（命令级） |

---

### 2.7 构建与校验工具链

| 文件 | 行数 | 职责 |
|------|------|------|
| `build.sh` | 559 | Rust 双 ABI 编译 + .so 拷贝 + HAP 打包 + 契约检查 + 环境自诊断；子命令 `--rust`/`--hap`/`--clean`/`--check`/`--doctor` |
| `tools/contract_check.py` | 950 | OpenAPI 契约一致性检查：以 `docs/openapi.yaml` 为事实源，启动 mock server 后逐端点正/负例验证；纯 stdlib YAML 解析器。实测 27 PASS / 0 FAIL |
| `docs/openapi.yaml` | 560 | 控制面 API 单一事实源（OpenAPI 3.0.3）：8 路径 + Bearer token 安全方案 + schema |

---

## 3. 数据流

### 3.1 设备注册与心跳（H1）

```
┌────────────────────┐  ensureRegistration  ┌──────────────────────┐
│  Index.ets         │ ───────────────────> │  StorPoolViewModel   │
│  (aboutToAppear)   │                      │  (@Observed 单一源)   │
└────────────────────┘                      └──────┬───────────────┘
                                                   │ POST /devices/register
                                                   │ POST /devices/heartbeat
                                                   v
                                        ┌───────────────────────┐
                                        │ ControlPlaneClient.ets│
                                        │  rcp.Session 连接复用  │
                                        └──────────┬────────────┘
                                                   │ Bearer token
                                                   v
                                        ┌───────────────────────┐
                                        │ mock-control-plane/   │
                                        │  server.py             │
                                        │  Token 字典 / devices  │
                                        └───────────────────────┘
```

**流程说明**：
1. `pages/Index.ets:aboutToAppear` 绑定 UIAbility Context 后调用 `model.ensureRegistration(ctx)`
2. ViewModel 先 `DeviceIdentity.load(ctx)` 读取本地身份；无身份则 `ControlPlaneClient.register()` → POST `/devices/register`
3. 服务端返回 `{deviceId, deviceToken, serverTime}`，`DeviceIdentity.save()` 写入加密存储（P0-4）
4. 注册成功后按 15s 周期心跳 → POST `/devices/heartbeat`（`HEARTBEAT_INTERVAL_MS=15000`）
5. 心跳返回 401 → `HttpError(401)` → ViewModel `selfHeal()`：清身份 → 冷却窗口（30s）→ 重注册

### 3.2 元数据同步（H2）

```
┌────────────────────┐  pullNamespace(since)  ┌──────────────────────┐
│ NamespaceBrowser   │ ─────────────────────> │ ControlPlaneClient   │
│ (H2/H4)            │ <───────────────────── │ (Bearer token)       │
└─────────┬──────────┘  NamespaceResponse     └──────────┬───────────┘
          │                                              │ GET /namespace
          │ upsert / 墓碑删除 / 版本回退保护               v
          v                                   ┌──────────────────────┐
┌──────────────────────┐                      │ mock-control-plane/  │
│ NamespaceStore.ets   │                      │ server.py            │
│ relationalStore      │                      │ NAMESPACE_NODES      │
│ SQLite 缓存          │                      │ 版本单调递增         │
└──────────┬───────────┘                      └──────────────────────┘
           │ 本地查询（面包屑 + 列表）
           v
       UI 渲染
```

**流程说明**：
1. NamespaceBrowser 调用 `ControlPlaneClient.pullNamespace(since)`，携带 Bearer token
2. 无 `since` → 全量（活节点）；有 `since` → 增量（version > since，含墓碑）
3. 客户端 `NamespaceStore` upsert + 墓碑删除 + 版本回退保护
4. 从 SQLite 查询当前目录 → 面包屑 + 文件列表 UI

### 3.3 H4 分片下载数据流

```
┌────────────────────┐  blockRanges(total, 128K)  ┌──────────────────┐
│ ChunkedDownloader  │ ─────────────────────────> │ StorPoolNapi.ets │
└─────────┬──────────┘ <───────────────────────── │ (reexport)       │
          │             BlockRange[]               └────────┬─────────┘
          │ 逐片 Range GET /data/<id>                      │ import from .so
          │ + DownloadCoordinator 编排（重试/六类失败处置）   v
          v                                       ┌──────────────────┐
┌──────────────────────┐  206 Partial Content     │ rust/lib.rs      │
│ mock-control-plane   │ <──────────────────────── │ blockRanges()    │
│ /data/<id>            │                          │ sha256Hex()      │
└─────────┬────────────┘                          └──────────────────┘
          │ 全部分片响应
          v
┌──────────────────────────────────────────────────────────────┐
│ ChunkedDownloader 内存重组                                    │
│  逐片：响应字节长度 == 规划长度                                │
│  全文件：sha256Hex(buffer) == node.sha256                     │
│  通过 → fileIo.write(filesDir/downloads/<name>)               │
└──────────────────────────────────────────────────────────────┘
```

**流程说明**：
1. 用户点击 NamespaceBrowser 中的文件项
2. `ChunkedDownloader` 调 `blockRanges(totalSize, 128KiB)` 规划分片（Rust 本地同步计算）
3. 单片请求经 `DownloadCoordinator` 编排：串行队列 + 六类 `DownloadErrorKind` 处置 + 每任务重试上限 2
4. 逐片 `Range: bytes=<start>-<end>` GET → 206 → 收集 ArrayBuffer，内存重组
5. 全部收完后 `sha256Hex(buffer)` 端到端校验（Rust async work，不阻塞 UI 线程）
6. 通过 → `fileIo.write()` 落盘到 `filesDir/downloads/`；进度由 `DownloadProgress` 回调上报

### 3.4 NAPI 全链路（H0b）

```
NapiCheckSection.ets
   │ import { bridgeVersion, ping, encodeHello, decodeHello } from '../model/StorPoolNapi'
   v
StorPoolNapi.ets (reexport, 10 行)
   │ libstorpool_napi.so
   v
rust/storpool-napi/src/lib.rs (496 行, 6 个 extern "C" NAPI 函数)
   ├── bridgeVersion → "storpool-napi/0.1.0/rust"
   ├── ping → "pong: <name>"
   ├── encodeHello → bep_protocol Hello 编码（hex）
   ├── decodeHello → HelloInfo
   ├── sha256Hex → napi_create_async_work 工作线程
   └── blockRanges → BlockRange[]
```

### 3.5 e2e 测试流程

```
python e2e/e2e.py --phase all
├── 阶段 http：启动 mock server → selftest（SELFTEST_CASES = 27 断言口径，脚本 27 用例一致）
├── 阶段 device：安装 HAP → 启动应用 → 六步验证 H0b-H4
└── 阶段 heal401：注册→心跳→401→自愈→重注册
```

> `e2e/e2e.py` 的 `SELFTEST_CASES` 常量按 27 计（含脚本末尾 3 条 register 校验负例），与 `selftest.py` 的 `结果：27 passed, 0 failed` 一致（`9bce11b` 修正）。

---

## 4. 版本回退保护（P0-1 协议语义）

```
客户端缓存游标 syncVersion = 5
        │  GET /namespace?since=5
        v
服务端返回 version = 3（模拟回退）
        │
        v NamespaceStore 检测 version < 游标
清库 + 全量重拉（无 since）
        │
        v
重新缓存全部节点 + 更新游标
```

**实现文件**：`entry/src/main/ets/model/NamespaceStore.ets`（219 行）
**服务端模拟**：`mock-control-plane/server.py` → `POST /admin/namespace/rollback`

---

## 5. 401 自愈流程（P0-2）

```
心跳 POST /devices/heartbeat (Bearer token)
        │ 401
        v
ControlPlaneClient 抛 HttpError(401)
        │
        v
StorPoolViewModel 捕获 → DeviceIdentity.clear() → 冷却窗口（30s）
        │ 窗口外
        v
ensureRegistration() 重新注册 → 新 token 保存 → 继续心跳
```

**实现文件**：
- `entry/src/main/ets/viewmodel/StorPoolViewModel.ets` — 401 自愈与冷却逻辑
- `entry/src/main/ets/net/ControlPlaneClient.ets` — HttpError 抛出
- `entry/src/main/ets/model/DeviceIdentity.ets` — 身份清除
- `e2e/heal401.py` — 设备层用例（209 行）
- `entry/src/main/ets/components/NamespaceBrowser.ets` — `onAuthLost` 回调收敛到 `model.selfHeal`（P1-7）

---

## 6. 契约体系

| 层级 | 文件 | 验证方式 |
|------|------|----------|
| **事实源** | `docs/openapi.yaml` | 手动维护 |
| **Mock 实现** | `mock-control-plane/server.py` | `python tools/contract_check.py`（27 PASS / 0 FAIL） |
| **Mock 自检** | `mock-control-plane/selftest.py` | `python mock-control-plane/selftest.py`（27 用例） |
| **构建检查** | `build.sh --check` | 调用 `contract_check.py` 并透传退出码 |
| **e2e 验证** | `e2e/e2e.py --phase http` | 流程编排中包含 selftest |

---

## 7. 技术栈一览

| 层 | 语言/技术 | 依赖 |
|----|-----------|------|
| ArkTS 应用层 | ArkTS | `@kit.AbilityKit`, `@kit.RemoteCommunicationKit`, `@kit.NetworkKit`, `@kit.CoreFileKit`, `@kit.BackgroundTasksKit`, `@kit.DeviceStatusKit`, `@kit.notificationKit` |
| NAPI 桥接 | TypeScript 类型声明 | 无外部依赖 |
| Rust NAPI | Rust cdylib | `libace_napi.z.so`（运行时）, `bep-protocol`（workspace）, `sha2` |
| Rust Vendor | Rust lib | `prost`, `tokio`, `sha2`, `thiserror`, `serde`, `hex` |
| Mock 控制面 | Python 3.12 | 仅标准库（`http.server`, `json`, `hashlib`, `uuid`, `threading`） |
| e2e 测试 | Python 3.12 | 仅标准库（`subprocess`, `json`, `urllib`, `hashlib`） |
| 构建脚本 | Bash + Python 3.12 | `devecocli`, `cargo`, `rustup` |
| API 契约 | OpenAPI 3.0.3 YAML | 无 |

---

## 8. 目录结构索引

```
storpool-harmony/
├── AppScope/app.json5                  # 应用元数据
├── build-profile.json5                 # 根构建配置
├── build.sh                            # Rust 编译 + HAP 打包 + 契约检查
├── docs/
│   └── openapi.yaml                    # 控制面 API 单一事实源
├── e2e/
│   ├── e2e.py                          # 完整 e2e 流程编排
│   ├── hapctl.py                       # HAP 安装/uitest 设备控制
│   ├── heal401.py                      # P0-2 401 自愈设备层用例
│   ├── soak.py                         # P1-13 长稳 soak
│   └── release_check.md                # P2-7 release 验证规程
├── entry/
│   ├── libs/<abi>/libstorpool_napi.so  # Rust NAPI 编译产物
│   └── src/main/
│       ├── ets/
│       │   ├── common/{Format,Theme,UiKit}.ets
│       │   ├── components/NamespaceBrowser.ets
│       │   ├── entryability/EntryAbility.ets
│       │   ├── entrybackupability/EntryBackupAbility.ets
│       │   ├── model/{DeviceIdentity, NamespaceStore, ChunkedDownloader,
│       │   │          BackgroundKeeper, backgroundKeeperInstance, StorPoolNapi}.ets
│       │   ├── net/{ControlPlaneClient, DownloadCoordinator}.ets
│       │   ├── pages/Index.ets
│       │   ├── sections/{NapiCheckSection, RegistrationSection, KeepAliveSection}.ets
│       │   ├── types/libstorpool_napi/index.d.ts
│       │   └── viewmodel/StorPoolViewModel.ets
│       └── module.json5
├── mock-control-plane/
│   ├── selftest.py                     # HTTP 语义自检（27 用例）
│   └── server.py                       # Mock 控制面 HTTP 服务（9 路由）
├── rust/
│   ├── storpool-napi/src/lib.rs        # NAPI C ABI 桥接（6 函数）
│   └── vendor/
│       ├── bep-protocol/               # BEP 协议库
│       └── syncthing-core/             # 核心类型库
└── tools/
    └── contract_check.py               # OpenAPI 契约一致性检查
```

---

## 9. 已知技术债务

详见 `docs/DEBT.md`（C-3 交付）。此处仅列架构相关的关键项：

- `rust/vendor/bep-protocol/` 整体状态 UNVERIFIED，未与真实 Syncthing 设备对接验证（详见 `rust/vendor/bep-protocol/KNOWN_ISSUES.md`）
- BEP 协议缺失：LZ4 压缩、消息流水线、Ping/Pong 保活、证书固定
- `build.sh --hap` 段仍使用 `devecocli build --project <dir> --mode release`，与当前 devecocli 1.3.0 参数不一致（B-1 待修）
