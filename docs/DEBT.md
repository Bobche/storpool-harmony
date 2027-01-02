# StorPool HarmonyOS — 技术债务清单（DEBT）

> **基线**: main @ f934766
> **扫描范围**: 全仓受跟踪文件（`*.ets` `*.ts` `*.py` `*.rs` `*.sh` `*.json5` `*.yaml` `*.toml` `*.md`）
> **扫描正则**: `(TODO|FIXME|UNVERIFIED|HACK|XXX|WORKAROUND|TBD)`
> **扫描方式**: `git grep` 基于 `origin/main` 树对象逐条核对，行号以 f934766 为准
> **扫描日期**: 2027-01-02

---

## 一、代码级 TODO（3 条，均为误报以外的真实项）

> 来源: `git grep -n -I -E 'TODO|FIXME|UNVERIFIED|HACK|XXX|WORKAROUND|TBD' origin/main -- ':!*.md'`

| # | 文件:行号 | 类型 | 内容 | 风险 |
|---|-----------|------|------|------|
| 1 | `rust/vendor/bep-protocol/src/messages/conversions.rs:65` | TODO | `platform: None, // TODO: BEP protocol extension – platform data` | 低 — 当前不需要平台信息 |
| 2 | `rust/vendor/bep-protocol/src/messages/conversions.rs:69` | TODO | `encrypted: Vec::new(), // TODO: BEP protocol extension – encrypted data` | 低 — 当前不做加密传输 |
| 3 | `rust/vendor/bep-protocol/src/messages/conversions.rs:70` | TODO | `previous_blocks_hash: Vec::new(), // TODO: BEP protocol extension – previous blocks hash` | 低 — 影响增量同步效率 |

**误报（2 条，非债务）**:

| 文件:行号 | 匹配原因 |
|-----------|----------|
| `entry/src/main/ets/model/DeviceIdentity.ets:202` | 注释中的设备名模板 `"HarmonyOS-XXXX"`（含 `XXXX`） |
| `rust/vendor/syncthing-core/src/device_id.rs:119` | 注释中的设备 ID 格式 `XXXXXXX-XXXXXXX-…` |

> 说明：StorPool 自有 `.ets` / `.py` / `.sh` 代码中**没有** TODO/FIXME 注释；3 条真实 TODO 全部位于 vendor 入库的 bep-protocol 包（syncthing-rust v3.0.5），属上游 BEP 协议扩展待办，与 H0b–H4 验证链路无直接关联。

---

## 二、常量过期（1 条，✅ 已修复）

| # | 文件:行号 | 当前值 | 应为 | 影响 |
|---|-----------|--------|------|------|
| 4 | `e2e/e2e.py:63` | `SELFTEST_CASES = 40` | `40` | **✅ 已修复**（A-12 `343ffa3` / 合并 `2260d25`）：当前值 40，与 selftest 40 条一致，`passed == SELFTEST_CASES` 判定成立，http 阶段自检不再误报 FAIL（见下） |

