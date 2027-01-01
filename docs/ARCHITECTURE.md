# StorPool HarmonyOS — 架构文档

> **基线**: main @ a1e354e（v2026-06-03）
> **目标平台**: HarmonyOS NEXT (API 6.1.1 / SDK 24)
> **核心能力**: BEP 协议设备互联 — 注册/心跳/元数据同步/分片下载

---

## 1. 分层总览

```
┌──────────────────────────────────────────────────────────────┐
│                    e2e 测试层（Python 3.12）                    │
│  e2e/e2e.py ─ 流程编排    e2e/hapctl.py ─ 设备控制              │
│  e2e/heal401.py ─ 401 自愈                                    │
├──────────────────────────────────────────────────────────────┤
│                    ArkTS 应用层（entry/）                       │
│  pages/Index.ets ─────────────────── 主页（四区块 H0b-H4）      │
│  components/NamespaceBrowser.ets ── 虚拟目录树浏览             │
│  model/  ── DeviceIdentity / NamespaceStore / ChunkedDownloader│
│            BackgroundKeeper / StorPoolNapi                     │
│  net/    ── ControlPlaneClient（rcp.Session 连接复用）         │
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
│  build.sh ── Rust 双 ABI 编译 + HAP 打包 + 契约检查 + 环境自诊 │
│  tools/contract_check.py ── OpenAPI 契约一致性检查              │
├──────────────────────────────────────────────────────────────┤
│              控制面 API 契约                                    │
│  docs/openapi.yaml ── 单一事实源（8 端点 / Bearer 鉴权）        │
├──────────────────────────────────────────────────────────────┤
│              控制面 Mock 实现                                   │
│  mock-control-plane/server.py ── ThreadingHTTPServer（8 端点）  │
│  mock-control-plane/selftest.py ── 端点 HTTP 语义自检（27 用例）│
└──────────────────────────────────────────────────────────────┘
```

---

## 2. 各层职责与文件引用

### 2.1 ArkTS 应用层

| 模块 | 文件 | 行数 | 职责 |
|------|------|------|------|
| **主页** | `entry/src/main/ets/pages/Index.ets` | 470 | 四区块装配：H0b NAPI 验证 / H1 注册+心跳 / H2 元数据同步（嵌入 NamespaceBrowser）/ H3 后台保活控制；401 自愈冷却逻辑 |
| **目录浏览** | `entry/src/main/ets/components/NamespaceBrowser.ets` | 358 | H2 虚拟目录树浏览（面包屑+列表）；H4 分片下载入口；拉取→SQLite 缓存→UI 渲染→下载调度 |
| **控制面客户端** | `entry/src/main/ets/net/ControlPlaneClient.ets` | 210 | 对接控制面 API：register/heartbeat/pullNamespace；P1-8 重构为 rcp.Session 模块级连接复用；统一 5s 超时；401 抛 HttpError |
| **设备身份** | `entry/src/main/ets/model/DeviceIdentity.ets` | 243 | P0-4 Asset Store Kit 加密存储 deviceToken；旧版自动迁移；缓存预加载；401 自愈清除 |
| **目录缓存** | `entry/src/main/ets/model/NamespaceStore.ets` | 219 | SQLite (relationalStore) 存储 namespace 节点；upsert 语义 + 墓碑删除 + 版本回退保护 |
| **分片下载器** | `entry/src/main/ets/model/ChunkedDownloader.ets` | 205 | H4：blockRanges 规划→逐片 Range GET (206)→内存重组→Rust sha256 全文件校验→fs 落盘；两层校验（块级长度+全文件 sha256） |
| **后台保活** | `entry/src/main/ets/model/BackgroundKeeper.ets` | 148 | dataTransfer 长时任务 + 实况窗进度 + 网络监听；P0-3 真实进度上报（由 ChunkedDownloader 驱动） |
| **保活单例** | `entry/src/main/ets/model/backgroundKeeperInstance.ets` | 4 | 模块级 singleton 导出 |
| **NAPI 封装** | `entry/src/main/ets/model/StorPoolNapi.ets` | 10 | 纯 reexport：从 `libstorpool_napi.so` 导入并重导出 6 个函数和 2 个接口 |
| **入口 Ability** | `entry/src/main/ets/entryability/EntryAbility.ets` | 63 | 应用入口，标准模板 |
| **备份 Ability** | `entry/src/main/ets/entrybackupability/EntryBackupAbility.ets` | 31 | 备份扩展，空操作桩 |

#### 类型声明

