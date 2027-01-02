#!/usr/bin/env python3
"""StorPool OpenAPI 契约一致性检查器

以 docs/openapi.yaml 为单一事实源，对 mock-control-plane/server.py 逐端点验证：
- 正例：状态码 + 响应必需字段/类型
- 负例：错误 token→401、缺失必填字段→4xx、namespace 版本回退语义
- A-11 对齐补测：register/heartbeat/namespace/delete/rollback 的参数校验严格负例
  （400 + ErrorResponse：deviceName/platform 缺失或非字符串、deviceId 与 token 不匹配、
  since/id/version 非整数）与 /data 400/404 错误体的 ErrorResponse 语义（含 serverTime）

补充：POST /admin/namespace/add-file 仅在 mock 中实现，**故意不纳入**
生产契约（docs/openapi.yaml 的描述里已标注）；本脚本末尾以「mock 约定端点」
直接固定用例校验（不参与 openapi 端点提取）。

用法：python tools/contract_check.py
退出码：0=全过，非0=有FAIL

Python 3.12 stdlib only（无 PyYAML——openapi.yaml 结构固定，用缩进/正则子集解析）
"""
import json
import os
import re
import socket
import subprocess
import sys
import time
import urllib.request
import urllib.error
import hashlib

SCRIPT_DIR = os.path.dirname(os.path.abspath(__file__))
PROJECT_ROOT = os.path.dirname(SCRIPT_DIR)
OPENAPI_PATH = os.path.join(PROJECT_ROOT, "docs", "openapi.yaml")
MOCK_SERVER_PATH = os.path.join(PROJECT_ROOT, "mock-control-plane", "server.py")

# ---- 结果收集 ----
_results = []


def record(name, passed, detail=""):
    _results.append((name, passed, detail))
    tag = "[PASS]" if passed else "[FAIL]"
    print(f"  {tag} {name}" + (f" -- {detail}" if detail else ""))


# ---- OpenAPI 解析（stdlib only，无 PyYAML） ----
def load_openapi():
    """从 openapi.yaml 提取端点契约。

    使用缩进+正则子集解析，不依赖 PyYAML。
    解析不了的字段记录为"不校验"并注明。
    """
    with open(OPENAPI_PATH, "r", encoding="utf-8") as f:
        lines = f.readlines()

    # 1. 提取 components/schemas 下各 schema 的 required 字段
    schemas_required = {}  # schema_name -> [field_names]
    in_schemas = False
    current_schema = None
    in_required_list = False
    schema_base_indent = 0

    for line in lines:
        stripped = line.strip()
        indent = len(line) - len(line.lstrip())

        if stripped == "schemas:":
            in_schemas = True
            schema_base_indent = indent
            continue

        if not in_schemas:
            continue

        # 新 schema 定义（如 RegisterRequest:）
        if indent == schema_base_indent + 2 and stripped.endswith(":") and not stripped.startswith("#"):
            current_schema = stripped.rstrip(":")
            schemas_required[current_schema] = []
            in_required_list = False
            continue

        if current_schema and indent >= schema_base_indent + 4:
            # required 字段（行内格式：required: [a, b]）
            if stripped.startswith("required:"):
                inline = stripped[len("required:"):].strip()
                if inline.startswith("["):
                    fields = [f.strip().strip("'\"") for f in inline.strip("[]").split(",") if f.strip()]
                    schemas_required[current_schema] = fields
                    in_required_list = False
                else:
                    in_required_list = True
                continue

            # required 字段（多行格式：- field）
            if in_required_list and stripped.startswith("-"):
                field = stripped.lstrip("- ").strip("'\"")
                schemas_required[current_schema].append(field)
                continue

            if in_required_list and not stripped.startswith("-") and not stripped.startswith("#"):
                in_required_list = False

        # 离开 schemas 段
        if indent <= schema_base_indent and stripped and not stripped.startswith("#") and stripped != "schemas:":
            in_schemas = False

    # 2. 提取 paths 段下的端点契约
    endpoints = {}  # path -> {method -> {responses, required_fields, security, parameters}}
    in_paths = False
    current_path = None
    current_method = None
    path_indent = 0
    method_indent = 0
    in_responses = False
    resp_indent = 0

    for line in lines:
        stripped = line.strip()
        indent = len(line) - len(line.lstrip())

        if stripped == "paths:":
            in_paths = True
            path_indent = indent
            continue

        if not in_paths:
            continue

        # 离开 paths 段（回到顶层缩进）
        if indent <= path_indent and stripped and not stripped.startswith("#") and stripped != "paths:":
            in_paths = False
            continue

        # 路径行（如 /devices/register:）
        if indent == path_indent + 2 and stripped.startswith("/") and stripped.endswith(":"):
            current_path = stripped.rstrip(":")
            endpoints[current_path] = {}
            current_method = None
            in_responses = False
            continue

        # 方法行（如 post: 或 get:）
        if current_path and indent == path_indent + 4 and re.match(r"(post|get|put|delete|patch):$", stripped):
            current_method = stripped.rstrip(":")
            endpoints[current_path][current_method] = {
                "responses": [],
                "required_fields": [],
                "security": None,  # None=未指定（继承全局），[]=无需认证
                "parameters": [],
            }
            in_responses = False
            continue

        if not current_method or current_path not in endpoints:
            continue

        ep = endpoints[current_path][current_method]

        # security 段
        if stripped.startswith("security:"):
            inline = stripped[len("security:"):].strip()
            if inline == "[]":
                ep["security"] = []
            elif "bearerAuth" in inline:
                ep["security"] = ["bearerAuth"]
            continue

        # responses 段
        if stripped == "responses:":
            in_responses = True
            resp_indent = indent
            current_resp_status = None
            continue

        if in_responses:
            # 状态码行（如 '200':）
            if re.match(r"['\"]?\d+['\"]?:$", stripped):
                current_resp_status = stripped.strip("'\":")
                ep["responses"].append(current_resp_status)
                continue

            # $ref 引用（响应 schema）——只取 200 响应的 required_fields
            # 避免被后续 401/404 的 ErrorResponse required 覆盖
            if "$ref:" in stripped:
                ref = stripped.split("$ref:")[1].strip().strip("'\"")
                schema_name = ref.split("/")[-1]
                if schema_name in schemas_required and current_resp_status == "200":
                    ep["required_fields"] = list(schemas_required[schema_name])
                continue

            # 离开 responses 段
            if indent <= resp_indent and stripped and not stripped.startswith("#") and not re.match(r"['\"]?\d+['\"]?:$", stripped):
                in_responses = False

        # parameters 段
        if stripped == "parameters:":
            continue
        if stripped.startswith("- name:") and current_method:
            param_name = stripped.split("name:")[1].strip()
            ep["parameters"].append({"name": param_name})
            continue

    return endpoints, schemas_required