- 使用点：`e2e/e2e.py:225` `ok = p.returncode == 0 and failed == 0 and passed == SELFTEST_CASES`，以及 `:226` 的汇报文案 `协议层自检（selftest.py {SELFTEST_CASES} 用例）`。
- 实测（2027-01-02，Python 3.12.10）：`python mock-control-plane/selftest.py 8765` → `结果：40 passed, 0 failed`；A-12 修复后 `python e2e/e2e.py --phase http` → `2 passed / 0 failed`，exit=0（`[✅ PASS] 协议层自检（selftest.py 40 用例）`）；`python tools/contract_check.py` → `汇总: 34 PASS / 0 FAIL / 34 TOTAL`。
- 用例数核对：`mock-control-plane/selftest.py` 中 `check(` 调用共 40 处（其中 1–27 为 A-11 之前的既有用例，含 register 负例 3 条：缺 deviceName / 缺 platform / 空 deviceName；28–40 为 A-11 新增）。
- **✅ 已修复（历史：round 11）**：`e2e/e2e.py:63` 曾改为 `SELFTEST_CASES = 27`（修复提交 `9bce11b`，`--no-ff` 合并提交 `9294483`）；`--phase http` 退出码亦一并修正（详见第 8 节）。
- **✅ 已修复（2027-01-02，A-12 `343ffa3` / 合并 `2260d25`）**：`e2e/e2e.py:63` 的 `SELFTEST_CASES` 已由 27 同步为 **40**（并同步 4 处文案/注释：模块说明 `e2e/e2e.py:6`、基准注释 `:62`、常量 `:63`、阶段 http 注释 `:205`），判定式 `passed == SELFTEST_CASES`（`e2e/e2e.py:225`）成立。验收：`python e2e/e2e.py --phase http` → `2 passed / 0 failed`、退出码 0；`python tools/contract_check.py` → `汇总: 34 PASS / 0 FAIL / 34 TOTAL`。本项**已闭环，不再算未闭环项**。
- 历史（round 12 复核，A-12 修复前）：A-11（`1a65fb3`，合并 `70373cb`）把 `mock-control-plane/selftest.py` 用例由 27 条扩到 40 条（`check(` 调用 40 处，新增 13 条：heartbeat 正例/负例、`/data` 401 错误体、全量不带 `deleted`、回退后旧游标增量、增量只返 `version>since`、墓碑绑定推进版本、`since` 非整数→400、`delete` 缺 id/非整数→400、`rollback` 缺 version/非整数→400、`/data` 404/400 错误体含 `serverTime`），当时 `SELFTEST_CASES` 仍为 27，判定式不成立，实测 `python e2e/e2e.py --phase http` → `1 passed / 1 failed`（`[❌ FAIL] 协议层自检（selftest.py 27 用例）— 结果：40 passed, 0 failed`），退出码 1（C-11 为文档同步任务，未改代码）。

---

## 三、Rust NAPI 边界 `.unwrap()`（5 处，其中 3 处真实边界，✅ #6/#7/#8 已加固）

> 来源: `git grep -n '\.unwrap()' -- rust/storpool-napi/src/lib.rs`

| # | 文件:行号 | 调用 | 性质 | 风险 |
|---|-----------|------|------|------|
| 5 | `rust/storpool-napi/src/lib.rs:138` | `CString::new(s).unwrap_or_else(\|_\| CString::new("<invalid utf8>").unwrap())` | 回退分支内对**字面量** `unwrap` | 极低 — 字面量不含 NUL，不可能 panic |
| 6 | `rust/storpool-napi/src/lib.rs:191` | `CString::new(name).unwrap()`（`export_fn`） | 真实边界 | 低 — 调用点仅 `lib.rs:503-508` 的 6 个静态字面量函数名；**✅ 已加固**（见下注） |
| 7 | `rust/storpool-napi/src/lib.rs:204` | `CString::new(key).unwrap()`（`set_str`） | 真实边界 | 低 — 调用点 `lib.rs:346-348`，均为字面量 key；**✅ 已加固**（见下注） |
| 8 | `rust/storpool-napi/src/lib.rs:211` | `CString::new(key).unwrap()`（`set_i64`） | 真实边界 | 低 — 调用点 `lib.rs:349-350, 490-492`，均为字面量 key；**✅ 已加固**（见下注） |
| 9 | `rust/storpool-napi/src/lib.rs:270` | `CString::new(msg).unwrap_or_else(\|_\| CString::new("error").unwrap())` | 回退分支内对**字面量** `unwrap` | 极低；回退文案 `"error"` 语义偏粗 |

**说明**：panic 触发条件（字符串含内部 NUL）在当前调用点全部为编译期字面量，实际不可达；但作为 Native 边界，建议统一改为返回 NAPI Error / `napi_throw_error`，避免未来动态字符串入参时 `.so` 崩溃。