| 文件 | 职责 |
|------|------|
| `entry/src/main/ets/types/libstorpool_napi/index.d.ts` | NAPI 6 函数签名 + HelloInfo/BlockRange 接口声明 |

---

### 2.2 NAPI C ABI 桥接层

| 文件 | 行数 | 职责 |
|------|------|------|
| `entry/src/main/ets/types/libstorpool_napi/index.d.ts` | 20 | ArkTS 侧类型声明，声明 `bridgeVersion/ping/encodeHello/decodeHello/sha256Hex/blockRanges` |
| `entry/src/main/ets/model/StorPoolNapi.ets` | 10 | ArkTS 侧纯 reexport 封装，从 `libstorpool_napi.so` 导入 |

**桥接方式**：Rust `libstorpool_napi.so` 通过 `extern "C"` 直接调用 `libace_napi.z.so` 的 NAPI 函数（`napi_create_function`、`napi_get_cb_info`、`napi_create_string_utf8` 等），使用 `.init_array` 段在 `.so` 加载时自动注册模块。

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
| `rust/storpool-napi/src/lib.rs` | 532 | 手写 OHOS NAPI C ABI 桥接核心。零框架依赖，直接链接 `libace_napi.z.so`；通过 `.init_array` 段构造函数自动注册；6 个导出函数全部实现；`sha256Hex` 使用 `napi_create_async_work` 异步工作线程 |
| `rust/storpool-napi/Cargo.toml` | — | cdylib 包定义，依赖 `bep-protocol`（workspace）+ `sha2` |

---

### 2.4 Rust vendor 协议库

| 库 | 路径 | 版本 | 职责 |
|----|------|------|------|
| **bep-protocol** | `rust/vendor/bep-protocol/` | syncthing-rust v3.0.5 | BEP 协议实现：Hello 握手（`src/handshake.rs` 318 行）、Protobuf 消息结构（`src/messages/mod.rs` 372 行）、原生连接封装（`src/connection.rs`）、消息转换（`src/messages/conversions.rs`） |
| **syncthing-core** | `rust/vendor/syncthing-core/` | syncthing-rust v3.0.5 | 核心类型与工具：设备 ID（`src/device_id.rs` 400 行，Base32+Luhn-32）、统一错误类型（`src/error.rs`）、设备身份（`src/identity.rs`）、传输层 Trait（`src/traits/transport.rs`） |

> ⚠️ 两个库均为 vendor 入库（P1-3），状态 UNVERIFIED，详见 `rust/vendor/bep-protocol/KNOWN_ISSUES.md`

---

### 2.5 Mock 控制面

| 文件 | 行数 | 职责 |
|------|------|------|
| `mock-control-plane/server.py` | 394 | Python 3.12 stdlib `ThreadingHTTPServer`：8 个端点（register/heartbeat/devices/namespace/data/nodeId/delete/rollback/add-file/health），种子数据 10 个节点，文件内容确定性伪随机生成，Token 内存字典鉴权 |
| `mock-control-plane/selftest.py` | 290 | 协议层 HTTP 语义自检：27 用例覆盖全量/增量/墓碑/回退/Range 下载/边界（0B/1B/块±1B/sha256 篡改）/register 契约负例 |

---

### 2.6 e2e 测试层

| 文件 | 行数 | 职责 |
|------|------|------|
| `e2e/e2e.py` | 570 | 完整 e2e 流程编排：阶段 http（mock server + selftest）→ 阶段 device（安装 HAP + 六步验证 H0b-H4）→ 阶段 heal401（401 自愈设备层），支持 `--phase`/`--skip-build`/`--serial`/`--json`/`--run-slow` |
| `e2e/hapctl.py` | 633 | HAP 安装/uitest 设备控制：支持独立子命令 (build/install/launch/stop/uninstall/devices/dump/find/click/swipe/smoke) 和 Python API (Hdc/UiTree/run) |
| `e2e/heal401.py` | 241 | P0-2 401 自愈设备层用例：注册→心跳→服务端 token 失效→401→自愈→重注册，18 断言点 |

---

### 2.7 构建与校验工具链

| 文件 | 行数 | 职责 |
|------|------|------|
| `build.sh` | 284 | Rust 双 ABI 编译 + .so 复制 + HAP 打包 + 契约检查 + 三机环境自诊；子命令 `--rust`/`--hap`/`--clean`/`--check`/`doctor` |
| `tools/contract_check.py` | 638 | OpenAPI 契约一致性检查：以 `docs/openapi.yaml` 为事实源，逐端点正/负例验证；纯 stdlib YAML 解析器 |
| `docs/openapi.yaml` | 556 | 控制面 API 单一事实源（OpenAPI 3.0.3）：8 端点 + Bearer token 安全方案 + 完整 request/response schema |

