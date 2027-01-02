# 任务台账（TASKS）

- 生成：B-2（羲和），初始基线 `main` = `f934766`（2026-12-22）
- 更新：B/C 六个分支合并入 main 后同步于 `main` = `94c0cb1`（2027-01-02，共 59 个提交，含合并提交）
- 更新：round 8 合入后同步于 `main` = `8a392b0`（2027-01-02，C-7：新增 A-4 `20b335e`/`dd02936`、B-7 `8a392b0`/`ab96400`）
- 更新：round 9 合入后同步于 `main` = `d81140f`（2027-01-02，C-8：新增 A-8 `1fd066b`/`10fb864`/`b0cd7d2`、B-8 `8cdf19f`/`4b5f737`）
- 更新：round 10 合入后同步于 `main` = `d58b036`（2027-01-02，C-9：新增 A-9 `7d01c63`/`83b5016`、B-9 `d58b036`/`5084b98`、C-8 `82c6624`/`308c569`）
- 更新：round 11 合入后同步于 `main` = `ab64b32`（2027-01-02，C-10：新增 A-10 `8c5d51b`/`ec07ef2`、B-10 `b64726b`/`9c3d33c`、同步 C-9 `ab64b32`/`85f7536`）
- 更新：round 12 合入后同步于 `main` = `8162354`（2027-01-02，C-11：新增 A-11 `1a65fb3`/`70373cb`、B-11 `81f7c5a`/`219e3dc`）
- 更新：A-12 合入后同步于 `main` = `2260d25`（2027-01-02，C-12：新增 A-12 `343ffa3`/`2260d25`）
- 证据来源：`git log --oneline origin/main` + `git show --name-only` + `git merge-base --is-ancestor`
- 规则：**只列 git 可证实的落地项**；任务号只在提交信息或受版本控制的文件里出现过才算有定义；缺号标「无定义（待裁决）」，**不臆造任务内容**。
- 复现命令：

```bash
git log --format='%h %ad %s' --date=short origin/main
grep -rn "P0-1\|P1-7\|P2-3" --include='*.py' --include='*.ets' --include='*.md' --include='*.sh' .
```

---

## 1. 已落地（有 commit + 文件证据）

