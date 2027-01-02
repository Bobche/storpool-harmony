# Release 构建全链路验证规程 + 回归检查表（P2-7 / C-2）

> **基线**: main @ f934766
> **范围**: 第一部分为 release 全链路验证规程（P2-7，命令级）；第二部分为发版前逐项回归检查表（C-2）。
> **写法**: 每条含 `判定命令` + `预期结果` + `来源`；来源标注 [S]=selftest, [E]=e2e, [H]=heal401, [C]=contract_check, [K]=KNOWN_ISSUES, [D]=doctor。

---

# 第一部分 · Release 全链路验证规程（P2-7，2026-10-19）

> 机器 C 领地文档。首次全链路验证于 round6 完成（代码基线 main@a1e354e），
> 本文档沉淀可复用的命令级规程与已知事实，供后续 release 回归/送审前检查使用。

## 1. 前置条件

- 模拟器在线（`hdc list targets` 有且仅有 `127.0.0.1:5555`）
- `devecocli` 可用（1.3.0+）
- 工作区干净，处于待验证代码基线

## 2. 构建与产物核验

```bash
# 全量干净构建（避免增量缓存干扰首次验证）
devecocli build clean
devecocli build --build-mode release 2>&1 | tee e2e/logs/release_build.log

# 产物（hvigor 不按 buildMode 分目录，debug/release 共用同一路径，后构建覆盖先构建）
#   entry/build/default/outputs/default/entry-default-unsigned.hap

# 双 ABI .so 完整性核验
unzip -l entry/build/default/outputs/default/entry-default-unsigned.hap
#   验证点：libs/arm64-v8a/libstorpool_napi.so 与 libs/x86_64/libstorpool_napi.so 均在列

# 尺寸对比（debug 基线另跑一次 clean+debug 构建）
ls -la entry/build/default/outputs/default/entry-default-unsigned.hap
```

**r6 实测基线**（a1e354e）：release HAP 988,020 B（964.9 KiB）vs debug HAP
1,112,146 B（1086.1 KiB），release 小 121.2 KiB（11.2%）；双 ABI .so =
arm64-v8a 380,536 B + x86_64 406,840 B（release strip 过）。

## 3. 已知事实（无需告警）

| 现象 | 定性 |
|------|------|
| `WARN: Will skip sign 'hos_hap'. No signingConfigs profile is configured` | 预期。项目 signingConfigs 为空，产物 unsigned；**模拟器允许安装 unsigned HAP**，真机/送审需签名（P2-9 AGC 链路，材料办理中） |
| 混淆 mapping 无输出 | 预期。保守集仅 `-enable-filename-obfuscation` 且未配置 `-print-namecache`。将来放开激进混淆（property/toplevel/export）前**必须**加 `-print-namecache <path>` 留崩溃还原映射，并过 e2e 全量回归 |
| release abc 中原始文件路径全保留 | r6 实测：`-enable-filename-obfuscation` 对当前代码结构无可见变化（`entry/src/main/ets/pages/Index.ets` 等 21 处路径原样）。标识符零改动 → NAPI named import / JSON 字段 / 路由零断裂风险（P1-9 保守集本意）。abc 与 debug 的差异来自调试信息剥离（字符串数 1169→1090） |
| `DoNativeStrip` 任务出现 | 正常。release 模式 strip .so（3938ce3 入库的就是 strip 后产物） |

## 4. e2e 三场景验收（release HAP）

```bash
HAP=e2e/logs/<备份的release产物>.hap   # 或直接用默认路径产物

# 1) 全量（debug 基线 30P/0F/1S，约 96s）
python e2e/e2e.py --phase all --skip-build --hap $HAP --json e2e/logs/e2e_release_all.json

# 2) heal401 单跑（基线 11P/0F/1S，约 38s）
python e2e/e2e.py --phase heal401 --skip-build --hap $HAP --json e2e/logs/e2e_release_heal401.json

# 3) soak 冒烟（全绿即可）
python e2e/soak.py --minutes 2 --ui-loops 2 --skip-build --hap $HAP --json e2e/logs/soak_release_smoke.json
```