---

## 3. 数据流

### 3.1 设备注册与心跳（H1）

```
┌─────────────┐    注册请求     ┌──────────────┐
│  Index.ets  │ ──────────────> │ ControlPlane- │
│  主页 H1 块 │                  │   Client.ets  │
│  (行 159)   │ <────────────── │  (行 209)     │
└──────┬──────┘  RegisterResp   └──────┬───────┘
       │                               │ POST /devices/register
       │ 保存身份                       │ POST /devices/heartbeat
       v                               v
┌──────────────┐               ┌───────────────────┐
│  DeviceIden- │               │ mock-control-plane/│
│  tity.ets    │               │  server.py         │
│  Asset Store │               │  (ThreadingHTTPSvr)│
└──────────────┘               └───────────────────┘
                                       │
                        Token 字典鉴权 │ devices 字典
                                       v
                               内存存储（重启丢失）
```

**流程说明**：
1. `Index.ets:ensureRegistration()` (行 124) 先尝试 `DeviceIdentity.load()` 读取本地身份（行 132）
2. 本地无身份 → `ControlPlaneClient.register()` → POST `/devices/register` → 服务端返回 `{deviceId, deviceToken, serverTime}`
3. `DeviceIdentity.save()` 将 token 写入 Asset Store（P0-4 加密存储）
4. 注册成功后启动 15s 定时心跳循环 → POST `/devices/heartbeat`
5. 心跳返回 401 → 触发 `selfHeal()`：清空身份 → 冷却计时（默认窗口内不重注册）→ 重注册

### 3.2 元数据同步（H2）

```
┌───────────────────┐  GET /namespace?since=<游标>  ┌───────────────────┐
│  NamespaceBrowser │ ────────────────────────────> │ ControlPlaneClient │
│  .ets (行 356)     │ <──────────────────────────── │  .ets              │
└────────┬──────────┘  NamespaceResponse  JSON      └────────┬──────────┘
         │                                                    │
         │ upsert                                              │ Bearer token
         v                                                    v
┌──────────────────┐                                 ┌───────────────────┐
│  NamespaceStore  │                                 │ mock-control-plane/│
│  .ets (行 219)   │                                 │  server.py         │
│  relationalStore │                                 │  NAMESPACE_NODES   │
│  SQLite 缓存     │                                 │  版本单调递增      │
└────────┬─────────┘                                 └───────────────────┘
         │
         │ 本地查询渲染（面包屑+列表）
         v
    ┌──────────┐
    │ UI 渲染   │
    └──────────┘
```

**流程说明**：
1. NamespaceBrowser 调用 `ControlPlaneClient.pullNamespace(since)`，携带 Bearer token
2. 服务端根据 `since` 参数：无 since → 全量（活节点）；有 since → 增量（version > since 的节点含墓碑）
3. 客户端 `NamespaceStore` upsert（INSERT OR REPLACE）+ 墓碑删除 + 版本回退保护
4. 渲染：从 SQLite 查询当前目录 → 面包屑 + 文件列表 UI

### 3.3 H4 分片下载数据流

```
┌───────────────────┐  blockRanges(总大小, 128K)       ┌──────────────────┐
│  ChunkedDown-     │ ──────────────────────────────> │  StorPoolNapi    │
│  loader.ets(行205)│ <────────────────────────────── │  .ets (reexport) │
└────────┬──────────┘  BlockRange[]                    └────────┬─────────┘
         │                                                      │
         │ 逐片 Range GET /data/<nodeId>                        │ import from .so
         │ Header: Range: bytes=start-end                       v
         v                                              ┌──────────────────┐
┌───────────────────┐  206 Partial Content              │  rust/lib.rs     │
│ mock-control-plane│ <──────────────────────────────── │  blockRanges()   │
│ /data/<nodeId>    │                                  │  sha256Hex()     │
│ 含 Content-Range  │                                  │  (async work)    │
│ X-Content-Sha256  │                                  └──────────────────┘
└───────────────────┘
         │
         ▼ 所有分片响应
┌──────────────────────────────────────────────────────────────┐
│  ChunkedDownloader 内存重组 ArrayBuffer                      │
│  逐片验证：响应字节长度 == 规划长度                            │
│                                                              │
│  全文件验证：sha256Hex(buffer) == node.sha256                 │
│  (Rust async work + promise → sha256Hex 在 worker thread 计算)│
│                                                              │
│  ✅ 通过 → fileIo.write(filesDir/downloads/<name>)           │
│  ❌ 失败 → DownloadResult.verified = false                   │
└──────────────────────────────────────────────────────────────┘
```