| 任务 | 内容（取自 commit subject/body） | 主提交 | 关键文件 | 状态 |
|---|---|---|---|---|
| P0-1 | 增量同步 tombstone 删除语义 + 游标回退保护 | `fd72cb2` | `entry/src/main/ets/model/NamespaceStore.ets`、`entry/src/main/ets/net/ControlPlaneClient.ets` | 已入 main |
| P0-1a | 节点墓碑（级联子树：`parentId` 链 BFS 收集后代） | `fd72cb2` | `mock-control-plane/server.py:72`（注释） | 已入 main |
| P0-1b | 版本回退全量重拉修正（增量空响应勿误清库） | `2640863` | `entry/src/main/ets/components/NamespaceBrowser.ets`、`NamespaceStore.ets` | 已入 main |
| P0-2 | 401 自愈：清身份 → 重注册 + 30s 冷却 | `fd72cb2`（业务面）/ `98aa5b3`（e2e 设备层用例） | `entry/src/main/ets/model/DeviceIdentity.ets`、`e2e/heal401.py`、`e2e/e2e.py` | 已入 main |
| P0-3 | 保活合规（后台保活） | `c7b1105` | `entry/src/main/ets/model/BackgroundKeeper.ets` | 已入 main |
| P0-4 | token Asset 加密存储 | `4c2f23c` | `entry/src/main/ets/model/DeviceIdentity.ets`，同提交含 `build.sh` | 已入 main |
| P1-1 | e2e 脚本化：完整 e2e 流程 + HAP 安装/uitest 验证（20 用例全绿） | `b8069a6`、`909481a` | `e2e/e2e.py`、`e2e/hapctl.py` | 已入 main |
| P1-2 | `build.sh` 双 ABI 编译自动化 | `4c2f23c`、`598c304`（多机可移植性） | `build.sh` | 已入 main |
| P1-3 | Rust 自包含：`bep-protocol` + `syncthing-core` vendor 入库 | `e049bbb` | `rust/Cargo.toml`、`rust/vendor/bep-protocol/**`、`rust/vendor/syncthing-core/**`（23 个文件） | 已入 main |
| P1-4 | NAPI async/buffer 基建 | `c7b1105` | `rust/storpool-napi/src/lib.rs`、`entry/src/main/ets/model/StorPoolNapi.ets` | 已入 main |
| P1-6 | OpenAPI 契约文档（控制面 API 单一事实源） | `7474f88` | `docs/openapi.yaml` | 已入 main |
| P1-7 | `Index.ets` 拆分（473 行 → 68 行装配壳）+ 拆分后遗症修复（V1 状态传递） | `1904fc9`、`3957a6d` | `entry/src/main/ets/pages/Index.ets`、`common/{Format,Theme,UiKit}.ets`、`sections/*.ets` | 已入 main |
| P1-8 | `rcp.Session` 重构与生命周期修复（`http.createHttp` → 连接复用，模块级 `Map<baseUrl,Session>` 缓存） | `d573559`、`07c71a8` | `entry/src/main/ets/net/ControlPlaneClient.ets` | 已入 main |
| P1-9 | debug/release 配置清理（release 启用混淆）+ release `.so` 入库（双 ABI strip） | `25041ba`、`3938ce3` | `entry/build-profile.json5`、`entry/obfuscation-rules.txt`、`entry/libs/*/libstorpool_napi.so` | 已入 main |
| P1-10 | Range/sha 防御（纯函数校验 + `DownloadError` 分类） | `cf19cc3` | `entry/src/main/ets/net/ControlPlaneClient.ets` | 已入 main |
| P1-13 | 长稳 soak：rcp Session 缓存无泄漏运行期证明 | `6287589`（`e2e/soak.py` 586 行）、`e472a5a`（P2-6 扩展） | `e2e/soak.py` | 已入 main |
| P2-2 | `build.sh --check` 子命令：契约一致性检查 + 退出码透传 | `10e7424` | `build.sh`（调用 `tools/contract_check.py`） | 已入 main |
| P2-3 | 下载编排状态机 `DownloadCoordinator` + 接线到 H4 分片路径 | `4b11ab3`、`453a1dc` | `entry/src/main/ets/net/DownloadCoordinator.ets`、`ChunkedDownloader.ets` | 已入 main |
| P2-6 | arkts 观察项深挖：判定门参数化 + 静置阶段 + 三 run 定性 `warmup_converged` | `e472a5a` | `e2e/soak.py` | 已入 main |
| P2-7 | release 构建全链路验证规程（clean 构建/双 ABI 核验/三场景 e2e） | `eaaf46a` | `e2e/release_check.md` | 已入 main |
| P2-8 | heal401 锚定审计（`wait_for` 存在性等待安全前提注记；结论：无隐患，不改断言） | `fa5c176` | `e2e/e2e.py` | 已入 main |
| P2-5（移植） | `build.sh --doctor` 三机环境自诊断（移植 `5dd2d65` 的 `doctor()`，该分支不合并） | `2fb0cf1` | `build.sh` | 已入 main |
| P2-4（移植） | 契约用例 25 → 27：开放 Range 到文件尾、sha256/ETag 与 `/namespace` 交叉核对（移植 `904d692` 的 2 条断言，该分支不合并） | `325ede2` | `tools/contract_check.py` | 已入 main |
| A-3 | A-3 回归修复（SELFTEST_CASES 24→27 + --phase http 退出码） | `9bce11b`（合并 `9294483`） | `e2e/e2e.py` | 已入 main |
| A-4 | bep-protocol K8 请求/响应匹配表（`PendingRegistry`：id→oneshot 等待者，完成/超时/断连清理）+ K9 Ping/Pong 保活（入站 Ping 自动回同 id Pong，`send_ping`/`keepalive`/`is_keepalive_expired`，默认 10s 超时/30s 间隔；新增 `Ping{id}` 载荷、`MessageType::Pong=8`、帧头 `encode_header`/`decode_header`） | `dd02936`（合并 `20b335e`） | `rust/vendor/bep-protocol/src/connection.rs`、`handshake.rs`、`messages/mod.rs`、`messages/tests.rs` | 已入 main（bep 单测 27 passed） |
| B-7 | DEBT §六 #14 修复：`ensureRegistration` 有限次指数退避重试（最多 4 次含首次、base 800ms 翻倍、上限 8s）+ 销毁标记/并发注册守卫；`DeviceIdentity.load` 外层异常保护，`loadTokenFromAsset` 仅 not-found 返回空串、读取失败抛 Error，区分「读取失败」与「未注册」 | `ab96400`（合并 `8a392b0`） | `entry/src/main/ets/viewmodel/StorPoolViewModel.ets`、`entry/src/main/ets/model/DeviceIdentity.ets` | 已入 main |
| A-8 | DEBT §六 #15/#16 修复：#15 `ControlPlaneClient` 的 `sessionCache` 在 fetch 连接类错误（TransportException/ConnectException/TimeoutException/ECONNRESET 等）或 5xx 时 close 并移除缓存条目，401/4xx 不触发；#16 `NamespaceStore` 4 处 `rs.close` 改 try/finally + sha256 迁移改为 `PRAGMA table_info` 探测列后再决定是否 ALTER（鸿蒙 relationalStore 将 duplicate column 包装成通用文案，不能按错误文案甄别） | `10fb864`/`b0cd7d2`（合并 `1fd066b`） | `entry/src/main/ets/net/ControlPlaneClient.ets`、`entry/src/main/ets/model/NamespaceStore.ets` | 已入 main |
| B-8 | DEBT §三 #6/#7/#8 NAPI unwrap 边界加固：`export_fn` name、`set_str` key、`set_i64` key 三处 `CString::new().unwrap()` 改为 `cstr_or_throw`（`napi_throw_error` 错误路径，不 panic）；#5/#9 字面量回退保留 | `4b5f737`（合并 `8cdf19f`） | `rust/storpool-napi/src/lib.rs` | 已入 main |
| A-9 | bep-protocol K10 ClusterConfig 校验/交换（`ClusterConfig::validate`、`send_cluster_config`/`recv_cluster_config`/`exchange_cluster_config`，`handshake.rs`；帧长上限受 `MAX_MESSAGE_SIZE` 保护）+ K11 协议版本协商（`SUPPORTED_BEP_VERSIONS`/`check_protocol_version`/`negotiate_protocol_version`，`messages/mod.rs`；`decode_header` 拒绝不支持版本） | `83b5016`（合并 `7d01c63`） | `rust/vendor/bep-protocol/src/handshake.rs`、`messages/mod.rs`、`messages/tests.rs` | 已入 main（bep 单测 46 passed） |
| B-9 | bep-protocol K7 消息流水线（connection 读写半部拆分 `read_half`/`write_half`，共享 reader 按消息 id 派发，`await_pong`/`await_response` 改纯 oneshot 等待；新增 `take_unconsumed_frame`/`unconsumed_frame_count`；3 个流水线测试） | `5084b98`（合并 `d58b036`） | `rust/vendor/bep-protocol/src/connection.rs` | 已入 main（bep 单测 46 passed） |
| A-10 | bep-protocol K16 证书固定（`CertificatePins` SHA-256 hex 指纹集，可选 opts-in；空集/未启用保持 permissive 默认；命中放行，未命中返回带指纹 `Protocol` 错误） | `ec07ef2`（合并 `8c5d51b`） | `rust/vendor/bep-protocol/src/handshake.rs` | 已入 main（5 个测试，合并后 cargo test 51 passed） |
| B-10 | bep-protocol K12 连接状态管理整合（state 共享 reader，断链/限速置 `Disconnected`，`is_hello_complete` 与 `remote_hello` 一致，终态 `send_ping`/`send_request` 快速失败）+ K17 入站帧速率限制（`InboundRateLimit` 固定窗口，默认 2000 帧/s 可配置；超限返回 `Protocol` 错误/停 reader/清 pending/置 `Disconnected`） | `9c3d33c`（合并 `b64726b`） | `rust/vendor/bep-protocol/src/connection.rs` | 已入 main（7 个测试，合并后 cargo test 58 passed） |
| A-11 | mock/openapi 契约对齐：`since`/`id`/`version` 等 openapi 声明为 integer 的参数缺失或非整数（bool/float/字符串）→ 400 + ErrorResponse（不再隐式 `id=0`→404、不再隐式回退 v0、服务不崩连接）；`/data` 404/400 错误体补 `serverTime`；`docs/openapi.yaml` 补 `security: []`、`required: [version]` 等定义 | `1a65fb3`（合并 `70373cb`） | `mock-control-plane/server.py`、`mock-control-plane/selftest.py`、`tools/contract_check.py`、`docs/openapi.yaml` | 已入 main（selftest 40 passed / contract 34 PASS） |
| B-11 | bep-protocol K20 集成测试：loopback TCP 端到端 9 条集成用例（Hello 交换、Ping/Pong、乱序流水线匹配、流水线超时隔离、ClusterConfig 帧缓冲与校验负例、K17 限速触发） | `81f7c5a`（合并 `219e3dc`） | `rust/vendor/bep-protocol/tests/integration_loopback.rs` | 已入 main（bep 58 单元 + 9 集成 = 67 passed） |
| A-12 | e2e `SELFTEST_CASES` 27→40：同步 selftest 40 条基准（并同步 4 处文案/注释：模块说明 `e2e/e2e.py:6`、基准注释 `:62`、常量 `:63`、阶段 http 注释 `:205`） | `343ffa3`（合并 `2260d25`） | `e2e/e2e.py` | 已入 main（http 2 passed / 0 failed、exit=0；contract 34 PASS / 0 FAIL） |