# ---- HTTP 工具 ----
def http_request(base_url, method, path, headers=None, body=None, timeout=10):
    """发送 HTTP 请求，返回 (status_code, response_json, response_headers)"""
    url = base_url + path
    req = urllib.request.Request(url, method=method)
    if headers:
        for k, v in headers.items():
            req.add_header(k, v)
    if body is not None:
        req.add_header("Content-Type", "application/json")
        data = json.dumps(body).encode("utf-8")
    else:
        data = None

    try:
        with urllib.request.urlopen(req, data=data, timeout=timeout) as resp:
            status = resp.status
            # headers 大小写不敏感（HTTP 规范：header name case-insensitive）
            resp_headers = {k.lower(): v for k, v in resp.headers.items()}
            resp_body = resp.read()
            try:
                resp_json = json.loads(resp_body)
            except (json.JSONDecodeError, ValueError):
                resp_json = None
            return status, resp_json, resp_headers
    except urllib.error.HTTPError as e:
        status = e.code
        resp_headers = {k.lower(): v for k, v in e.headers.items()}
        resp_body = e.read()
        try:
            resp_json = json.loads(resp_body)
        except (json.JSONDecodeError, ValueError):
            resp_json = None
        return status, resp_json, resp_headers


def error_body_ok(resp, require_server_time=True):
    """校验 ErrorResponse 语义：error 为非空字符串，serverTime 为 int。"""
    if not isinstance(resp, dict):
        return False, "error body is not a JSON object"
    err = resp.get("error")
    if not isinstance(err, str) or not err.strip():
        return False, "error field missing or not a non-empty string"
    if require_server_time and not isinstance(resp.get("serverTime"), int):
        return False, "serverTime missing or not int"
    return True, ""


# ---- 空闲端口探测 ----
def http_get_bytes(base_url, path, headers=None, timeout=10):
    """GET 纯二进制响应，返回 (status, body_bytes, headers)。"""
    req = urllib.request.Request(base_url + path, method="GET")
    if headers:
        for k, v in headers.items():
            req.add_header(k, v)
    try:
        with urllib.request.urlopen(req, timeout=timeout) as resp:
            return (resp.status,
                    resp.read(),
                    {k.lower(): v for k, v in resp.headers.items()})
    except urllib.error.HTTPError as e:
        return (e.code, e.read(),
                {k.lower(): v for k, v in e.headers.items()})


def find_free_port():
    """找一个空闲端口（避开 8765 常用端口，从 18765 开始）"""
    for port in range(18765, 18850):
        try:
            with socket.socket(socket.AF_INET, socket.SOCK_STREAM) as s:
                s.bind(("127.0.0.1", port))
                return port
        except OSError:
            continue
    raise RuntimeError("找不到空闲端口")