**NAPI 不断裂证据链**（混淆回归的硬指标）：
- `H0b NAPI 桥接检查全通过`（UI 文案「全部通过 4/4」）
- `H4 分片下载成功`（blockRanges NAPI）
- `H4 落盘文件 sha256 三方一致`（sha256Hex NAPI）
- 应用启动无 `libmodname`/`dlopen` 类加载错误（注册+心跳正常即证）

**r6 实测**：三场景全部与 debug 基线逐项一致（30P/0F/1S @91.8s；11P/0F/1S @37.9s；
soak 冒烟阶段 A hb 1→9、阶段 B 2/2 自愈、pid 0 变化、泄漏判定全部门内）。

## 5. 注意事项

- 构建产物与运行日志（`e2e/logs/`）一律不入库
- 若验证需要 debug/release 双产物对比，先构建的模式产物要**先拷贝备份**
  （同一路径会被后构建覆盖）
- e2e/soak.py 不带 `--skip-build` 时默认构建 debug——release 验证必须显式
  `--skip-build --hap <release产物>`

### 5.1 Windows 模拟器环境坑（阿拾实测 2027-01-02）

> 环境：AMD Ryzen 5 5500 + Win11，DevEco Studio 6.1（HarmonyOS 6.1.1 / API 24），
> 模拟器实例 `StorPoolPhone`（`%LOCALAPPDATA%\Huawei\Emulator\deployed\StorPoolPhone`）。
> 按顺序全部解决后，`--phase device` 跑通：28 PASS / 0 FAIL / 0 BLOCKED / 1 SKIP（102s；
> 报告 `e2e/logs/e2e_emu_device.json`，不入库）。

| # | 现象 | 根因 | 解法 |
|---|------|------|------|
| 1 | `Emulator.exe -start <name>` 无窗口、无日志，进程空转 | 模拟器许可证未接受（控制台等 y/N） | 在 `%LOCALAPPDATA%\Huawei\DevEco Studio\tools\emulator` 下执行 `Emulator.exe -license accept` |
| 2 | 模拟器不起 qemu，旧日志里 `Hyper-V not enabled.` | BIOS 未开 AMD SVM（`systeminfo` 显示「固件中已启用虚拟化: 否」），另 Windows 功能 `HypervisorPlatform` 未启用 | BIOS 开 SVM Mode → 管理员 `Enable-WindowsOptionalFeature -Online -FeatureName HypervisorPlatform -All` → 重启；确认 `(Get-CimInstance Win32_ComputerSystem).HypervisorPresent` 为 True |
| 3 | `hdc list targets` 一直 `[Empty]`；hdc 日志 `uv_tcp_bind -4092 permission denied` / `SetTCPListen failed` | Hyper-V 打开后 WinNAT 把 **8703–8902** 列为排除端口，hdc 默认 8710 落在其中绑不上 | 换端口：`OHOS_HDC_SERVER_PORT=18710`（hdc 服务端，环境变量名不是 HDC_SERVER_PORT）；模拟器侧 `config.ini` 的 `hw.hdc.port=12310` + `Emulator.exe -start StorPoolPhone -hdcPort 12310`（要求 10000–16555）；再 `hdc tconn 127.0.0.1:12310` |
| 4 | mock server 起不来 `PermissionError: [WinError 10013]`，e2e 的 `server 启动（device 阶段）` FAIL | 8765 同样在 8703–8902 排除区间内 | 管理员 `net stop winnat` 释放区间（跑完再 `net start winnat`；实测重启后区间未再回来）；e2e 把端口写死 8765，改端口需改 `e2e/e2e.py:58` |
| 5 | 启动模拟器的 exec 一结束，模拟器就被收掉 | 进程随前台 exec 会话结束 | 模拟器以后台常驻方式启动（openclaw exec `background=true`：`Start-Process Emulator.exe -start … -PassThru; $p.WaitForExit()`） |