**流程说明**：
1. 用户点击 NamespaceBrowser 中的文件项
2. ChunkedDownloader 调用 `blockRanges(totalSize, 128KiB)` 规划分片列表（Rust 本地同步计算，BEP 语义）
3. 逐片 `Range: bytes=<offset>-<offset+length-1>` GET → 206 响应 → 收集 ArrayBuffer
4. 全部收完后 `sha256Hex(buffer)` 全文件端到端校验（Rust async work，不阻塞 JS 线程）
5. 校验通过 → `fileIo.write()` 落盘到 `filesDir/downloads/`
6. 进度通过 `DownloadProgress` 回调上报给 UI 和 `BackgroundKeeper.publishProgress()`

### 3.4 NAPI 全链路（H0b）

```
┌───────────┐  import from           ┌──────────────┐
│ Index.ets │ 'libstorpool_napi.so'  │ StorPoolNapi │
│ H0b 块    │ ─────────────────────> │ .ets (reexport│
│ 行 65-114 │                        │ 行 10)       │
└─────┬─────┘                        └──────┬───────┘
      │                                     │
      │ bridgeVersion/ping/encodeHello/      │ libstorpool_napi.so
      │ decodeHello (4 项验证)               │ dlopen 加载
      v                                     v
.─────┴──────────────────────────────┴─────────────────────────────.
│  rust/storpool-napi/src/lib.rs                                 │
│  6 个 extern "C" NAPI 函数                                     │
│    ├── bridgeVersion → "storpool-napi/0.1.0/rust"              │
│    ├── ping → "pong: <name>"                                   │
│    ├── encodeHello → bep_protocol::hello::encode_hello()       │
│    │                   返回 hex 编码的 BEP Hello 消息            │
│    └── decodeHello → bep_protocol::hello::decode_hello(hex)    │
│                      返回 RoundTrip HelloInfo 对象              │
└────────────────────────────────────────────────────────────────┘
```

### 3.5 e2e 测试流程

```
┌─────────────────────────────────────────────────────────────┐
│  python e2e/e2e.py --phase all                              │
├─────────────────────────────────────────────────────────────┤
│  阶段 http                                                  │
│    ┌───────────────────┐    ┌──────────────────┐           │
│    │ 启动 mock server   │───>│ selftest.py      │           │
│    │ server.py :8765    │<───│ 27 用例 HTTP 自检│           │
│    └───────────────────┘    └──────────────────┘           │
│                                                             │
│  阶段 device                                                │
│    ┌──────────┐  ┌──────────┐  ┌──────────────────────────┐ │
│    │ 全新 mock│──│ HAP 安装  │──│ 启动应用 → 六步验证      │ │
│    │ server   │  │ (hapctl) │  │ H0b 4/4 → H1 注册 →      │ │
│    │          │  │          │  │ H1+ 心跳 → H2 同步 →      │ │
│    │          │  │          │  │ H3 保活 → H4 下载 sha256  │ │
│    └──────────┘  └──────────┘  └──────────────────────────┘ │
│                                                             │
│  阶段 heal401                                               │
│    ┌──────────────┐  ┌────────────────┐                     │
│    │ heal401.py   │──│ 注册→心跳→401→  │                    │
│    │ 18 断言点    │  │ 自愈→重注册 ✓   │                    │
│    └──────────────┘  └────────────────┘                     │
└─────────────────────────────────────────────────────────────┘
```

---

## 4. 版本回退保护（P0-1 协议语义）

```
客户端缓存游标 syncVersion = 5
        │
        ▼ GET /namespace?since=5
服务端返回 version = 3（模拟回退）
        │
        ▼ NamespaceStore 检测 version < 游标
触发清库 + 全量重拉
        │
        ▼ GET /namespace（无 since）
重新缓存全部节点 + 更新游标
```

**实现文件**：`entry/src/main/ets/model/NamespaceStore.ets`（行 219）
**服务端模拟**：`mock-control-plane/server.py` `POST /admin/namespace/rollback`（行 244）

---

## 5. 401 自愈流程（P0-2）