补充（无任务号，但属于同一批提交，供核对）：`8c02ad2`（NAPI sha256 0 字节 ArrayBuffer UB）、`c076a59`（ArkTS `throw err` → `throw new Error()`）、`b8fa9d1`（mock register 必填校验 `required=[deviceName, platform]`）、`a1e354e`（H4 边界用例入库，selftest 用例 19–24）、`6267162`（`SELFTEST_CASES` 18→24）、`2640863`（P0-1b 收敛补丁 + NamespaceStore sha256 列迁移）。

## 2. 无定义 / 待裁决（仓库内查无任务内容）

以下编号只出现在**任务指令或注释里**，`origin/main` 的提交信息与受版本控制文件均无对应任务定义或落地证据，按「无定义（待裁决）」记录：

| 任务号 | 现状证据 | 判定 |
|---|---|---|
| P1-5 | `git log --all` 0 命中；受控文件 0 命中 | 无定义（待裁决） |
| P1-11 | 仅 `e2e/soak.py:13` 文档字符串提到「任务指令要求先闭环 P1-11 再跑本脚本」，无定义与落地 | 无定义（待裁决） |
| P1-12 | `git log --all` 0 命中；受控文件 0 命中 | 无定义（待裁决） |
| P2-1 | `git log --all` 0 命中；受控文件 0 命中 | 无定义（待裁决） |
| P2-4 | 仅未合并分支 `origin/feat/contract-protocol-cases`（`904d692`，round 6）标题自称 P2-4；**2027-01-02 裁决：不合并**（4 条 selftest 用例 main 已有、其余与 B-3 重叠）；main 仍缺的 2 条断言（开放 Range `bytes=0-` 到文件尾、sha256/ETag 与 `/namespace` 元数据交叉核对）已移植入 `tools/contract_check.py` | 已裁决（不合并，已移植） |
| P2-5 | 仅未合并分支 `origin/feat/build-doctor`（`5dd2d65`，round 6，`build.sh --doctor`）；**2027-01-02 裁决：不合并**（该分支 CRLF、与 main 全文件冲突且会回退 B-1）；`doctor()` 已移植入 main `build.sh` 并修正两处移植缺陷 | 已裁决（不合并，已移植） |
| P2-9 | 仅 `e2e/release_check.md:38` 提到「真机/送审需签名（P2-9 AGC 链路）」；无对应提交与实现 | 无定义（待裁决） |