其它注意：
- 改写 `config.ini` **不能带 BOM**（PowerShell `Set-Content` 会加 BOM）；用
  `[IO.File]::WriteAllText(path, text, [Text.UTF8Encoding]::new($false))`。
- 模拟器自己暴露 hdc 端口（r6 时 `--serial` 就是 `127.0.0.1:5555`），e2e 的
  `--serial` 要填 `hdc list targets` 显示的那个 `127.0.0.1:<hdcPort>`。
- `-start` 后约 15–20s 端口才 listen、~40s guest 启动完成，`hdc tconn` 要等端口起来再执行。
- `devecocli emulator list` 在本机找不到该实例（迁就 `Emulator.exe -list`），自动拉起模拟器会失败，需手动起实例。

---

# 第二部分 · 回归检查表（C-2）

> 基线 main @ f934766。预期结果列为 2026-01-02 在本机实测输出（Python 3.12.10）。

## 6. 协议层自检（selftest，40 用例）

> 来源: [S] `mock-control-plane/selftest.py`
> 基线更新：round 12（A-11，`1a65fb3` / 合并 `70373cb`）后 selftest 用例 27 → 40；下表 1–27 为既有用例，28–40 为 A-11 新增。

| # | 检查项 | 判定命令 | 预期结果（实测 PASS 行前缀） | 来源 |
|---|--------|----------|------------------------------|------|
| 1 | /health 可达（含 tombstones 计数） | `python mock-control-plane/selftest.py` | `[PASS] health 可达` | [S] |
| 2 | 注册成功拿 token | 同上 | `[PASS] 注册成功` | [S] |
| 3 | 全量拉取 10 节点 | 同上 | `[PASS] 全量拉取 10 节点` | [S] |
| 4 | 增量无新变更（since=当前版本） | 同上 | `[PASS] 增量无新变更` | [S] |
| 5 | tombstone 单节点剔除 | 同上 | `[PASS] 删除 beach.jpg（单节点墓碑）` | [S] |
| 6 | 增量携带墓碑（deleted=true） | 同上 | `[PASS] 增量拉取携带墓碑` | [S] |
| 7 | 级联墓碑（photos 目录→子树） | 同上 | `[PASS] 级联删除 photos 子树` | [S] |
| 8 | 全量重拉只含活节点 | 同上 | `[PASS] 全量重拉只含活节点` | [S] |
| 9 | 版本回退到指定版本 | 同上 | `[PASS] 版本回退到 v2` | [S] |
| 10 | 回退后 resp.version < since | 同上 | `[PASS] 回退后 resp.version < since` | [S] |
| 11 | 无 token 返回 401 | 同上 | `[PASS] 无 token 返回 401` | [S] |
| 12 | 全量下载 + sha256 三方一致 | 同上 | `[PASS] 全量下载 200 + sha256 三方一致` | [S] |
| 13 | Range 0-1023 → 206 片段正确 | 同上 | `[PASS] Range 0-1023 → 206 片段正确` | [S] |
| 14 | 开放 Range → 206 到文件尾 | 同上 | `[PASS] 开放 Range → 206 到文件尾` | [S] |
| 15 | 分片重组 == 全量前 128KiB | 同上 | `[PASS] 分片重组 == 全量前 128KiB` | [S] |
| 16 | 越界 Range → 416 | 同上 | `[PASS] 越界 Range → 416` | [S] |
| 17 | 目录节点 → 400 | 同上 | `[PASS] 目录节点 → 400` | [S] |
| 18 | 已删除节点 → 404 | 同上 | `[PASS] 已删除节点 → 404` | [S] |
| 19 | 0B 空文件：200 + 0 字节 + 空输入 sha | 同上 | `[PASS] 0B 空文件全量下载` | [S] |
| 20 | 1B 文件：Range 0-0 → 206 单字节 | 同上 | `[PASS] 1B 文件 Range 0-0 → 206` | [S] |
| 21 | 块-1B（131071B）：开放 Range == 全量 | 同上 | `[PASS] 块-1B 开放 Range → 206 全量` | [S] |
| 22 | 块+1B（131073B）：末片 1B + 重组 == 全量 | 同上 | `[PASS] 块+1B 末片 1B + 重组 == 全量` | [S] |
| 23 | sha256Override 篡改：元数据 sha ≠ 响应头 sha | 同上 | `[PASS] sha 篡改节点：元数据与响应头 sha 分离` | [S] |
| 24 | 增量拉取发现 5 个注入节点 | 同上 | `[PASS] 增量拉取发现 5 个注入节点` | [S] |
| 25 | register 缺 deviceName → 400 + error body | 同上 | `[PASS] 缺 deviceName → 400 + error body` | [S] |
| 26 | register 缺 platform → 400 | 同上 | `[PASS] 缺 platform → 400` | [S] |
| 27 | register 空 deviceName → 400 | 同上 | `[PASS] 空 deviceName → 400` | [S] |
| 28 | heartbeat 正例 → 200 + status ok | 同上 | `[PASS] heartbeat 正例 200 + status ok` | [S] |
| 29 | heartbeat deviceId 不匹配 → 401 | 同上 | `[PASS] heartbeat deviceId 不匹配 → 401` | [S] |
| 30 | /data 无 token → 401 + ErrorResponse | 同上 | `[PASS] /data 无 token → 401 + ErrorResponse` | [S] |
| 31 | 全量拉取不携带 deleted 字段 | 同上 | `[PASS] 全量拉取不携带 deleted 字段` | [S] |
| 32 | 回退后旧游标增量 → version<since 且 0 节点 | 同上 | `[PASS] 回退后旧游标增量 → version<since 且 0 节点` | [S] |
| 33 | 增量仅返回 version>since 的节点 | 同上 | `[PASS] 增量仅返回 version>since 的节点` | [S] |
| 34 | 墓碑绑定推进版本且仅增量携带 | 同上 | `[PASS] 墓碑绑定推进版本且仅增量携带` | [S] |
| 35 | since 非整数 → 400 且服务不崩 | 同上 | `[PASS] since 非整数 → 400 且服务不崩` | [S] |
| 36 | delete 缺 id → 400 + ErrorResponse | 同上 | `[PASS] delete 缺 id → 400 + ErrorResponse` | [S] |
| 37 | delete id 非整数 → 400 | 同上 | `[PASS] delete id 非整数 → 400` | [S] |
| 38 | rollback 缺 version → 400 不隐式回退 | 同上 | `[PASS] rollback 缺 version → 400 不隐式回退` | [S] |
| 39 | rollback version 非整数 → 400 | 同上 | `[PASS] rollback version 非整数 → 400` | [S] |
| 40 | /data 404/400 错误体含 serverTime | 同上 | `[PASS] /data 404/400 错误体含 serverTime` | [S] |