- **✅ #6/#7/#8 已加固（2027-01-02）**：修复提交 `4b5f737`，合并提交 `8cdf19f`（现 `origin/main` HEAD 祖先）。`export_fn`（`:191`）、`set_str` key（`:204`）、`set_i64` key（`:211`）三处 `CString::new().unwrap()` 全部改为 `cstr_or_throw`（内部 `napi_throw_error` 错误路径，不 panic）。#5（`:138`）与 #9（`:270`）为字面量回退分支内的 `unwrap()`，保留不变，风险标注不变。

---

## 四、KNOWN_ISSUES 未完成项（`rust/vendor/bep-protocol/KNOWN_ISSUES.md`）

> 该文件自述 `STATUS: UNVERIFIED - Agent-A Delivery`，全部条目不阻塞 H0b–H4 验证链路。

### 4.1 协议实现状态（UNVERIFIED）

| # | 风险项 | 判定文件 | 说明 |
|---|--------|----------|------|
| K1 | 未与真实 Syncthing 设备对接 | 全部 bep-protocol | 仅单元/roundtrip 测试 |
| K2 | 协议合规性未验证 | `messages/mod.rs` | Wire format / XDR / 字段顺序未对 BEP spec |
| K3 | TLS 证书处理宽松（accepts any cert，`dangerous()`） | `handshake.rs` | 与 BEP 设计一致，但需评审 |
| K4 | 消息编解码未对 BEP 验证 | `messages/mod.rs` | 自定义编码近似 protobuf |
| K5 | 错误处理可能不完整 | 全部模块 | KNOWN_ISSUES 原文列于 General Status |

### 4.2 缺少的 BEP v1 必备能力（7 项；K7/K8/K9/K10/K11/K12 已实现（2027-01-02，见下注），其余 1 项 `[ ]`：K6 LZ4 未实现）

| # | 功能 | 判定文件 |
|---|------|----------|
| K6 | LZ4 压缩（见第 5 节：文档自相矛盾，实际未实现） | 无 `codec.rs`（见 5.1） |
| K7 | 消息流水线 Message Pipelining —— **✅ 已实现**（见下注） | `connection.rs` |
| K8 | 请求/响应正确匹配 —— **✅ 已实现**（见下注） | `connection.rs` |
| K9 | Ping/Pong 保活 —— **✅ 已实现**（见下注） | `connection.rs` |
| K10 | ClusterConfig 完整交换 —— **✅ 已实现**（见下注） | `handshake.rs` |
| K11 | 协议版本协商 —— **✅ 已实现**（见下注） | `messages/mod.rs` |
| K12 | 连接状态管理整合 —— **✅ 已实现**（见下注） | `connection.rs` |