> 说明：`git log --all` 含所有远端跟踪分支；`P2-4`/`P2-5` 的提交本身不在 `origin/main` 的祖先链上（`git merge-base --is-ancestor` 非 0）。

## 3. 提交一览（`origin/main`，按时间倒序；截至 `2260d25`，本文档提交自身不列入）

```
2260d25 2027-01-02 merge: fix/e2e-selftest-40——A-12 SELFTEST_CASES 27→40 同步（http 2P/0F、contract 34 PASS）
343ffa3 2027-01-02 fix(e2e): SELFTEST_CASES 27→40 同步 A-11 后 selftest 用例扩容
8162354 2027-01-02 merge: docs/round12-sync——C-10 文档同步 round 11
a3625ab 2027-01-02 docs(round12): 同步 round 11 已合入事实（C-10：KNOWN_ISSUES K12/K16/K17、DEBT、TASKS）
219e3dc 2027-01-02 merge: test/bep-integration——B-11 K20 集成测试（9 条 loopback 集成用例）
81f7c5a 2027-01-02 test(bep): B-11 K20 集成测试——loopback TCP 9 条集成用例
70373cb 2027-01-02 merge: fix/mock-openapi-alignment——A-11 mock/openapi 契约对齐
1a65fb3 2027-01-02 fix(mock): A-11 mock/openapi 契约对齐——参数校验 400 + openapi.yaml 补齐
ab64b32 2027-01-02 merge: docs/round11-sync——C-9 文档同步 round 10
85f7536 2027-01-02 docs(round11): 同步 round 10 已合入事实（C-9：KNOWN_ISSUES K7/K10/K11/K18、DEBT §4.2/§4.4/K19、TASKS A-9/B-9）
b64726b 2027-01-02 merge: feat/bep-state-ratelimit——B-10 K12 连接状态管理整合 + K17 入站帧速率限制
9c3d33c 2027-01-02 feat(bep): K12 ConnectionState 共享 reader 终态快速失败 + K17 InboundRateLimit 固定窗口
8c5d51b 2027-01-02 merge: feat/bep-cert-pinning——A-10 K16 证书固定
ec07ef2 2027-01-02 feat(bep): K16 CertificatePins SHA-256 hex 指纹集证书固定
d58b036 2027-01-02 merge: feat/bep-pipelining——B-9 K7 消息流水线（connection 读写半部拆分、共享 reader 按 id 派发、oneshot 等待、take_unconsumed_frame）
5084b98 2027-01-02 feat(bep): K7 消息流水线——读写半部拆分 + 共享 reader 任务按 id 派发 + 3 个流水线测试
7d01c63 2027-01-02 merge: feat/bep-clusterconfig-version——A-9 K10 ClusterConfig 校验/交换 + K11 协议版本协商
83b5016 2027-01-02 feat(bep): K10 ClusterConfig 校验/交换（handshake.rs）+ K11 版本协商（decode_header 拒绝不支持版本）
82c6624 2027-01-02 merge: docs/round10-sync——C-8 round 9 文档同步
308c569 2027-01-02 docs(round10): 同步 round 9 已合入事实（DEBT #15/#16、#6-8、TASKS A-8/B-8、KNOWN_ISSUES K8/K9）
d81140f 2027-01-02 merge: docs/round9-sync——round 9 文档同步
6b29701 2027-01-02 docs: round 9 文档同步（DEBT K8/K9、#14、TASKS A-4/B-7、KNOWN_ISSUES）
8cdf19f 2027-01-02 merge: fix/napi-unwrap-boundary——B-8 NAPI unwrap 边界加固
4b5f737 2027-01-02 fix(napi): cstr_or_throw 加固 export_fn/set_str/set_i64
1fd066b 2027-01-02 merge: fix/arkts-session-rs-debt——A-8 DEBT #15/#16 修复
b0cd7d2 2027-01-02 fix(store): NamespaceStore PRAGMA table_info 探测列 + rs.close try/finally
10fb864 2027-01-02 fix(client): ControlPlaneClient sessionCache 失效重建
8a392b0 2027-01-02 merge: fix/registration-backoff——B-7 DEBT #14 注册退避重试 + 身份读取失败保护
ab96400 2027-01-02 fix(registration): 注册失败指数退避重试并区分身份读取失败
20b335e 2027-01-02 merge: feat/bep-ping-pong-matching——A-4 K8 请求/响应匹配表 + K9 Ping/Pong 保活
dd02936 2027-01-02 feat(bep): K9 Ping/Pong 保活 + K8 请求/响应匹配表
9294483 2027-01-02 merge: fix/e2e-selftest-cases-and-http-exit——A-3 回归修复（SELFTEST_CASES 24→27 + --phase http 退出码）
9bce11b 2027-01-02 fix(e2e): SELFTEST_CASES 24→27 并修 --phase http 全过仍 exit=1
325ede2 2027-01-02 test(contract): 补 2 条契约用例（开放 Range 到文件尾、sha256/ETag 元数据交叉核对）
2fb0cf1 2027-01-02 feat(build): 移植三机环境自诊断 --doctor（源自 feat/build-doctor 5dd2d65）
2aafe4e 2027-01-02 docs(tasks): 合并后同步台账与债务清单的实测记录
94c0cb1 2027-01-02 Merge branch 'docs/debt'
806b808 2027-01-02 Merge branch 'docs/release-checklist'
d1ecdfd 2027-01-02 Merge branch 'docs/architecture'
878f981 2027-01-02 Merge branch 'feat/b3-contract-coverage'
b8376f1 2027-01-02 Merge branch 'docs/task-ledger'
ce06008 2027-01-02 Merge branch 'fix/build-hap-node-bootstrap'
64b899e 2027-01-02 test(contract): B-3 契约用例扩到 25 条——补 add-file / Range 416 / 401 错误体
03de9be 2027-01-02 docs(tasks): B-2 新增任务台账 docs/TASKS.md（只列 git 可证实项）
1a1ee2d 2027-01-02 fix(build): B-1 修正 HAP 段 devecocli 参数并补 ensure_node()/ensure_devecocli()
7c82189 2027-01-02 docs: 新增技术债务清单 DEBT.md（C-3，基线 f934766）
56a1b85 2027-01-02 docs: 合并 release_check 规程与回归检查表（C-2，基线 f934766）
b4bfadd 2027-01-02 docs: 按 main@f934766 校正 ARCHITECTURE.md 基线事实
f12e147 2027-01-02 docs: 添加 ARCHITECTURE.md 架构文档
f934766 2026-12-22 fix(download): keep 401 self-heal when chunks come from coordinator
453a1dc 2026-12-22 feat(download): wire DownloadCoordinator into H4 chunk path (P2-3)
cedb8a8 2026-12-22 chore: .security/ 入 .gitignore——CodeArts 本地安全扫描配置非项目内容（工作区卫生）
8c83fab 2026-12-22 merge: feat/e2e-soak——P1-13 长稳 soak（586 行）+ P2-6 arkts 观察项深挖 + P2-7 release 全链路验证规程
427a012 2026-12-22 merge: fix/e2e-heal401-anchor——P2-8 heal401 锚定审计
add7698 2026-12-22 merge: feat/p1-7-index-split——P1-7 Index.ets 拆分（473→68 行装配壳）+ V1 状态传递修复 + P0-1b 版本回退全量重拉修正 + NamespaceStore sha256 列迁移
beb0f81 2026-12-22 merge: feat/download-coordinator——P2-3 下载编排状态机 + P1-10 Range/sha 防御 + P2-2 build.sh --check + register 必填校验（含堆叠链 mock-register-validation ⊂ build-check ⊂ net-range-sha-defense ⊂ download-coordinator）
fa5c176 2026-10-19 docs(e2e): P2-8 heal401 锚定审计——wait_for 存在性等待安全前提注记（结论：无隐患，不改断言逻辑）
eaaf46a 2026-10-19 docs(e2e): P2-7 release 构建全链路验证规程——clean 构建/双ABI核验/三场景 e2e 验收命令级沉淀
e472a5a 2026-10-19 feat(e2e): P2-6 arkts 观察项深挖——判定门参数化 + 静置阶段 + 三 run 定性 warmup_converged
4b11ab3 2026-10-19 feat: 下载编排状态机 DownloadCoordinator——防御原语之上的可复用编排层
6287589 2026-10-19 feat(e2e): P1-13 长稳 soak——rcp Session 缓存无泄漏运行期证明
3957a6d 2026-10-19 fix(ui): P1-7 拆分后遗症修复——V1 状态传递双失效（模拟器冒烟证实）
cf19cc3 2026-10-19 feat: H4 下载路径协议防御增强——Range/sha 校验纯函数 + DownloadError 分类
6267162 2026-10-19 fix(e2e): SELFTEST_CASES 18→24 适配 a1e354e 用例扩充
10e7424 2026-10-19 feat: build.sh --check 子命令——契约一致性检查 + 退出码透传
b8fa9d1 2026-10-19 feat(mock): register 契约必填校验——required=[deviceName, platform]，缺失/空值/非字符串 400
1904fc9 2026-10-19 refactor(ui): P1-7 Index.ets 拆分——473 行上帝组件→68 行装配壳
2640863 2026-10-19 fix(ui): H4 收敛补丁——P0-1b 版本回退全量重拉修正(增量空响应勿误清库) + NamespaceStore sha256 列迁移(upsert/查询/rowToNode 贯通)
a1e354e 2026-10-19 feat(mock): H4 边界用例入库——add-file 注入端点 + selftest 用例 19-24（0B/1B/块±1B/sha 分离/增量注入，A 本机 24/24 全绿）
6ed080b 2026-10-19 merge: feat/contract-check——OpenAPI 契约一致性检查脚本（机器B：edf3564，stdlib-only，14P/1FAIL=契约差异待 A 裁决：mock register 不校验 required）
d38e3a2 2026-10-19 merge: feat/build-sh-portability——build.sh 多机探测（机器B：598c304，DEVECO_HOME 三路径+8.3 短路径+cargo env 注入，运行验证归 C round5）
4972025 2026-10-19 merge: feat/e2e-heal401——P0-2 401 自愈设备层 e2e 用例（机器C：98aa5b3，heal401 场景 11P/1SKIP，--run-slow 冷却 13P，合跑 30P/1SKIP）
8fd157c 2026-10-19 merge: feat/release-napi-so——release .so 入库（机器C：3938ce3，双 ABI strip 后 -33%/-24%，符号三件套 strip 前后双验，替换后 e2e 20/20；实测修正 P1-9 定性：旧入库为 release 未 strip）
51d26f9 2026-10-19 merge: feat/rcp-session——P1-8 rcp Session 生命周期修复（机器B：07c71a8，round4 门禁通过：模块级 Map<baseUrl,Session> 缓存惰性创建，close() 移除语义，JSON.stringify 显式序列化，401 自愈保留）
edf3564 2026-10-19 feat: OpenAPI 契约一致性检查脚本 tools/contract_check.py
598c304 2026-10-19 feat: build.sh 多机可移植性——DEVECO_HOME 三路径探测 + 8.3 短路径 + cargo env 注入
98aa5b3 2026-10-19 feat: P0-2 401 自愈设备层 e2e 用例——heal401 场景补运行期验证空白
07c71a8 2026-10-19 fix: rcp.Session 生命周期——模块级共享缓存 Map<baseUrl,Session> 惰性创建复用
3938ce3 2026-10-19 feat: release .so 入库——P1-9 'debug .so 在产' 实体收尾（双 ABI strip 后产物）
8c02ad2 2026-10-19 fix: NAPI sha256 0 字节 ArrayBuffer UB——from_raw_parts(ptr,0) 对 NULL/悬挂指针不合语义，短路空 Vec
d4a20e6 2026-10-19 merge: feat/build-profile-cleanup——P1-9 debug/release 配置清理（机器C：25041ba）
eb57a42 2026-10-19 merge: feat/rust-selfcontained——P1-3 Rust 自包含（机器C：e049bbb）
25041ba 2026-10-19 P1-9 debug/release 配置清理：release 启用混淆（保守集）
d573559 2026-10-19 P1-8 rcp Session 重构——ControlPlaneClient 从 http.createHttp 改为 rcp.Session 连接复用
e049bbb 2026-10-19 P1-3 Rust 自包含：bep-protocol + syncthing-core vendor 入库
4cbc76c 2026-10-19 merge: feat/p0-4-build——P0-4 Asset 加密 + P1-2 build.sh + P1-6 OpenAPI 契约（机器B：4c2f23c/c076a59/7474f88）
7083162 2026-10-19 merge: feat/e2e-scripts——P1-1 e2e 脚本化（机器C：b8069a6 + 909481a 锁屏自愈）
7474f88 2026-10-19 P1-6 OpenAPI 契约文档——控制面 API 单一事实源
c076a59 2026-10-18 fix: ArkTS throw 限制——throw err 改为 throw new Error()
4c2f23c 2026-10-18 P0-4 token Asset 加密存储 + P1-2 build.sh 双 ABI 编译自动化
909481a 2026-10-18 e2e 健壮性：模拟器锁屏自动唤醒+上滑解锁（幂等）
b8069a6 2026-10-18 P1-1 e2e 脚本化：完整 e2e 流程 + HAP 安装/uitest 验证（20 用例全绿）
c7b1105 2026-10-18 H4 分片传输主链路 + P0-3 保活合规 + P1-4 NAPI async/buffer 基建
fd72cb2 2026-10-17 P0-1/P0-2 修复：增量同步 tombstone 删除语义+游标回退保护、401 自愈（清身份→重注册+30s 冷却）
dc23686 2026-10-17 基线：H0b~H3 现状入库（Rust NAPI 桥 + 设备注册心跳 + 元数据同步 + 后台保活 + mock 控制面 + 双 ABI .so）
```