**汇总命令**: 先启 server 再跑 selftest（selftest 需连 8765 端口的 mock server）
```bash
python mock-control-plane/server.py 8765 &      # 或另开终端
python mock-control-plane/selftest.py 8765
```
**预期**: `结果：40 passed, 0 failed`，退出码 0（round 12 A-11 后实测：40 passed / 0 failed）

---

## 7. 设备端 e2e 流程（e2e 18 项 + heal401 12 项）

> 来源: [E] `e2e/e2e.py`（18 处 `rep.expect`，含 1 条 --skip-build 复用文案）, [H] `e2e/heal401.py`（14 个独立 `rep.expect` 名 + 1 个条件分支分支名）

**命令**: `python e2e/e2e.py --phase all --skip-build`

### 7.1 阶段 http

| # | 检查项 | 预期结果 | 备注 |
|---|--------|----------|------|
| E1 | server 启动（http 阶段） | `[✅ PASS] server 启动（http 阶段）` | [E] |
| E2 | 协议层自检 | `[✅ PASS] 协议层自检（selftest.py 40 用例）` | ✅ **A-12 已修复**（`343ffa3` / 合并 `2260d25`）：`e2e/e2e.py:63` 的 `SELFTEST_CASES` 已由 27 同步为 40，与 selftest 40 条一致（判定式 `passed == SELFTEST_CASES`，`e2e/e2e.py:225`）→ 实测 `--phase http` 为 `2 passed / 0 failed`、exit=0 |
| E2b | `--phase http` 退出码修复验证（9bce11b） | `python e2e/e2e.py --phase http` → `2 passed / 0 failed`，退出码 0 | 修复提交 `9bce11b`（合并 `9294483`）；原因：`main()` 曾对 http 模式误置 `device_ok=False`，现仅在 http_ok 为假时置 False。**当前现状（A-12 `343ffa3` / 合并 `2260d25`）为 `2 passed / 0 failed`、exit=0**（`SELFTEST_CASES` 已随 selftest 40 条同步为 40，见 E2） |