> **K8/K9 已实现**（提交 `dd02936`，合并 `20b335e`，2027-01-02 入 main）：K8 用 `PendingRegistry`（`connection.rs:81`）按消息 id 挂接 oneshot 等待者，请求完成 / `send_request` 超时 / 连接断开（close+Drop）时清理条目，杜绝串包与泄漏；K9 入站 Ping 自动回同 id Pong（新增 `MessageType::Pong = 8`，`messages/mod.rs:85`），出站 `send_ping`（`connection.rs:510`）/ `keepalive`（`:633`）/ `is_keepalive_expired`（`:643`），默认 10s 响应超时 / 30s 保活间隔；另新增 `Ping{id}` 载荷与帧头 `encode_header`/`decode_header`（`messages/mod.rs:410/:419`）。bep-protocol test 现为 46 个（`messages/tests.rs` 12 + `connection.rs` 8 + `handshake.rs` 7 + 流水线/K10/K11 新增 19 个），46 passed。
>
> **K10/K11 已实现**（提交 `83b5016`，合并 `7d01c63`，2027-01-02 入 main）：K10 `ClusterConfig::validate`、`send_cluster_config`/`recv_cluster_config`/`exchange_cluster_config` 位于 `handshake.rs`（`exchange_cluster_config` 先发后收与对端对称），帧长上限受 `MAX_MESSAGE_SIZE` 保护；K11 `SUPPORTED_BEP_VERSIONS`/`check_protocol_version`/`negotiate_protocol_version` 位于 `messages/mod.rs`（`decode_header` 对不受支持版本返回 protocol 错误，不静默放行），版本协商测试位于 `messages/tests.rs`。
>
> **K7 已实现**（提交 `5084b98`，合并 `d58b036`，2027-01-02 入 main）：connection 读写半部拆分（`read_half`/`write_half`，`connection.rs:50-52`），共享 reader 任务按消息 id 经 `PendingRegistry` 派发；`await_pong`/`await_response` 改为纯 oneshot 等待（不抢读字节流）；新增 `take_unconsumed_frame`/`unconsumed_frame_count` 交上层处理业务帧；新增 3 个流水线测试（`connection.rs`）。bep-protocol `#[test]`/`#[tokio::test]` 合计 46 个，46 passed。其余项（LZ4）仍未实现。
>
> **K12 已实现**（提交 `9c3d33c`，合并 `b64726b`，2027-01-02 入 main）：connection state 共享 reader 任务（`ConnectionState`）；断链与速率限制违规自动置 `Disconnected`；`is_hello_complete` 与 `remote_hello` 保持一致；终态 `send_ping`/`send_request` 快速失败返回错误；7 个测试（`connection.rs`）。bep-protocol `#[test]`/`#[tokio::test]` 合计 58 个，58 passed（27 + K7/K10/K11 +19 + K12/K17 +7 + K16 +5）。

### 4.3 性能优化（3 项，均 `[ ]`）

| # | 项 | 判定 |
|---|-----|------|
| K13 | Zero-copy decoding | `[ ]` |
| K14 | Buffered I/O | `[ ]` |
| K15 | Connection pooling | `[ ]` |

### 4.4 安全加固（3 项；K16/K17/K18 已实现，全部闭环）

| # | 项 | 判定 |
|---|-----|------|
| K16 | 证书固定（certificate pinning） —— **✅ 已实现**（见下注） | `[x]` |
| K17 | 速率限制（DoS 面） —— **✅ 已实现**（见下注） | `[x]` |
| K18 | 消息大小上限 —— **✅ 已实现**（见下注） | `[x]` |

> **K18 已实现**：`MAX_MESSAGE_SIZE = 500 KiB`（`messages/mod.rs:471`）在 `read_frame`（`connection.rs:211`）和 `write_frame`（`connection.rs:187`）中生效，超限帧以 protocol 错误拒绝；`send_cluster_config`/`recv_cluster_config`（`handshake.rs:179/:206`）同样受保护。此条在 K7/K10/K11 实现前已存在但未标注；现经核实标 `[x]`。
>
> **K16 已实现**（提交 `ec07ef2`，合并 `8c5d51b`，2027-01-02 入 main）：`CertificatePins` 位于 `handshake.rs`，SHA-256 hex 指纹集（可选 opts-in），空集/未启用时保持 permissive 默认不变；命中放行，未命中返回 `Protocol` 错误（含对端指纹）。5 个测试（`handshake.rs`）。
>
> **K17 已实现**（提交 `9c3d33c`，合并 `b64726b`，2027-01-02 入 main）：`InboundRateLimit` 固定窗口，位于 `connection.rs`，默认 2000 帧/s（可配置）；超限返回 `Protocol` 错误、停 reader 任务、清空 pending 注册表、置 `Disconnected`。7 个测试（`connection.rs`，与 K12 同批）。

### 4.5 测试覆盖（3 项）