> 计数口径（`main` @ `2260d25`，阿拾实测）：`git rev-list --count` = 101（全部提交，含合并）；`--first-parent` = 50；`--no-merges` = 64（A-12 新增 1 个 merge + 1 个分支原始提交：2260d25/343ffa3）。
>
> 本节顶部 2 条为 A-12 合入的提交（2027-01-02；2260d25/343ffa3），其后 6 条为 round 12 新增的提交（8162354/a3625ab/219e3dc/81f7c5a/70373cb/1a65fb3），再随后 6 条为 round 11 的提交（ab64b32/85f7536/b64726b/9c3d33c/8c5d51b/ec07ef2），再随后 6 条为 round 10 的 A-9/B-9/C-8 业务链
> （A-12 / round 12 各行 subject 依据任务指令中的提交描述整理，日期按 round 11 之后的同日 2027-01-02 填写；精确原文以 `git log` 为准）
> 合并提交（`Merge branch ...`）按 `--no-ff` 生成，用于保留各分支溯源；分支原始提交（`1a1ee2d`/`03de9be`/`64b899e`/`f12e147`/`b4bfadd`/`56a1b85`/`7c82189`）均可由
> `git merge-base --is-ancestor <sha> origin/main` 验证已入 main。

## 4. 已知未闭环（非任务号，来自提交信息自述）

- `build.sh --hap` 的 devecocli 调用参数与 1.3.0 不符 —— **B-1 已修复并合并入 main**（分支 `fix/build-hap-node-bootstrap`，原始提交 `1a1ee2d`，合并提交 `ce06008`）。
- `build.sh --doctor` 三机自诊断 —— 已从 `origin/feat/build-doctor`（`5dd2d65`）**移植** `doctor()` 入 main 的 `build.sh`（该分支本身不合并）；本机实测 `bash build.sh --doctor` → `4 PASS / 10 INFO / 0 MISS`，报告写 `build/doctor-report.md`。
- 契约负例（Range/sha 面向 mock 加压）—— B-3 已在 `tools/contract_check.py` 补入并合并入 main（原始提交 `64b899e`，合并提交 `878f981`）；原 round 6 分支 `origin/feat/contract-protocol-cases`（`904d692`）**已裁决不合并**，其 2 条独有断言已移植（见 §1），契约用例现 34 条（A-11 后：`python tools/contract_check.py` → `汇总: 34 PASS / 0 FAIL / 34 TOTAL`，2027-01-02）。
- P2-9 签名链路（AGC）—— 仓库内无实现，需账号材料。