### 7.2 阶段 device — 构建/安装/启动

| # | 检查项 | 预期结果 |
|---|--------|----------|
| E3 | HAP 构建（未签名 debug） | `[✅ PASS] HAP 构建（未签名 debug）`；`--skip-build` 时复用现有产物 |
| E4 | server 启动（device 阶段） | `[✅ PASS] server 启动（device 阶段）` |
| E5 | 安装 HAP（卸载重装） | `[✅ PASS] 安装 HAP（卸载重装）` |
| E6 | 启动应用（aa start） | `[✅ PASS] 启动应用（aa start）` |

### 7.3 阶段 device — H0b~H4 六步验证

| # | 检查项 | 预期结果 |
|---|--------|----------|
| E7 | NAPI 桥接四项全通过 | `[✅ PASS] H0b NAPI 桥接检查全通过`（UI 文案「全部通过 4/4」） |
| E8 | H1 注册成功（UI） | `[✅ PASS] H1 注册成功（UI）` |
| E9 | H1 注册成功（server 可见） | `[✅ PASS] H1 注册成功（server /devices 可见）` |
| E10 | H1 心跳 UI ≥1 次 | `[✅ PASS] H1 心跳 UI（≥1 次）` |
| E11 | H1 心跳持续（heartbeatCount ≥2） | `[✅ PASS] H1 心跳持续（server heartbeatCount ≥ 2）`，等待 ≤22s |
| E12 | H2 同步成功（UI 全量 10 节点） | `[✅ PASS] H2 同步成功（UI 全量 10 节点）` |
| E13 | H2 统计行（10 节点 · 5 文件） | `[✅ PASS] H2 统计行（10 节点 · 5 文件）` |
| E14 | H2 server 日志 mode=full | `[✅ PASS] H2 server 日志（mode=full）` |
| E15 | H3 保活申请成功 | `[✅ PASS] H3 保活申请成功（已保活 nid=）` |
| E16 | H4 分片下载成功（UI sha256 校验通过） | `[✅ PASS] H4 分片下载成功（UI sha256 校验通过）` |
| E17 | H4 server 日志 ≥7 片 206 | `[✅ PASS] H4 server 日志（≥7 片 206）` |
| E18 | H4 落盘文件 sha256 三方一致 | `[✅ PASS] H4 落盘文件 sha256 三方一致` |

### 7.4 阶段 heal401