| # | 项 | 现状（f934766 静态核对） |
|---|-----|--------------------------|
| K19 | 单元测试 | 58 个 `#[test]`/`#[tokio::test]`：`messages/tests.rs` 12、`connection.rs` 8、`handshake.rs` 7 + K7/K10/K11 新增 19、K12/K17 新增 7、K16 新增 5（`cargo test -p bep-protocol` 58 passed，2027-01-02；round 12 静态复核 `messages/tests.rs` 23 + `connection.rs` 18 + `handshake.rs` 17 = 58） |
| K20 | 集成测试 | **✅ 已补齐**（见下注）：`rust/vendor/bep-protocol/tests/integration_loopback.rs`，9 条 loopback TCP 集成用例 |
| K21 | Syncthing 兼容性测试 | 缺失（需真实对端） |

> **K20 已补齐**（提交 `81f7c5a`，合并 `219e3dc`，round 12 入 main）：新增 `rust/vendor/bep-protocol/tests/integration_loopback.rs`（648 行，9 条 `#[tokio::test]`），用本机 loopback TCP 驱动真实握手与帧收发，覆盖 ① Hello 交换（`test_connect_exchanges_hello_over_loopback_tcp`）② Ping/Pong 双向（`test_accept_serves_bidirectional_ping_pong_over_loopback_tcp`）③ 旧 magic 拒绝（`test_connect_rejects_old_protocol_magic` / `test_connect_rejects_unexpected_magic`）④ 乱序流水线按 id 匹配（`test_pipelined_requests_match_by_id_out_of_order`）⑤ 流水线超时隔离（`test_pipeline_timeout_is_isolated_over_tcp`）⑥ ClusterConfig 帧缓冲交上层（`test_cluster_config_frame_is_buffered_for_upper_layer`）⑦ ClusterConfig 往返与校验负例（`test_cluster_config_roundtrip_and_validation_negatives`）⑧ K17 限速洪泛触发共享 reader（`test_inbound_rate_limit_flood_trips_shared_reader`）。合并后 `cargo test -p bep-protocol` = 58 单元 + 9 集成 = 67 passed，0 failed。真实 Syncthing 对端兼容性（K21）仍缺。

---

## 五、文档内部不一致（4 条）

> 均为 `rust/vendor/bep-protocol/KNOWN_ISSUES.md` 与仓库实际文件树/源码的冲突，已按 f934766 逐条核对。

| # | 位置 | 冲突 | 事实 |
|---|------|------|------|
| 10 | `KNOWN_ISSUES.md:27-33` | 描述 `codec.rs` 模块状态（"Custom binary encoding…No compression support"，`:31`） | **仓库无 `src/codec.rs`**。该包实际文件：`src/{connection,handshake,lib}.rs`、`src/messages/{conversions,mod,tests}.rs` |
| 11 | `KNOWN_ISSUES.md:57` vs `:111` | Missing Features 列 `[ ] LZ4 Compression`，TODO List 却标 `[x] Add LZ4 compression support — write side compression added in syncthing-net connection I/O (2026-06-02)` | 本仓 `rust/vendor/` 只有 `bep-protocol` 与 `syncthing-core`，**无 syncthing-net**；全仓 `lz4` 仅命中 `messages/mod.rs:86` 的枚举 `MessageCompression::Lz4 = 1` 与 `messages/mod.rs:319` 的 `Compression` 枚举定义，无任何压缩实现代码。结论：**该 `[x]` 在当前仓库不成立** |
| 12 | `KNOWN_ISSUES.md:86` | `[x] [wire_compat.rs](tests/wire_compat.rs) — 10 protocol conformance tests` | **round 12 更新**：`tests/` 目录已存在（新增 `tests/integration_loopback.rs`，B-11 `81f7c5a`/`219e3dc`），但 `wire_compat.rs` 仍不在树中；单元 `#[test]` 仍为 58 个（见 K19），另有 9 条集成用例（见 K20） |
| 13 | `KNOWN_ISSUES.md:136` | `Last Updated: 2024` | 文件内条目日期为 2026-06-02 / 2026-06-03，时间戳过期 |

---

## 六、ArkTS 侧隐式技术债（静态审查发现，3 条；#14/#15/#16 均已修复，全部闭环）