# ---- 契约检查用例 ----
def run_checks(base_url, endpoints, schemas_required):
    """逐端点按契约发起请求验证"""

    # ========== POST /devices/register ==========
    register_resp = None
    if "/devices/register" in endpoints and "post" in endpoints["/devices/register"]:
        ep = endpoints["/devices/register"]["post"]

        # 正例
        name = "POST /devices/register -- 正例"
        status, resp, _ = http_request(
            base_url, "POST", "/devices/register",
            body={"deviceName": "contract-test", "platform": "harmonyos",
                  "capabilities": ["chunked-download"]},
        )
        ok = status == 200
        detail = f"status={status}"
        if ok and resp:
            for field in ep["required_fields"]:
                if field not in resp:
                    ok = False
                    detail += f", missing field: {field}"
                    break
            if ok:
                if not isinstance(resp.get("deviceId"), str):
                    ok = False; detail += ", deviceId not string"
                elif not isinstance(resp.get("deviceToken"), str):
                    ok = False; detail += ", deviceToken not string"
                elif not isinstance(resp.get("serverTime"), int):
                    ok = False; detail += ", serverTime not int"
                else:
                    detail = "status=200, all required fields present & typed"
        record(name, ok, detail)
        register_resp = resp if ok else None

        # 负例：缺失必填字段 deviceName（A-11：契约已定义 400，严格断言 + ErrorResponse）
        name = "POST /devices/register -- 负例（缺失 deviceName -> 400）"
        status, resp, _ = http_request(
            base_url, "POST", "/devices/register",
            body={"platform": "harmonyos"},
        )
        ok = status == 400
        detail = f"status={status}"
        if ok:
            body_ok, why = error_body_ok(resp)
            if body_ok:
                detail = "status=400, error + serverTime typed"
            else:
                ok = False; detail += f", {why}"
        record(name, ok, detail)

        # 负例：缺失必填字段 platform（A-11 补：required=[deviceName, platform] 双向）
        name = "POST /devices/register -- 负例（缺失 platform -> 400）"
        status, resp, _ = http_request(
            base_url, "POST", "/devices/register",
            body={"deviceName": "contract-neg"},
        )
        ok = status == 400
        detail = f"status={status}"
        if ok:
            body_ok, why = error_body_ok(resp)
            if body_ok:
                detail = "status=400, error + serverTime typed"
            else:
                ok = False; detail += f", {why}"
        record(name, ok, detail)

        # 负例：deviceName 非字符串类型（A-11 补：契约 type: string）
        name = "POST /devices/register -- 负例（deviceName 非字符串 -> 400）"
        status, resp, _ = http_request(
            base_url, "POST", "/devices/register",
            body={"deviceName": 123, "platform": "harmonyos"},
        )
        ok = status == 400
        detail = f"status={status}"
        if ok:
            body_ok, why = error_body_ok(resp)
            if body_ok:
                detail = "status=400, error + serverTime typed"
            else:
                ok = False; detail += f", {why}"
        record(name, ok, detail)
    else:
        record("POST /devices/register -- 契约缺失", False, "openapi.yaml 中未定义此端点")

    device_token = register_resp.get("deviceToken") if register_resp else None
    device_id = register_resp.get("deviceId") if register_resp else None

    # ========== POST /devices/heartbeat ==========
    if "/devices/heartbeat" in endpoints and "post" in endpoints["/devices/heartbeat"]:
        ep = endpoints["/devices/heartbeat"]["post"]

        # 正例
        if device_token and device_id:
            name = "POST /devices/heartbeat -- 正例"
            status, resp, _ = http_request(
                base_url, "POST", "/devices/heartbeat",
                headers={"Authorization": f"Bearer {device_token}"},
                body={"deviceId": device_id},
            )
            ok = status == 200
            detail = f"status={status}"
            if ok and resp:
                for field in ep["required_fields"]:
                    if field not in resp:
                        ok = False; detail += f", missing: {field}"
                        break
                if ok:
                    if resp.get("status") != "ok":
                        ok = False; detail += ", status!=ok"
                    elif not isinstance(resp.get("serverTime"), int):
                        ok = False; detail += ", serverTime not int"
                    else:
                        detail = "status=200, fields ok"
            record(name, ok, detail)
        else:
            record("POST /devices/heartbeat -- 正例", False, "注册失败，无 token")

        # 负例：错误 token -> 401
        name = "POST /devices/heartbeat -- 负例（错误 token -> 401）"
        status, resp, _ = http_request(
            base_url, "POST", "/devices/heartbeat",
            headers={"Authorization": "Bearer invalid-token"},
            body={"deviceId": "dev-invalid"},
        )
        ok = status == 401
        detail = f"status={status}"
        if ok:
            body_ok, why = error_body_ok(resp)
            if body_ok:
                detail = "status=401, error + serverTime typed"
            else:
                ok = False
                detail += f", {why}"
        record(name, ok, detail)

        # 负例：有效 token + deviceId 与 token 不匹配 -> 401（A-11 补：契约 401
        # 描述「token 无效或 deviceId 不匹配」，不匹配分支此前漏测）
        if device_token and device_id:
            name = "POST /devices/heartbeat -- 负例（deviceId 与 token 不匹配 -> 401）"
            status, resp, _ = http_request(
                base_url, "POST", "/devices/heartbeat",
                headers={"Authorization": f"Bearer {device_token}"},
                body={"deviceId": "dev-mismatch-000000"},
            )
            ok = status == 401
            detail = f"status={status}"
            if ok:
                body_ok, why = error_body_ok(resp)
                if body_ok:
                    detail = "status=401, error + serverTime typed"
                else:
                    ok = False
                    detail += f", {why}"
            record(name, ok, detail)
    else:
        record("POST /devices/heartbeat -- 契约缺失", False, "openapi.yaml 中未定义此端点")

    # ========== GET /devices ==========
    if "/devices" in endpoints and "get" in endpoints["/devices"]:
        name = "GET /devices -- 正例"
        status, resp, _ = http_request(base_url, "GET", "/devices")
        ok = status == 200
        detail = f"status={status}"
        if ok and resp is not None:
            if not isinstance(resp, dict):
                ok = False; detail += ", response not object"
            else:
                detail = f"status=200, object with {len(resp)} devices"
        record(name, ok, detail)
    else:
        record("GET /devices -- 契约缺失", False, "openapi.yaml 中未定义此端点")

    # ========== GET /namespace ==========
    if "/namespace" in endpoints and "get" in endpoints["/namespace"]:
        ep = endpoints["/namespace"]["get"]

        if device_token:
            # 正例：全量拉取 since=0
            name = "GET /namespace?since=0 -- 正例（全量）"
            status, resp, _ = http_request(
                base_url, "GET", "/namespace?since=0",
                headers={"Authorization": f"Bearer {device_token}"},
            )
            ok = status == 200
            detail = f"status={status}"
            if ok and resp:
                for field in ep["required_fields"]:
                    if field not in resp:
                        ok = False; detail += f", missing: {field}"
                        break
                if ok:
                    if resp.get("mode") != "full":
                        ok = False; detail += ", mode!=full"
                    elif not isinstance(resp.get("nodes"), list):
                        ok = False; detail += ", nodes not list"
                    elif not isinstance(resp.get("version"), int):
                        ok = False; detail += ", version not int"
                    else:
                        detail = f"status=200, mode=full, {len(resp['nodes'])} nodes, v={resp['version']}"
            record(name, ok, detail)
            namespace_version = resp.get("version") if ok and resp else None
            namespace_nodes = resp.get("nodes") if (ok and resp) else None

            # 正例：增量拉取 since>0
            name = "GET /namespace?since=1 -- 正例（增量）"
            status, resp, _ = http_request(
                base_url, "GET", "/namespace?since=1",
                headers={"Authorization": f"Bearer {device_token}"},
            )
            ok = status == 200
            detail = f"status={status}"
            if ok and resp:
                if resp.get("mode") != "incremental":
                    ok = False; detail += ", mode!=incremental"
                else:
                    detail = f"status=200, mode=incremental, {len(resp.get('nodes', []))} nodes"
            record(name, ok, detail)
        else:
            record("GET /namespace -- 正例", False, "注册失败，无 token")
            namespace_version = None
            namespace_nodes = None

        # 负例：错误 token -> 401
        name = "GET /namespace?since=0 -- 负例（错误 token -> 401）"
        status, resp, _ = http_request(
            base_url, "GET", "/namespace?since=0",
            headers={"Authorization": "Bearer invalid-token"},
        )
        ok = status == 401
        detail = f"status={status}"
        if ok:
            body_ok, why = error_body_ok(resp)
            if body_ok:
                detail = "status=401, error + serverTime typed"
            else:
                ok = False
                detail += f", {why}"
        record(name, ok, detail)

        # 负例：since 非整数 -> 400 + 服务不崩（A-11 补：契约 type: integer；
        # 旧实现 int() 抛异常掐断连接，客户端拿不到任何 HTTP 响应）
        if device_token:
            name = "GET /namespace?since=abc -- 负例（非整数游标 -> 400，服务不崩）"
            status, resp, _ = http_request(
                base_url, "GET", "/namespace?since=abc",
                headers={"Authorization": f"Bearer {device_token}"},
            )
            ok = status == 400
            detail = f"status={status}"
            if ok:
                body_ok, why = error_body_ok(resp)
                if not body_ok:
                    ok = False; detail += f", {why}"
                else:
                    st2, r2, _ = http_request(
                        base_url, "GET", "/namespace?since=0",
                        headers={"Authorization": f"Bearer {device_token}"},
                    )
                    if st2 == 200 and isinstance(r2, dict) and r2.get("mode") == "full":
                        detail = ("status=400, error + serverTime typed; "
                                  "随后 since=0 仍 200 mode=full（服务器未崩）")
                    else:
                        ok = False
                        detail += f", 400 后 since=0 status={st2}（疑服务已崩）"
            record(name, ok, detail)
    else:
        record("GET /namespace -- 契约缺失", False, "openapi.yaml 中未定义此端点")
        namespace_version = None
        namespace_nodes = None

    # ========== GET /data/{nodeId} ==========
    if "/data/{nodeId}" in endpoints and "get" in endpoints["/data/{nodeId}"]:
        if device_token:
            # 正例：全量下载（无 Range）
            name = "GET /data/3 -- 正例（全量下载）"
            status, resp, headers = http_request(
                base_url, "GET", "/data/3",
                headers={"Authorization": f"Bearer {device_token}"},
            )
            ok = status == 200
            detail = f"status={status}"
            if ok:
                if "x-content-sha256" not in headers:
                    ok = False; detail += ", missing X-Content-Sha256"
                elif "etag" not in headers:
                    ok = False; detail += ", missing ETag"
                elif "accept-ranges" not in headers:
                    ok = False; detail += ", missing Accept-Ranges"
                else:
                    detail = "status=200, sha256/ETag/Accept-Ranges headers present"
            record(name, ok, detail)

            # 正例：Range 分片下载 -> 206
            name = "GET /data/3 -- 正例（Range -> 206）"
            status, resp, headers = http_request(
                base_url, "GET", "/data/3",
                headers={"Authorization": f"Bearer {device_token}",
                         "Range": "bytes=0-1023"},
            )
            ok = status == 206
            detail = f"status={status}"
            if ok:
                if "content-range" not in headers:
                    ok = False; detail += ", missing Content-Range"
                elif not re.fullmatch(r"bytes \d+-\d+/\d+",
                                      headers["content-range"].strip()):
                    ok = False; detail += (
                        f", bad Content-Range format: {headers['content-range']}")
                else:
                    detail = (f"status=206, Content-Range={headers['content-range']}"
                              " (bytes start-end/total)")
            record(name, ok, detail)

            # 正例：开放 Range（bytes=0-）-> 206 到文件尾
            name = "GET /data/3 -- 正例（开放 Range bytes=0- -> 206 到文件尾）"
            status, body, headers = http_get_bytes(
                base_url, "/data/3",
                headers={"Authorization": f"Bearer {device_token}",
                         "Range": "bytes=0-"},
            )
            ok = status == 206
            detail = f"status={status}"
            if ok:
                cr = headers.get("content-range", "").strip()
                content_len = headers.get("content-length", "")
                m = re.fullmatch(r"bytes 0-(\d+)/(\d+)", cr)
                if not m:
                    ok = False; detail += f", bad Content-Range: {cr!r}"
                elif (int(m.group(1)) != int(m.group(2)) - 1
                      or int(m.group(2)) != len(body)):
                    ok = False; detail += (
                        f", Content-Range {cr} vs body {len(body)} bytes")
                elif content_len != str(len(body)):
                    ok = False; detail += (
                        f", Content-Length {content_len!r} != body {len(body)}")
                else:
                    detail = (f"status=206, Content-Range={cr}, "
                              f"body={len(body)} bytes to EOF")
            record(name, ok, detail)

            # 正例：sha256/ETag 与 /namespace 元数据交叉核对
            name = "GET /data/3 -- 正例（sha256/ETag 与 /namespace 元数据一致）"
            status, body, headers = http_get_bytes(
                base_url, "/data/3",
                headers={"Authorization": f"Bearer {device_token}"},
            )
            ok = status == 200
            detail = f"status={status}"
            if ok:
                local_sha = hashlib.sha256(body).hexdigest()
                hdr_sha = headers.get("x-content-sha256", "")
                etag = headers.get("etag", "").strip()
                if etag.startswith("W/"):
                    etag = etag[2:].strip()
                etag = etag.strip('"')
                meta_sha = next(
                    (n.get("sha256", "") for n in (namespace_nodes or [])
                     if n.get("id") == 3), "")
                if hdr_sha != local_sha:
                    ok = False; detail += ", X-Content-Sha256 != local sha256"
                elif not meta_sha:
                    ok = False; detail += ", /namespace 中 id=3 无 sha256"
                elif meta_sha != local_sha:
                    ok = False; detail += ", /namespace sha256 != local sha256"
                elif etag != local_sha:
                    ok = False; detail += f", ETag {etag!r} != sha256"
                else:
                    detail = (f"status=200, sha256 三方一致 ({local_sha[:12]}…), "
                              "ETag 与 sha 一致")
            record(name, ok, detail)

            # 正例：Range 越界 -> 416 + Content-Range: bytes */total
            name = "GET /data/3 -- 边界（Range 越界 -> 416）"
            status, body, headers = http_get_bytes(
                base_url, "/data/3",
                headers={"Authorization": f"Bearer {device_token}",
                         "Range": "bytes=999999999-"},
            )
            ok = status == 416
            detail = f"status={status}"
            if ok:
                cr = headers.get("content-range", "")
                if not re.fullmatch(r"bytes \*/\d+", cr.strip()):
                    ok = False
                    detail += f", bad Content-Range for 416: {cr!r}"
                else:
                    detail = f"status=416, Content-Range={cr} (*/total)"
            record(name, ok, detail)

            # 负例：无 token -> 401
            name = "GET /data/3 -- 负例（无 token -> 401）"
            status, resp, _ = http_request(base_url, "GET", "/data/3")
            ok = status == 401
            detail = f"status={status}"
            if ok:
                body_ok, why = error_body_ok(resp)
                if body_ok:
                    detail = "status=401, error + serverTime typed"
                else:
                    ok = False
                    detail += f", {why}"
            record(name, ok, detail)

            # 负例：非 file 类型节点（/photos=2 为 dir）-> 400
            # A-11 强化：错误体按 ErrorResponse 语义校验（error + serverTime，
            # 与 401 分支错误体形态统一）
            name = "GET /data/2 -- 负例（非 file 节点 -> 400 + ErrorResponse）"
            status, resp, _ = http_request(
                base_url, "GET", "/data/2",
                headers={"Authorization": f"Bearer {device_token}"},
            )
            ok = status == 400
            detail = f"status={status}"
            if ok:
                body_ok, why = error_body_ok(resp)
                if body_ok:
                    detail = "status=400, error + serverTime typed"
                else:
                    ok = False; detail += f", {why}"
            record(name, ok, detail)

            # 负例：不存在节点 -> 404
            name = "GET /data/9999 -- 负例（不存在节点 -> 404 + ErrorResponse）"
            status, resp, _ = http_request(
                base_url, "GET", "/data/9999",
                headers={"Authorization": f"Bearer {device_token}"},
            )
            ok = status == 404
            detail = f"status={status}"
            if ok:
                body_ok, why = error_body_ok(resp)
                if body_ok:
                    detail = "status=404, error + serverTime typed"
                else:
                    ok = False; detail += f", {why}"
            record(name, ok, detail)
        else:
            record("GET /data/{nodeId} -- 正例", False, "注册失败，无 token")
    else:
        record("GET /data/{nodeId} -- 契约缺失", False, "openapi.yaml 中未定义此端点")

    # ========== POST /admin/namespace/delete ==========
    if "/admin/namespace/delete" in endpoints and "post" in endpoints["/admin/namespace/delete"]:
        ep = endpoints["/admin/namespace/delete"]["post"]

        # 正例
        name = "POST /admin/namespace/delete -- 正例（id=10 /backup）"
        status, resp, _ = http_request(
            base_url, "POST", "/admin/namespace/delete",
            body={"id": 10},
        )
        ok = status == 200
        detail = f"status={status}"
        if ok and resp:
            for field in ep["required_fields"]:
                if field not in resp:
                    ok = False; detail += f", missing: {field}"
                    break
            if ok:
                detail = "status=200, all required fields present"
        record(name, ok, detail)

        # 负例：不存在节点 -> 404（A-11 强化：ErrorResponse 语义校验）
        name = "POST /admin/namespace/delete -- 负例（不存在节点 -> 404）"
        status, resp, _ = http_request(
            base_url, "POST", "/admin/namespace/delete",
            body={"id": 9999},
        )
        ok = status == 404
        detail = f"status={status}"
        if ok:
            body_ok, why = error_body_ok(resp)
            if body_ok:
                detail = "status=404, error + serverTime typed"
            else:
                ok = False; detail += f", {why}"
        record(name, ok, detail)

        # 负例：id 缺失 -> 400（A-11 补：DeleteRequest required=[id]，旧实现
        # 隐式按 id=0 走 404，required 校验语义不符）
        name = "POST /admin/namespace/delete -- 负例（id 缺失 -> 400）"
        status, resp, _ = http_request(
            base_url, "POST", "/admin/namespace/delete",
            body={},
        )
        ok = status == 400
        detail = f"status={status}"
        if ok:
            body_ok, why = error_body_ok(resp)
            if body_ok:
                detail = "status=400, error + serverTime typed"
            else:
                ok = False; detail += f", {why}"
        record(name, ok, detail)

        # 负例：id 非整数 -> 400（A-11 补：type: integer；旧实现 int('abc')
        # 抛异常掐断连接、float 被静默截断）
        name = "POST /admin/namespace/delete -- 负例（id 非整数 -> 400）"
        status, resp, _ = http_request(
            base_url, "POST", "/admin/namespace/delete",
            body={"id": "abc"},
        )
        ok = status == 400
        detail = f"status={status}"
        if ok:
            body_ok, why = error_body_ok(resp)
            if body_ok:
                detail = "status=400, error + serverTime typed"
            else:
                ok = False; detail += f", {why}"
        record(name, ok, detail)
    else:
        record("POST /admin/namespace/delete -- 契约缺失", False, "openapi.yaml 中未定义此端点")

    # ========== POST /admin/namespace/rollback ==========
    if "/admin/namespace/rollback" in endpoints and "post" in endpoints["/admin/namespace/rollback"]:
        ep = endpoints["/admin/namespace/rollback"]["post"]

        # 正例
        name = "POST /admin/namespace/rollback -- 正例"
        status, resp, _ = http_request(
            base_url, "POST", "/admin/namespace/rollback",
            body={"version": 1},
        )
        ok = status == 200
        detail = f"status={status}"
        if ok and resp:
            for field in ep["required_fields"]:
                if field not in resp:
                    ok = False; detail += f", missing: {field}"
                    break
            if ok:
                detail = "status=200, all required fields present"
        record(name, ok, detail)

        # 负例：version 缺失 -> 400（A-11 补：RollbackRequest required=[version]，
        # 且版本回退是游标保护敏感操作——旧实现隐式回退到 v0 并返回 200）
        name = "POST /admin/namespace/rollback -- 负例（version 缺失 -> 400）"
        status, resp, _ = http_request(
            base_url, "POST", "/admin/namespace/rollback",
            body={},
        )
        ok = status == 400
        detail = f"status={status}"
        if ok:
            body_ok, why = error_body_ok(resp)
            if body_ok:
                detail = "status=400, error + serverTime typed"
            else:
                ok = False; detail += f", {why}"
        record(name, ok, detail)
    else:
        record("POST /admin/namespace/rollback -- 契约缺失", False, "openapi.yaml 中未定义此端点")

    # ========== namespace 版本回退语义验证 ==========
    if device_token and namespace_version:
        # 先 rollback 到低版本，再用高 since 做增量拉取，验证 resp.version < since
        name = "namespace 版本回退语义 -- rollback 后 version < since"
        http_request(
            base_url, "POST", "/admin/namespace/rollback",
            body={"version": 1},
        )
        status, resp, _ = http_request(
            base_url, "GET", f"/namespace?since={namespace_version}",
            headers={"Authorization": f"Bearer {device_token}"},
        )
        ok = status == 200
        detail = f"status={status}"
        if ok and resp:
            if resp.get("version", 0) < namespace_version:
                detail = f"resp.version={resp.get('version')} < since={namespace_version} (回退语义正确)"
            else:
                ok = False
                detail = f"resp.version={resp.get('version')} >= since={namespace_version} (回退未生效)"
        record(name, ok, detail)
    else:
        record("namespace 版本回退语义", False, "前置条件不满足（无 token 或无 version）")

    # ========== GET /health ==========
    if "/health" in endpoints and "get" in endpoints["/health"]:
        ep = endpoints["/health"]["get"]

        name = "GET /health -- 正例"
        status, resp, _ = http_request(base_url, "GET", "/health")
        ok = status == 200
        detail = f"status={status}"
        if ok and resp:
            for field in ep["required_fields"]:
                if field not in resp:
                    ok = False; detail += f", missing: {field}"
                    break
            if ok:
                if resp.get("status") != "ok":
                    ok = False; detail += ", status!=ok"
                else:
                    detail = "status=200, all required fields present"
        record(name, ok, detail)
    else:
        record("GET /health -- 契约缺失", False, "openapi.yaml 中未定义此端点")


    # ========== POST /admin/namespace/add-file（mock 约定端点，openapi 未收录） ==========
    # 说明：该端点只存在于 mock-control-plane/server.py（H4 边界用例注入），
    # docs/openapi.yaml 没有对应定义，因此不走 endpoints 判断，直接固定用例。
    # 是否补进 openapi.yaml 属 A 的领地，留待裁决。
    name = "POST /admin/namespace/add-file -- 正例（1024B -> 200）"
    status, resp, _ = http_request(
        base_url, "POST", "/admin/namespace/add-file",
        body={"name": "contract-file.bin", "size": 1024, "parentId": 1},
    )
    ok = status == 200
    detail = f"status={status}"
    added_id = None
    if ok:
        if not isinstance(resp, dict):
            ok = False; detail += ", response not object"
        elif resp.get("ok") is not True:
            ok = False; detail += f", ok={resp.get('ok')!r}"
        elif not isinstance(resp.get("id"), int):
            ok = False; detail += ", id missing or not int"
        elif resp.get("size") != 1024:
            ok = False; detail += f", size={resp.get('size')!r} != 1024"
        elif not isinstance(resp.get("sha256"), str) or len(resp["sha256"]) != 64:
            ok = False; detail += ", sha256 missing or not 64 hex chars"
        elif not isinstance(resp.get("serverTime"), int):
            ok = False; detail += ", serverTime not int"
        else:
            added_id = resp["id"]
            detail = (f"status=200, ok=true, id={added_id}, "
                      f"version={resp.get('version')}, sha256 len=64")
    record(name, ok, detail)

    # 正例：注入的文件可下载且头/体 sha256 一致
    if added_id is not None:
        name = "POST /admin/namespace/add-file -- 注入文件 /data 可下载且 sha 一致"
        status, body, headers = http_get_bytes(
            base_url, f"/data/{added_id}",
            headers={"Authorization": f"Bearer {device_token}"},
        )
        ok = status == 200
        detail = f"status={status}"
        if ok:
            got = hashlib.sha256(body).hexdigest()
            hdr = headers.get("x-content-sha256", "")
            if len(body) != 1024:
                ok = False; detail += f", body len={len(body)} != 1024"
            elif not hdr:
                ok = False; detail += ", missing X-Content-Sha256"
            elif got != hdr:
                ok = False; detail += f", body sha {got[:12]}.. != header {hdr[:12]}.."
            else:
                detail = f"status=200, {len(body)}B, sha256 body==header=={got[:12]}.."
        record(name, ok, detail)
    else:
        record("POST /admin/namespace/add-file -- 注入文件 /data 可下载且 sha 一致",
               False, "add-file 正例失败，无 id")

    # 正例：sha256Override 伪造 —— metadata 与 /data 真值分离（供客户端报错用例）
    name = "POST /admin/namespace/add-file -- sha256Override 伪造元数据（sha 分离）"
    fake = "0" * 64
    status, resp, _ = http_request(
        base_url, "POST", "/admin/namespace/add-file",
        body={"name": "contract-sha-mismatch.bin", "size": 256,
              "parentId": 1, "sha256Override": fake},
    )
    ok = status == 200
    detail = f"status={status}"
    fake_id = None
    if ok and isinstance(resp, dict):
        fake_id = resp.get("id")
        if resp.get("sha256") != fake:
            ok = False; detail += ", metadata sha256 != override"
        else:
            detail = f"status=200, id={fake_id}, metadata sha256 = override"
    if ok and fake_id is not None:
        st2, body2, hdrs2 = http_get_bytes(
            base_url, f"/data/{fake_id}",
            headers={"Authorization": f"Bearer {device_token}"},
        )
        real = hashlib.sha256(body2).hexdigest() if st2 == 200 else ""
        if st2 != 200:
            ok = False; detail += f", /data status={st2}"
        elif len(body2) != 256:
            ok = False; detail += f", /data len={len(body2)} != 256"
        elif hdrs2.get("x-content-sha256", "") == fake:
            ok = False; detail += ", /data header 也返回了伪造值（应返回真实值）"
        elif hdrs2.get("x-content-sha256") != real:
            ok = False; detail += ", /data header != 真值"
        else:
            detail += f", /data header 真值 {real[:12]}.. != 元数据伪造值"
    record(name, ok, detail)

    # 负例：缺 name -> 400
    name = "POST /admin/namespace/add-file -- 负例（缺 name -> 400）"
    status, resp, _ = http_request(
        base_url, "POST", "/admin/namespace/add-file",
        body={"size": 1024, "parentId": 1},
    )
    ok = status == 400
    detail = f"status={status}"
    if ok:
        body_ok, why = error_body_ok(resp)
        if body_ok:
            detail = "status=400, error + serverTime typed"
        else:
            ok = False; detail += f", {why}"
    record(name, ok, detail)

    # 负例：size 为负 -> 400
    name = "POST /admin/namespace/add-file -- 负例（size=-1 -> 400）"
    status, resp, _ = http_request(
        base_url, "POST", "/admin/namespace/add-file",
        body={"name": "neg-size.bin", "size": -1, "parentId": 1},
    )
    ok = status == 400
    detail = f"status={status}"
    if ok:
        body_ok, why = error_body_ok(resp)
        if body_ok:
            detail = "status=400, error + serverTime typed"
        else:
            ok = False; detail += f", {why}"
    record(name, ok, detail)

    # 负例：parentId 不存在 -> 404
    name = "POST /admin/namespace/add-file -- 负例（parentId=9999 -> 404）"
    status, resp, _ = http_request(
        base_url, "POST", "/admin/namespace/add-file",
        body={"name": "orphan.bin", "size": 16, "parentId": 9999},
    )
    ok = status == 404
    detail = f"status={status}"
    if ok:
        body_ok, why = error_body_ok(resp)
        if body_ok:
            detail = "status=404, error + serverTime typed"
        else:
            ok = False; detail += f", {why}"
    record(name, ok, detail)