| # | 检查项 | 预期结果 |
|---|--------|----------|
| H1 | heal401 HAP 构建 | `[✅ PASS] heal401 HAP 构建`（`--skip-build` 复用） |
| H2 | heal401 server 启动（首轮） | `[✅ PASS] heal401 server 启动（首轮）` |
| H3 | heal401 安装 HAP（卸载重装） | `[✅ PASS] heal401 安装 HAP（卸载重装）` |
| H4 | heal401 启动应用 | `[✅ PASS] heal401 启动应用` |
| H5 | 全新注册成功（UI） | `[✅ PASS] heal401 全新注册成功（UI）` |
| H6 | 注册可见（server /devices） | `[✅ PASS] heal401 注册可见（server /devices）` |
| H7 | 心跳运行中（heartbeatCount ≥1） | `[✅ PASS] heal401 心跳运行中（server heartbeatCount ≥1）`，等待 ≤15s |
| H8 | mock server 重启（token 内存丢失） | `[✅ PASS] heal401 mock server 重启（token 内存丢失）` |
| H9 | 401 自愈重注册（serverTime 递增） | `[✅ PASS] heal401 401 自愈重注册（UI serverTime? > serverTime?）` |
| H10 | deviceId 轮换 | `[✅ PASS] heal401 deviceId 轮换（deviceId₂ ≠ deviceId₁）` |
| H11 | 心跳恢复增长（heartbeatCount ≥2） | `[✅ PASS] heal401 心跳恢复增长（server heartbeatCount ≥2）` |
| H12 | [默认路径 SKIP] 冷却时序（30s 防风暴窗口） | `[— SKIP] heal401 冷却时序（30s 防风暴窗口）`，提示加 `--run-slow` |

> **`--run-slow` 路径**：H11（心跳恢复增长）不再断言，改跑 3 项冷却时序（对应 `phase_heal401_cooldown`）：
> `[✅ PASS] heal401 冷却时序（30s 窗口内 401 不重注册）` →
> `[✅ PASS] heal401 冷却过期后重注册（UI serverTime? > serverTime?）` →
> `[✅ PASS] heal401 冷却过期后心跳恢复（heartbeatCount ≥1）`。
> 默认路径 11 PASS / 0 FAIL / 1 SKIP。

---

## 8. 契约一致性检查（contract_check）

> 来源: [C] `tools/contract_check.py`（纯 stdlib，自启 mock server 于空闲端口）

| # | 检查项 | 判定命令 | 预期结果 | 来源 |
|---|--------|----------|----------|------|
| C1 | OpenAPI 契约一致性检查 | `python tools/contract_check.py` | `汇总: 34 PASS / 0 FAIL / 34 TOTAL`，退出码 0 | [C] |
| C2 | build.sh --check 子命令 | `bash build.sh --check` | 退出码 0（main 已有 `--check`，透传 contract_check.py 退出码） | [C] |

**说明**: 覆盖 `docs/openapi.yaml` 8 条路径（register/heartbeat/devices/namespace/data/delete/rollback/health），逐端点正/负例共 34 项（含 mock 约定端点 `POST /admin/namespace/add-file` 6 项，该端点故意不纳入生产契约）。round 12（A-11 `1a65fb3` / 合并 `70373cb`）后实测为 `汇总: 34 PASS / 0 FAIL / 34 TOTAL`（用例数由 27 → 34，新增 7 条 `since`/`id`/`version` 参数校验与 `/data` 错误体 `serverTime` 断言）。

---

## 9. 构建脚本验证

> 来源: `build.sh` 现状（main @ f934766，237 行）

| # | 检查项 | 判定命令 | 预期结果 |
|---|--------|----------|----------|
| B1 | build.sh 语法检查 | `bash -n build.sh` | 无输出，退出码 0 |
| B2 | Rust 编译 + .so 复制 | `bash build.sh --rust` | 双 ABI 编译成功，.so 复制到 `entry/libs/` |
| B3 | HAP 构建 | `bash build.sh --hap` | `BUILD SUCCESSFUL`（⚠️ 当前 main 用 `devecocli build --project … --mode release`，与 devecocli 1.3.0 参数不符，B-1 待修） |
| B4 | 子命令清单 | `grep -E '^\s+--(rust|hap|clean|check)\)' build.sh` | 4 个子命令：`--rust`/`--hap`/`--clean`/`--check`；**无** `doctor` |

---

## 10. KNOWN_ISSUES 已知问题与风险

> 来源: [K] `rust/vendor/bep-protocol/KNOWN_ISSUES.md`

### 10.1 协议实现状态（整体 UNVERIFIED）