> `git grep` 正则扫描不到的项，按 `entry/src/main/ets/**` 逐个通道审查（f934766）。

| # | 文件:行号 | 模式 | 风险 |
|---|-----------|------|------|
| 14 | `entry/src/main/ets/viewmodel/StorPoolViewModel.ets:51-84` | `ensureRegistration` 单次尝试，catch 后只写 `注册失败: …`，**无退避重试**；仅当后续心跳拿到 401 才经 `selfHeal` 再入（`:130-132`）。`DeviceIdentity.load()`（`DeviceIdentity.ets:41-49`）无外层 try/catch，`loadTokenFromAsset` 内部 catch 后一律返回 `''`（`:140-146`），首启 Asset 瞬时失败会被当作「未注册」走全新注册 | 首启瞬时 I/O 错误 → 多注册一个设备身份；注册网络失败需用户手动重进页面才恢复 —— **✅ 已修复**（见下注） |
| 15 | `entry/src/main/ets/net/ControlPlaneClient.ets:250-270` | `sessionCache` 按 `baseUrl` 永久缓存，**无失效重建**；`:256` 创建后仅在 `close()`（`:286-290`）移除，而全仓 `.close()` 调用点仅 `NamespaceStore` 的 `rs.close()` 与本函数的 `session.close()`，**`close()` 无任何调用方** | 网络切换 / 服务端重启导致 session 进入坏态时，后续心跳持续失败且不自愈（401 路径依赖能拿到 HTTP 响应）。e2e heal401 全绿不代表此路径被覆盖 —— **✅ 已修复**（见下注） |
| 16 | `entry/src/main/ets/model/NamespaceStore.ets:173-180, 190-197, 205-215` | 4 处 `rs.close()` 均**不在 try/finally 内**，`rowToNode`（`:218-`）或 `getColumnIndex` 抛错时 ResultSet 泄漏；同时 `:45-50` 的 `ALTER TABLE … ADD COLUMN` 用 `catch (_e)` 吞掉全部错误（仅注释假定 duplicate column） | 长时间多轮同步后游标/句柄泄漏；迁移失败被静默 —— **✅ 已修复**（见下注） |

- **✅ #14 已修复（2027-01-02）**：修复提交 `ab96400`，合并提交 `8a392b0`（现 `origin/main` HEAD）。`ensureRegistration` 改为有限次指数退避重试——`REG_MAX_ATTEMPTS = 4`（含首次）、`REG_BASE_BACKOFF_MS = 800` 逐次翻倍、`REG_MAX_BACKOFF_MS = 8000` 上限（`StorPoolViewModel.ets:20-22`），另加销毁标记与并发注册守卫（防止页面销毁后写状态、并发重复注册）；`DeviceIdentity.load` 增加外层异常保护，`loadTokenFromAsset` 仅在 not-found 返回空串、读取失败抛 `Error`，区分「读取失败」与「未注册」，首启 Asset 瞬时失败不再误走全新注册。心跳/401 自愈与冷却逻辑不变。**本项不再算未闭环**（表中行号为 f934766 基线记录，保留作审计线索）。
- **✅ #15 已修复（2027-01-02）**：修复提交 `10fb864`，修正提交 `b0cd7d2`，合并提交 `1fd066b`（现 `origin/main` HEAD）。`ControlPlaneClient` 的 `sessionCache` 在 `fetch` 遇到连接类错误（`TransportException`、`ConnectException`、`TimeoutException`、ECONNRESET/ECONNREFUSED/EPIPE 等）或服务端返回 5xx 时，主动 `close()` 并移除缓存条目，迫使下一轮惰性重建新 session；401 或 4xx（非连接类错误）不触发失效重建，保留 401 自愈路径。关键文件 `entry/src/main/ets/net/ControlPlaneClient.ets`。验收：`bash build.sh --hap` 成功；device e2e 28 passed / 0 failed / 1 skipped；http 2 passed / 0 failed；contract 27 PASS / 0 FAIL。
- **✅ #16 已修复（2027-01-02）**：修复提交 `10fb864`，修正提交 `b0cd7d2`，合并提交 `1fd066b`（现 `origin/main` HEAD）。`NamespaceStore` 的 4 处 `rs.close()` 全部改为 `try { ... } finally { rs.close() }` 包裹，确保异常路径下 ResultSet 不泄漏；`sha256` 列迁移逻辑改为先 `PRAGMA table_info` 探测列是否存在，再决定是否执行 `ALTER TABLE … ADD COLUMN sha256`——鸿蒙 relationalStore 将 duplicate column 错误包装成通用文案（非 duplicate column 字样），无法按错误文案甄别，`PRAGMA table_info` 探测方案消除此差异。关键文件 `entry/src/main/ets/model/NamespaceStore.ets`。验收同上。