# ---- 主流程 ----
def main():
    print("=" * 60)
    print("StorPool OpenAPI 契约一致性检查")
    print("=" * 60)

    # 1. 解析 openapi.yaml
    print("\n[1] 解析 openapi.yaml...")
    endpoints, schemas_required = load_openapi()
    endpoint_count = sum(len(methods) for methods in endpoints.values())
    print(f"  提取端点: {len(endpoints)} paths, {endpoint_count} methods")
    for path, methods in sorted(endpoints.items()):
        for method, info in sorted(methods.items()):
            print(f"    {method.upper()} {path} -> responses={info['responses']}, "
                  f"required={info['required_fields']}, security={info['security']}")

    # 2. 启动 mock server
    print("\n[2] 启动 mock server...")
    port = find_free_port()
    base_url = f"http://127.0.0.1:{port}"
    proc = subprocess.Popen(
        [sys.executable, MOCK_SERVER_PATH, str(port)],
        stdout=subprocess.PIPE, stderr=subprocess.PIPE,
        cwd=os.path.dirname(MOCK_SERVER_PATH),
    )

    try:
        # 等待 server 就绪
        time.sleep(1.0)
        for attempt in range(10):
            try:
                status, _, _ = http_request(base_url, "GET", "/health", timeout=2)
                if status == 200:
                    break
            except Exception:
                time.sleep(0.5)
        else:
            print("  [ERROR] mock server 启动失败")
            proc.kill()
            sys.exit(1)

        print(f"  mock server 就绪: {base_url}")

        # 3. 逐端点验证
        print("\n[3] 契约验证...")
        run_checks(base_url, endpoints, schemas_required)

    finally:
        # 4. 关闭 mock server
        proc.terminate()
        try:
            proc.wait(timeout=5)
        except subprocess.TimeoutExpired:
            proc.kill()

    # 5. 汇总
    print("\n" + "=" * 60)
    passed = sum(1 for _, p, _ in _results if p)
    failed = sum(1 for _, p, _ in _results if not p)
    total = len(_results)
    print(f"汇总: {passed} PASS / {failed} FAIL / {total} TOTAL")

    if failed > 0:
        print("\n失败用例:")
        for name, p, detail in _results:
            if not p:
                print(f"  [FAIL] {name} -- {detail}")

    print("=" * 60)
    sys.exit(0 if failed == 0 else 1)


if __name__ == "__main__":
    main()