| # | 风险项 | 验证状态 | 判定命令 |
|---|--------|----------|----------|
| K1 | 未与真实 Syncthing 设备对接 | ⚠️ UNVERIFIED | 需 Syncthing 对端环境 |
| K2 | 协议合规性未验证 | ⚠️ UNVERIFIED | `cargo test -p bep-protocol` 仅单元/roundtrip |
| K3 | TLS 证书验证宽松（accepts any cert） | ⚠️ UNVERIFIED | 看 `rust/vendor/bep-protocol/src/handshake.rs` |
| K4 | 消息编解码需验证 | ⚠️ UNVERIFIED | 看 `rust/vendor/bep-protocol/src/messages/mod.rs` |

### 10.2 功能缺失（BEP v1 Compliance）

| # | 风险项 | 状态 | 备注 |
|---|--------|------|------|
| K5 | LZ4 压缩 | ⚠️ 文档冲突 | KNOWN_ISSUES「Missing Features」列缺失，但 TODO 列表标 `[x] Add LZ4 compression support（syncthing-net 写侧）`；仓库内无 `src/codec.rs` |
| K6 | 消息流水线 | ❌ MISSING | `rust/vendor/bep-protocol/src/connection.rs` |
| K7 | Ping/Pong 保活 | ❌ MISSING | 连接管理代码 |
| K8 | 证书固定 | ❌ MISSING | `rust/vendor/bep-protocol/src/handshake.rs` |
| K9 | 集成测试缺失 | ❌ MISSING | 需 Syncthing 对端环境 |
| K9b | 请求/响应匹配、ClusterConfig、版本协商 | ❌ MISSING | KNOWN_ISSUES「Required for BEP v1 Compliance」 |

### 10.3 已知代码待办项

| # | 位置 | 内容 | 风险 |
|---|------|------|------|
| K10 | `rust/vendor/bep-protocol/src/messages/conversions.rs:65` | `platform` 字段未实现（TODO: BEP protocol extension） | 平台信息缺失 |
| K11 | `rust/vendor/bep-protocol/src/messages/conversions.rs:69` | `encrypted` 字段未实现 | 加密数据字段缺失 |
| K12 | `rust/vendor/bep-protocol/src/messages/conversions.rs:70` | `previous_blocks_hash` 字段未实现 | 增量同步能力受限 |

### 10.4 单元测试

| # | 检查项 | 判定命令 | 预期结果 |
|---|--------|----------|----------|
| K13 | bep-protocol 单元测试 | `cargo test -p bep-protocol` | 58 单元（`messages/tests.rs` 23 + `connection.rs` 18 + `handshake.rs` 17）全通过；合并后 58 + 9 集成 = 67 passed |
| K14 | 集成测试 | `cargo test -p bep-protocol`（含 `tests/integration_loopback.rs`） | 已有 9 条 loopback TCP 集成用例（round 12，`81f7c5a` / 合并 `219e3dc`）；**真实 Syncthing 对端环境仍缺** |

---

## 11. 验证快速执行

```bash
# 无设备（协议层/契约/构建）
bash -n build.sh                                    # B1
python tools/contract_check.py                      # C1（自启 server）
bash build.sh --check                               # C2
# selftest 需先起 server：
python mock-control-plane/server.py 8765 &
python mock-control-plane/selftest.py 8765          # S1-40

# 有设备（模拟器/真机）
python e2e/e2e.py --phase all --skip-build          # E1-18 + H1-11

# Windows 模拟器（WinNAT 排除端口坑见 §5.1）
# 管理员 PowerShell，必要时先释放排除端口：net stop winnat
$env:OHOS_HDC_SERVER_PORT = '18710'                 # hdc 服务端端口（默认 8710 可能被排除）
python e2e/e2e.py --phase device --skip-build --serial 127.0.0.1:12310

# Rust 测试（需 Rust 工具链）
cargo test -p bep-protocol                          # K13
```

---

## 附录 A：常量与行号对照（main @ f934766）