**旧版清单已作废的条目（勿再引用）**：

- 旧 DEBT（小布 `bnd/debt`，基线 a1e354e）称 `SELFTEST_CASES = 18`；main 上其后经 `6267162`（18→24）、`9bce11b`（24→27）、A-12 `343ffa3`（27→40）逐步对齐 selftest（**历史记录，勿再引用**）。
- 旧 DEBT 称 `NamespaceStore`「upsert 无事务包裹」——现 `applyChanges`（`:86-123`）与 `resetAll`（`:129-162`）均已有 `beginTransaction/commit/rollBack`，**该条已不成立**。

---

## 七、统计汇总

| 类别 | 数量 |
|------|------|
| 代码级 TODO（真实） | 3 |
| 误报（XXXX 注释，不计入） | 2 |
| 常量过期 | 1 |
| Rust NAPI `.unwrap()` 边界点 | 5（真实边界 3 + 字面量回退 2） |
| KNOWN_ISSUES 条目（4.1–4.5） | 21（协议状态 5 + BEP v1 必备 7 + 性能 3 + 安全 3 + 测试覆盖 3） |
| KNOWN_ISSUES 文档不一致 | 4 |
| ArkTS 隐式技术债 | 3（#14 已于 `ab96400` 修复，#15/#16 已于 `10fb864`/`b0cd7d2` 修复，合并 `1fd066b`，全部闭环） |
| **登记项合计（不含 2 条误报）** | **37** |

> 统计口径：一行为一项；「登记项合计」= 3 + 1 + 5 + 21 + 4 + 3 = 37（登记口径，修复后条目仍保留供审计）。其中需要改代码的项：**全部 3 条 ArkTS 隐式技术债（#14/#15/#16）均已修复并合入 main**；#14 于 `ab96400` 修复（合并 `8a392b0`），#15/#16 于 `10fb864`/`b0cd7d2` 修复（合并 `1fd066b`）；NAPI unwrap 3 处真实边界（#6/#7/#8）已于 `4b5f737` 加固（合并 `8cdf19f`），改为 `cstr_or_throw` + `napi_throw_error` 错误路径，不 panic；原「常量过期」1 项已于 `9bce11b` 修复（合并 `9294483`，24→27），并由 A-12 `343ffa3`（合并 `2260d25`）同步为 40（与 selftest 40 条一致），不再计入待改；需要改代码项降为 0（其余为 vendor 上游待办、边界加固建议与文档修正）。

---

## 八、验证命令

```bash
# 重新扫描全仓 TODO/FIXME（排除 md 文档）
git grep -n -I -E 'TODO|FIXME|UNVERIFIED|HACK|XXX|WORKAROUND|TBD' origin/main -- ':!*.md'

# 核对 SELFTEST_CASES 与 selftest 实际用例数
git grep -n 'SELFTEST_CASES' -- e2e/e2e.py
git grep -c 'check(' -- mock-control-plane/selftest.py

# 核对 Rust NAPI unwrap
git grep -n '\.unwrap()' -- rust/storpool-napi/src/lib.rs

# 核对 bep-protocol 单元测试数量（静态）
git grep -c '#\[test\]' -- rust/vendor/bep-protocol

# 核对 bep-protocol 集成测试数量（静态）
git grep -c '#\[tokio::test\]' -- rust/vendor/bep-protocol/tests/integration_loopback.rs

# 核对文档引用的文件是否存在
git ls-tree -r --name-only origin/main -- rust/vendor/bep-protocol
```