```
心跳 POST /devices/heartbeat (Bearer token)
        │
        ▼ 返回 401
ControlPlaneClient 抛出 HttpError(statusCode=401)
        │
        ▼ Index.ets 捕获（行 195+）
DeviceIdentity.clear() 清除身份
        │
        ▼ selfHeal 冷却窗口（默认同一窗口内不重注册）
窗口外 → ensureRegistration() 重新注册
        │
        ▼ 新 token 保存到 DeviceIdentity
继续心跳
```

**实现文件**：
- `entry/src/main/ets/pages/Index.ets` — 401 自愈冷却逻辑（行 60-61, 195-210）
- `entry/src/main/ets/net/ControlPlaneClient.ets` — HttpError 抛出（行 209）
- `entry/src/main/ets/model/DeviceIdentity.ets` — 身份清除（行 243）
- `e2e/heal401.py` — 设备层用例（行 241）

---

## 6. 契约体系

| 层级 | 文件 | 验证方式 |
|------|------|----------|
| **事实源** | `docs/openapi.yaml` | 手动维护 |
| **Mock 实现** | `mock-control-plane/server.py` | `python tools/contract_check.py` |
| **Mock 自检** | `mock-control-plane/selftest.py` | `python mock-control-plane/selftest.py` |
| **构建检查** | `build.sh --check` | 自动调用 `contract_check.py` |
| **e2e 验证** | `e2e/e2e.py --phase http` | 流程编排中包含 selftest |

---

## 7. 技术栈一览

| 层 | 语言/技术 | 依赖 |
|----|-----------|------|
| ArkTS 应用层 | ArkTS (HarmonyOS API 12) | `@kit.AbilityKit`, `@kit.RemoteCommunicationKit`, `@kit.NetworkKit`, `@kit.CoreFileKit`, `@kit.BackgroundTasksKit`, `@kit.DeviceStatusKit`, `@kit.notificationKit` |
| NAPI 桥接 | TypeScript 类型声明 | 无外部依赖 |
| Rust NAPI | Rust cdylib | `libace_napi.z.so` (运行时), `bep-protocol` (workspace), `sha2` |
| Rust Vendor | Rust lib | `prost`, `tokio`, `sha2`, `thiserror`, `serde`, `hex` |
| Mock 控制面 | Python 3.12 | 仅标准库 (`http.server`, `json`, `hashlib`, `uuid`, `threading`) |
| e2e 测试 | Python 3.12 | 仅标准库 (`subprocess`, `json`, `urllib`, `hashlib`) |
| 构建脚本 | Bash + Python 3.12 | `devecocli`, `cargo`, `rustup` |
| API 契约 | OpenAPI 3.0.3 YAML | 无 |

---

## 8. 目录结构索引

```
storpool-harmony/
├── AppScope/app.json5                  # 应用元数据
├── build-profile.json5                 # 根构建配置
├── build.sh                            # Rust 编译 + HAP 打包 + 契约检查 + 环境自诊
├── docs/
│   └── openapi.yaml                    # 控制面 API 单一事实源
├── e2e/
│   ├── e2e.py                          # 完整 e2e 流程编排
│   ├── hapctl.py                       # HAP 安装/uitest 设备控制
│   └── heal401.py                      # P0-2 401 自愈设备层用例
├── entry/
│   ├── libs/<abi>/libstorpool_napi.so  # Rust NAPI 编译产物
│   └── src/main/
│       ├── ets/
│       │   ├── components/NamespaceBrowser.ets
│       │   ├── entryability/EntryAbility.ets
│       │   ├── model/{DeviceIdentity, NamespaceStore, ChunkedDownloader,
│       │   │          BackgroundKeeper, backgroundKeeperInstance, StorPoolNapi}.ets
│       │   ├── net/ControlPlaneClient.ets
│       │   ├── pages/Index.ets
│       │   └── types/libstorpool_napi/index.d.ts
│       └── module.json5
├── mock-control-plane/
│   ├── selftest.py                     # HTTP 语义自检（27 用例）
│   └── server.py                       # Mock 控制面 HTTP 服务（8 端点）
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

- `rust/vendor/bep-protocol/` 整体状态 UNVERIFIED，未与真实 Syncthing 设备对接验证（详见 `rust/vendor/bep-protocol/KNOWN_ISSUES.md`）
- `rust/vendor/bep-protocol/src/messages/conversions.rs` 有 3 条 BEP 协议扩展 TODO（行 65, 69, 70）
- BEP 协议缺失：LZ4 压缩、消息流水线、Ping/Pong 保活、证书固定
- ArkTS 侧无 TODO/FIXME/UNVERIFIED 注释