| 事实 | 位置 |
|------|------|
| `SELFTEST_CASES = 40`（与 selftest 40 条一致，见下注） | `e2e/e2e.py:63` |
| `passed == SELFTEST_CASES` 判定 | `e2e/e2e.py:225` |
| selftest 汇总打印 `结果：40 passed, 0 failed` | `mock-control-plane/selftest.py:426` |
| selftest 实际 `check()` 调用 40 次 | `mock-control-plane/selftest.py` |
| heal401 `--run-slow` 开关 | `e2e/e2e.py:507` / `e2e/heal401.py:197` |

> **✅ 已修复（历史：2027-01-02，9bce11b）**：`SELFTEST_CASES` 曾改为 27，且 `main()` 修正 `--phase http` 退出码口径（仅在 `http_ok` 为假时置 `device_ok=False`）。
> `python e2e/e2e.py --phase http` 曾为 `2 passed / 0 failed`、退出码 0；合并提交 `9294483`，现 `origin/main` HEAD。
> 修复前（历史）：`[❌ FAIL] 协议层自检（selftest.py 24 用例）— 结果：27 passed, 0 failed`，exit=1。
>
> **✅ 已修复（2027-01-02，A-12 `343ffa3` / 合并 `2260d25`）**：`e2e/e2e.py:63` 的 `SELFTEST_CASES` 已由 27 同步为 **40**（并同步 4 处文案/注释：模块说明 `e2e/e2e.py:6`、基准注释 `:62`、常量 `:63`、阶段 http 注释 `:205`），判定式 `passed == SELFTEST_CASES` 成立 —— 实测 `python e2e/e2e.py --phase http` → `2 passed / 0 failed`、退出码 0；`python tools/contract_check.py` → `汇总: 34 PASS / 0 FAIL / 34 TOTAL`。
> 历史（round 12，A-12 修复前）：selftest 用例 27 → 40（`check(` 调用 40 处），但 `SELFTEST_CASES` 仍为 27 —— 实测 `--phase http` → `1 passed / 1 failed`、退出码 1。

## 附录 B：分支/能力对照

| 能力 | main @ f934766 |
|------|----------------|
| `build.sh --check` | ✅ 可用（feat/build-check 已合入） |
| `build.sh doctor` | ❌ 不存在（feat/build-doctor 未合入，已合并的远程分支无 doctor） |
| `tools/contract_check.py` | ✅ 15 PASS / 0 FAIL |
| `SELFTEST_CASES` | 24（过时，应为 27）—— 历史快照（f934766），当前值见下方「当前状态更新」 |

> 已合入 main 的 feat 分支：feat/build-check、feat/contract-check、feat/contract-protocol-cases、
> feat/download-coordinator、feat/e2e-heal401、feat/e2e-scripts、feat/e2e-soak、feat/mock-register-validation、
> feat/net-range-sha-defense、feat/p0-4-build、feat/p1-7-index-split、feat/rcp-session、feat/release-napi-so、
> feat/rust-selfcontained、feat/build-sh-portability、feat/build-profile-cleanup、fix/e2e-heal401-anchor、fix/e2e-selftest24

> **2027-01-02 当前状态更新**（上表为 f934766 基线快照，保留不动）：
> - `build.sh --doctor`：✅ 已移植入 main（自 `feat/build-doctor` 5dd2d65 的 `doctor()`，未合并其分支）
> - `tools/contract_check.py`：✅ 34 PASS / 0 FAIL（round 12 A-11 后实测；此前 27 PASS / 0 FAIL）
> - `SELFTEST_CASES`：✅ 已同步为 40（A-12 `343ffa3` / 合并 `2260d25`），与 selftest 40 条一致；`--phase http` 实测 `2 passed / 0 failed`、exit=0（此前由 `9bce11b` → 27，合并 `9294483`；round 12 曾失配为 27）
> - `feat/contract-protocol-cases`：未合并，已移植其 2 条断言（开放 Range、sha256/ETag 交叉核对）
> - `bep-protocol` 测试：✅ round 12 后 58 单元 + 9 集成 = 67 passed（新增 `tests/integration_loopback.rs`，`81f7c5a` / 合并 `219e3dc`）