**实测记录（2027-01-02，本机 Python 3.12.10）**：

- round 12 后实测（A-11 `1a65fb3` / 合并 `70373cb` 已入 main）：`python mock-control-plane/selftest.py 8765` → `结果：40 passed, 0 failed`（用例数 27 → 40，新增 13 条参数校验/错误体/字段语义用例）
- round 12 后实测：`python tools/contract_check.py` → `汇总: 34 PASS / 0 FAIL / 34 TOTAL`（用例数 27 → 34）
- A-12 修复后实测（2027-01-02，修复提交 `343ffa3` / 合并 `2260d25`）：`python e2e/e2e.py --phase http` → `2 passed / 0 failed`，退出码 0（`[✅ PASS] 协议层自检（selftest.py 40 用例）— 结果：40 passed, 0 failed`）—— `e2e/e2e.py:63` 的 `SELFTEST_CASES` 已随 selftest 40 条同步为 40（见第二节第 4 条）
- 历史（round 12 口径，A-12 修复前）：`python e2e/e2e.py --phase http` → exit=1，`1 passed / 1 failed`（`[❌ FAIL] 协议层自检（selftest.py 27 用例）— 结果：40 passed, 0 failed`）
- 历史（round 11 口径）：`python mock-control-plane/selftest.py 18877` → `结果：27 passed, 0 failed`
- 历史（round 11 口径）：`python e2e/e2e.py --phase http` → exit=0，`2 passed / 0 failed`（`9bce11b` 修正 `SELFTEST_CASES = 27` 及 `main()` 退出码口径后；修复前为 exit=1）
- 历史（round 11 口径）：`python tools/contract_check.py` → `汇总: 27 PASS / 0 FAIL / 27 TOTAL`
  （B-3 合并入 main 后由 15 条扩到 25 条：新增 `POST /admin/namespace/add-file` 6 条、`/data/{nodeId}` 的 416/400/404 与三处 401 错误体结构校验；
  随后又移植了未合并分支 `feat/contract-protocol-cases` 的 2 条断言：开放 Range `bytes=0-` 到文件尾、sha256/ETag 与 `/namespace` 元数据交叉核对 → 27 条）

---

## 九、非债务的已知差异（有意为之，不计入统计）

- **`POST /admin/namespace/add-file` 不在 `docs/openapi.yaml` 中**：该端点只在
  `mock-control-plane/server.py` 实现，供契约测试注入节点用（参数 `name`/`size`/
  `parentId`/`sha256Override`）。**故意不纳入生产契约**——Go 控制面无须实现。
  `docs/openapi.yaml` 的 `info.description` 与 `tools/contract_check.py` 头部注释
  均已标注；`contract_check.py` 末尾仍以「mock 约定端点」固定用例校验其行为（6 条）。

- **Windows 模拟器环境的坑（环境类，非代码债）**：Hyper-V 开启后 WinNAT 会把
  8703–8902 列为排除端口，hdc 默认 8710 与 mock server 的 8765 都绑不上；
  解法（换端口/停止 winnat/开 SVM 等）已记入 `e2e/release_check.md` §5.1。
- **`devecocli emulator list` 找不到本机已部署的 `StorPoolPhone`**：`Emulator.exe -list`
  能看到。导致 `e2e/e2e.py` 的自动拉起模拟器失败，需手动起实例并 `hdc tconn`。
  属于工具链差异，未改代码（若要兼容需在 `try_start_emulator()` 里加回退）。
