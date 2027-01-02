//! B-11：bep-protocol 集成测试（KNOWN_ISSUES K20：tests/ 目录缺失）。
//!
//! 只用 crate 公开 API（`BepRawConnection::connect/accept`、`handshake::*`、
//! `messages::*` 编解码与限流配置等），覆盖：
//! - Hello 交换（客户端/服务端两种模式 + `exchange_hello`/`exchange_hello_server` 路径）
//! - Ping/Pong 保活（双向）
//! - 多条 Request 流水线并发在途、乱序应答按 id 匹配、超时隔离
//! - ClusterConfig 交换（连接层 unconsumed 通道 + duplex 直接交换）与载荷校验负例
//! - 入站帧速率限制触发（共享 reader 洪水路径 + 触发后快速失败）
//!
//! 全部走本地 loopback TCP（127.0.0.1:0）或 tokio 内存 duplex，不依赖外网与
//! 真实 Syncthing 对端。src 内部测试专用的 `from_stream_for_test` 等
//! `#[cfg(test)] pub(crate)` 项不可见于集成测试，因此对端角色由本文件内的
//! 手工帧读写 helper 扮演。

use std::time::{Duration, Instant};

use bep_protocol::connection::{BepRawConnection, InboundRateLimit};
use bep_protocol::handshake::{
    exchange_cluster_config, recv_cluster_config, recv_hello, send_cluster_config, send_hello,
};
use bep_protocol::messages::{
    decode_header, decode_message, encode_header, encode_message, ClusterConfig, Hello,
    MessageType, Ping, Request, Response, WireDevice, WireFolder, BEP_VERSION, DEVICE_ID_LEN,
    MESSAGE_HEADER_LEN,
};
use syncthing_core::{ConnectionState, ConnectionType, DeviceId, SyncthingError};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

// ============================================
// helpers：对端角色（手工 BEP 帧读写）
// ============================================

fn hello_for(name: &str) -> Hello {
    Hello {
        device_name: name.to_string(),
        client_name: "syncthing-rust-integration".to_string(),
        client_version: "0.1.0".to_string(),
        num_connections: 1,
        timestamp: 7_000_000_000,
    }
}

/// 构造测试 Request：`name` 同时作为期望回显的响应载荷。
fn request_for(name: &str) -> Request {
    Request {
        id: 0, // 由连接层覆盖为唯一 in-flight id
        folder: "default".to_string(),
        name: name.to_string(),
        offset: 0,
        size: name.len() as i32,
        hash: vec![],
        from_temporary: false,
        block_no: 0,
    }
}

/// 结构合法的 ClusterConfig 样本（device id 为 32 字节）。
fn sample_config(owner: &str) -> ClusterConfig {
    ClusterConfig {
        folders: vec![WireFolder {
            id: format!("folder-{owner}"),
            label: owner.to_string(),
            r#type: 0,         // SendReceive
            stop_reason: 0,    // Running
            devices: vec![WireDevice {
                id: vec![0x22; DEVICE_ID_LEN],
                name: owner.to_string(),
                addresses: vec!["dynamic".to_string()],
                compression: 0, // Metadata
                cert_name: String::new(),
                max_sequence: 0,
                introducer: false,
                index_id: 0,
                skip_introduction_removals: false,
                encryption_password_token: Vec::new(),
            }],
        }],
        secondary: false,
    }
}

/// 手工写一帧 BEP：`[len: u32 BE][header: 2B][payload]`。
async fn raw_write_frame(stream: &mut TcpStream, msg_type: MessageType, payload: &[u8]) {
    let header = encode_header(msg_type, BEP_VERSION);
    let total_len = (header.len() + payload.len()) as u32;
    stream.write_u32(total_len).await.unwrap();
    stream.write_all(&header).await.unwrap();
    stream.write_all(payload).await.unwrap();
    stream.flush().await.unwrap();
}

/// 手工读一帧 BEP，返回 `(version, message_type, payload)`。
async fn raw_read_frame(stream: &mut TcpStream) -> (u8, MessageType, Vec<u8>) {
    let total_len = stream.read_u32().await.unwrap() as usize;
    assert!(
        total_len >= MESSAGE_HEADER_LEN,
        "peer sent an undersized frame: {total_len}"
    );
    let mut buf = vec![0u8; total_len];
    stream.read_exact(&mut buf).await.unwrap();
    let (version, msg_type) = decode_header([buf[0], buf[1]]).unwrap();
    (version, msg_type, buf[MESSAGE_HEADER_LEN..].to_vec())
}

/// 以“对端 Syncthing”身份完成一次服务端式 Hello 交换（先收后发），
/// 随后挂起保持连接，直到测试结束任务被取消。
async fn serve_manual_hello(listener: TcpListener, peer_hello: Hello) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let (mut sock, _) = listener.accept().await.unwrap();
        let _client_hello = recv_hello(&mut sock).await.unwrap();
        send_hello(&mut sock, &peer_hello).await.unwrap();
        // 保持 socket 存活，等测试结束后随任务取消一起释放。
        tokio::time::sleep(Duration::from_secs(60)).await;
    })
}

// ============================================
// 1. Hello 交换：BepRawConnection::connect（客户端模式，先发后收）
// ============================================

#[tokio::test]
async fn test_connect_exchanges_hello_over_loopback_tcp() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let server = serve_manual_hello(listener, hello_for("peer-device")).await;

    let sock = TcpStream::connect(addr).await.unwrap();
    let (conn, remote_hello) =
        BepRawConnection::connect(sock, "local-device", "syncthing-rust", "0.1.0")
            .await
            .expect("connect must complete the hello exchange");

    // 对端 Hello 已落盘并与访问器一致（K12 状态整合）。
    assert_eq!(remote_hello.device_name, "peer-device");
    let stored = conn.remote_hello().expect("remote_hello populated");
    assert_eq!(stored, remote_hello);
    assert_eq!(conn.connection_type(), ConnectionType::Outgoing);
    assert_eq!(conn.state(), ConnectionState::ProtocolHandshakeComplete);
    assert!(conn.is_alive());
    assert!(conn.is_hello_complete());
    // Hello 载荷不含设备 ID：初始 None，由上层注入。
    assert_eq!(conn.device_id(), None);
    let id = DeviceId::from_bytes_array([0x11; DEVICE_ID_LEN]);
    conn.set_device_id(id);
    assert_eq!(conn.device_id(), Some(id));

    let stats = conn.stats();
    assert!(stats.messages_sent >= 1 && stats.messages_received >= 1);

    conn.close().await.unwrap();
    assert_eq!(conn.state(), ConnectionState::Disconnected);
    assert!(!conn.is_hello_complete());
    server.abort();
}

// ============================================
// 2. Hello 交换 + Ping/Pong：BepRawConnection::accept（服务端模式，先收后发）
// ============================================

#[tokio::test]
async fn test_accept_serves_bidirectional_ping_pong_over_loopback_tcp() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();

    // 服务端：走真实 accept 握手，随后主动两轮 Ping 保活（等待 raw 端回 Pong）。
    let server = tokio::spawn(async move {
        let (sock, _) = listener.accept().await.unwrap();
        let (conn, hello) =
            BepRawConnection::accept(sock, "accept-server", "syncthing-go", "1.27.0")
                .await
                .expect("accept must exchange hello in server mode");
        assert_eq!(hello.device_name, "raw-client");
        assert_eq!(conn.connection_type(), ConnectionType::Incoming);
        assert!(conn.is_alive());
        assert!(conn.is_hello_complete());
        let p1 = conn.ping().await.expect("first keepalive ping answered");
        let p2 = conn.ping().await.expect("second keepalive ping answered");
        assert_eq!((p1.id, p2.id), (1, 2), "ping ids must increase and echo");
        assert_eq!(conn.pending().pending_pings(), 0);
        conn
    });

    // 对端（raw）：客户端模式交换 Hello，然后逐帧应答服务端 Ping。
    let mut client = TcpStream::connect(addr).await.unwrap();
    send_hello(&mut client, &hello_for("raw-client")).await.unwrap();
    let srv_hello = recv_hello(&mut client).await.unwrap();
    assert_eq!(srv_hello.device_name, "accept-server");
    assert_eq!(srv_hello.client_name, "syncthing-go");

    for expected_id in 1i64..=2 {
        let (version, msg_type, payload) = raw_read_frame(&mut client).await;
        assert_eq!(version, BEP_VERSION);
        assert_eq!(msg_type, MessageType::Ping);
        let ping: Ping = decode_message(&payload).unwrap();
        assert_eq!(ping.id, expected_id);
        let body = encode_message(&Ping::new(ping.id)).unwrap();
        raw_write_frame(&mut client, MessageType::Pong, &body).await;
    }

    // 反方向：raw 端主动 Ping，服务端共享 reader 必须自动回同 id 的 Pong（K9）。
    let body = encode_message(&Ping::new(100)).unwrap();
    raw_write_frame(&mut client, MessageType::Ping, &body).await;
    let (version, msg_type, payload) = raw_read_frame(&mut client).await;
    assert_eq!(version, BEP_VERSION);
    assert_eq!(msg_type, MessageType::Pong);
    assert_eq!(decode_message::<Ping>(&payload).unwrap().id, 100);

    drop(client);
    let conn = server.await.unwrap();

    // 对端断开后，reader 必须观察 EOF 并把状态同步为终态（K12）。
    let deadline = Instant::now() + Duration::from_secs(3);
    while conn.is_alive() && Instant::now() < deadline {
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert!(!conn.is_alive(), "reader must observe peer disconnect");
    assert_eq!(conn.state(), ConnectionState::Disconnected);
}

// ============================================
// 3. Hello 异常路径：非法 magic 必须拒绝握手
// ============================================

/// 旧版本协议 magic：错误信息必须点名 older version，便于运维定位。
#[tokio::test]
async fn test_connect_rejects_old_protocol_magic() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        let (mut sock, _) = listener.accept().await.unwrap();
        let _client_hello = recv_hello(&mut sock).await.unwrap();
        // 回应旧协议 magic（0x00010000），不发送任何 Hello 体。
        sock.write_u32(0x0001_0000).await.unwrap();
        sock.write_u16(0).await.unwrap();
        sock.flush().await.unwrap();
        tokio::time::sleep(Duration::from_secs(60)).await;
    });

    let sock = TcpStream::connect(addr).await.unwrap();
    let err = BepRawConnection::connect(sock, "local", "syncthing-rust", "0.1.0")
        .await
        .err()
        .expect("old magic must abort the handshake");
    assert!(
        err.to_string().contains("older version"),
        "error should name the old protocol explicitly, got: {err}"
    );
    server.abort();
}

/// 完全意外的 magic：必须报 unexpected magic 而非 panic 或静默接受。
#[tokio::test]
async fn test_connect_rejects_unexpected_magic() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        let (mut sock, _) = listener.accept().await.unwrap();
        let _client_hello = recv_hello(&mut sock).await.unwrap();
        sock.write_u32(0xDEAD_BEEF).await.unwrap();
        sock.write_u16(0).await.unwrap();
        sock.flush().await.unwrap();
        tokio::time::sleep(Duration::from_secs(60)).await;
    });

    let sock = TcpStream::connect(addr).await.unwrap();
    let err = BepRawConnection::connect(sock, "local", "syncthing-rust", "0.1.0")
        .await
        .err()
        .expect("garbage magic must abort the handshake");
    assert!(
        err.to_string().contains("unexpected magic"),
        "error should report the magic mismatch, got: {err}"
    );
    server.abort();
}

// ============================================
// 4. 多条 Request 流水线：乱序应答仍按 id 匹配（K7/K8）
// ============================================

#[tokio::test]
async fn test_pipelined_requests_match_by_id_out_of_order() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();

    // 服务端：收齐 5 条 Request 后按到达顺序的逆序应答（data 回显 name）。
    let server = tokio::spawn(async move {
        let (mut sock, _) = listener.accept().await.unwrap();
        let _client_hello = recv_hello(&mut sock).await.unwrap();
        send_hello(&mut sock, &hello_for("peer")).await.unwrap();

        let mut requests = Vec::new();
        while requests.len() < 5 {
            let (version, msg_type, payload) = raw_read_frame(&mut sock).await;
            assert_eq!(version, BEP_VERSION);
            assert_eq!(msg_type, MessageType::Request);
            requests.push(decode_message::<Request>(&payload).unwrap());
        }
        for request in requests.into_iter().rev() {
            let response = Response {
                id: request.id,
                data: request.name.into_bytes(),
                code: 0,
            };
            let body = encode_message(&response).unwrap();
            raw_write_frame(&mut sock, MessageType::Response, &body).await;
        }
        // 保持连接，等待主线程收齐应答。
        tokio::time::sleep(Duration::from_secs(60)).await;
        sock
    });

    let sock = TcpStream::connect(addr).await.unwrap();
    let (client, _) = BepRawConnection::connect(sock, "pipeline-client", "syncthing-rust", "0.1.0")
        .await
        .unwrap();

    // 五条请求并发在途：单条未应答前必须发出后续帧（流水线哨兵——
    // 若实现退化为串行等待，本用例会因服务端等满 5 条才应答而死锁超时）。
    let (r1, r2, r3, r4, r5) = tokio::join!(
        client.send_request(request_for("alpha"), Duration::from_secs(5)),
        client.send_request(request_for("bravo"), Duration::from_secs(5)),
        client.send_request(request_for("charlie"), Duration::from_secs(5)),
        client.send_request(request_for("delta"), Duration::from_secs(5)),
        client.send_request(request_for("echo"), Duration::from_secs(5)),
    );

    let mut ids = Vec::new();
    for (response, name) in [
        (r1, "alpha"),
        (r2, "bravo"),
        (r3, "charlie"),
        (r4, "delta"),
        (r5, "echo"),
    ] {
        let response =
            response.unwrap_or_else(|e| panic!("request {name} failed on the pipeline: {e}"));
        assert_eq!(
            response.data,
            name.as_bytes(),
            "response payload must not be crossed between in-flight requests"
        );
        ids.push(response.id);
    }
    ids.sort();
    ids.dedup();
    assert_eq!(ids.len(), 5, "each in-flight request must own a unique id");
    assert_eq!(client.pending().pending_requests(), 0, "waiters all cleaned up");
    server.abort();
}

// ============================================
// 5. 流水线超时隔离：一条超时不伤其它请求、不撕坏字节流（异常路径）
// ============================================

#[tokio::test]
async fn test_pipeline_timeout_is_isolated_over_tcp() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();

    // 服务端：故意忽略 name=="slow" 的请求，其余三条正常回显。
    let server = tokio::spawn(async move {
        let (mut sock, _) = listener.accept().await.unwrap();
        let _client_hello = recv_hello(&mut sock).await.unwrap();
        send_hello(&mut sock, &hello_for("peer")).await.unwrap();

        let mut answered = 0;
        while answered < 3 {
            let (_version, _msg_type, payload) = raw_read_frame(&mut sock).await;
            let request = decode_message::<Request>(&payload).unwrap();
            if request.name == "slow" {
                continue; // 永不应答
            }
            let response = Response {
                id: request.id,
                data: request.name.into_bytes(),
                code: 0,
            };
            let body = encode_message(&response).unwrap();
            raw_write_frame(&mut sock, MessageType::Response, &body).await;
            answered += 1;
        }
        tokio::time::sleep(Duration::from_secs(60)).await;
        sock
    });

    let sock = TcpStream::connect(addr).await.unwrap();
    let (client, _) = BepRawConnection::connect(sock, "timeout-client", "syncthing-rust", "0.1.0")
        .await
        .unwrap();

    let (fast1, fast2, slow, fast3) = tokio::join!(
        client.send_request(request_for("fast1"), Duration::from_secs(5)),
        client.send_request(request_for("fast2"), Duration::from_secs(5)),
        client.send_request(request_for("slow"), Duration::from_millis(300)),
        client.send_request(request_for("fast3"), Duration::from_secs(5)),
    );

    for (response, name) in [(fast1, "fast1"), (fast2, "fast2"), (fast3, "fast3")] {
        let response =
            response.unwrap_or_else(|e| panic!("sibling request {name} must survive: {e}"));
        assert_eq!(response.data, name.as_bytes());
    }

    let err = slow.expect_err("unanswered request must time out");
    assert!(
        matches!(err, SyncthingError::Timeout { .. }),
        "expected timeout error, got {err:?}"
    );
    assert_eq!(
        client.pending().pending_requests(),
        0,
        "timed-out waiter must remove only its own entry"
    );

    // 超时未撕坏流水线：后续请求仍能正常发出并在自身超时点干净返回
    //（服务端应答完 3 条后不再回复，这里只要求按超时归因失败且等待者清理干净——
    // 若字节流被上一条超时破坏，报错会是 connection/io 而非 timeout）。
    let err = client
        .send_request(request_for("after-timeout"), Duration::from_millis(400))
        .await
        .expect_err("server stops answering after 3 responses; request must hit its own timeout");
    assert!(
        matches!(err, SyncthingError::Timeout { .. }),
        "stream must stay intact after a sibling timeout, got {err:?}"
    );
    assert_eq!(client.pending().pending_requests(), 0);

    server.abort();
}

// ============================================
// 6. ClusterConfig：经连接层 unconsumed 通道交付上层并校验（K10/K7）
// ============================================

#[tokio::test]
async fn test_cluster_config_frame_is_buffered_for_upper_layer() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();

    // 服务端：握手 → 应答客户端首个 Ping（启动共享 reader）→ 下发 ClusterConfig 帧。
    let server = tokio::spawn(async move {
        let (mut sock, _) = listener.accept().await.unwrap();
        let _client_hello = recv_hello(&mut sock).await.unwrap();
        send_hello(&mut sock, &hello_for("cfg-peer")).await.unwrap();

        let (_version, msg_type, payload) = raw_read_frame(&mut sock).await;
        assert_eq!(msg_type, MessageType::Ping);
        let ping: Ping = decode_message(&payload).unwrap();
        let body = encode_message(&Ping::new(ping.id)).unwrap();
        raw_write_frame(&mut sock, MessageType::Pong, &body).await;

        let config = sample_config("remote");
        let payload = encode_message(&config).unwrap();
        raw_write_frame(&mut sock, MessageType::ClusterConfig, &payload).await;

        tokio::time::sleep(Duration::from_secs(60)).await;
        sock
    });

    let sock = TcpStream::connect(addr).await.unwrap();
    let (conn, _) = BepRawConnection::connect(sock, "cfg-client", "syncthing-rust", "0.1.0")
        .await
        .unwrap();

    // send_ping 懒启动共享 reader；Pong 由控制路径消费，不占 unconsumed。
    let pong = conn.send_ping(Duration::from_secs(3)).await.expect("pong answered");
    assert_eq!(pong.id, 1);

    // ClusterConfig 属业务帧：reader 不匹配任何等待者，必须缓存待上层取走。
    let deadline = Instant::now() + Duration::from_secs(3);
    while conn.unconsumed_frame_count() == 0 && Instant::now() < deadline {
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    let (version, msg_type, payload) = conn
        .take_unconsumed_frame()
        .expect("ClusterConfig frame must be buffered for the upper layer");
    assert_eq!(version, BEP_VERSION);
    assert_eq!(msg_type, MessageType::ClusterConfig);
    let received: ClusterConfig = decode_message(&payload).unwrap();
    received.validate().expect("frame must carry a valid ClusterConfig");
    assert_eq!(received.folders.len(), 1);
    assert_eq!(received.folders[0].id, "folder-remote");
    assert_eq!(conn.pending().pending_requests(), 0);

    server.abort();
}

// ============================================
// 7. ClusterConfig：duplex 直接交换 + 校验负例（K10/K11）
// ============================================

#[tokio::test]
async fn test_cluster_config_roundtrip_and_validation_negatives() {
    // 正常路径：duplex 内存管道上双向交换。
    let (mut alice, mut bob) = tokio::io::duplex(8192);
    let bob_handle = tokio::spawn(async move {
        let received = recv_cluster_config(&mut bob).await.unwrap();
        send_cluster_config(&mut bob, &sample_config("reply-owner")).await.unwrap();
        received
    });
    let from_bob = exchange_cluster_config(&mut alice, &sample_config("alice"))
        .await
        .expect("valid configs must round-trip");
    assert_eq!(from_bob.folders[0].id, "folder-reply-owner");
    let from_alice = bob_handle.await.unwrap();
    assert_eq!(from_alice.folders[0].id, "folder-alice");

    // 负例 1：重复 folder id —— 发送前 validate 必须拦截且不写出任何字节。
    let mut dup = sample_config("dup");
    let duplicated_folder = dup.folders[0].clone();
    dup.folders.push(duplicated_folder);
    let mut buf = Vec::new();
    let err = send_cluster_config(&mut buf, &dup)
        .await
        .expect_err("duplicate folder id must be rejected")
        .to_string();
    assert!(err.contains("duplicate folder id"), "{err}");
    assert!(buf.is_empty(), "rejected config must not reach the wire");

    // 负例 2：空 folder id。
    let mut empty = sample_config("e");
    empty.folders[0].id = String::new();
    assert!(empty.validate().is_err(), "empty folder id must be rejected");

    // 负例 3：device id 长度非法。
    let mut bad_device = sample_config("bad");
    bad_device.folders[0].devices[0].id = vec![0x33; 16];
    let err = bad_device
        .validate()
        .expect_err("short device id must be rejected")
        .to_string();
    assert!(err.contains("device id must be 32 bytes"), "{err}");

    // 负例 4：入站帧头携带不受支持的协议版本 —— 必须显式拒绝（K11）。
    let config = sample_config("versioned");
    let payload = encode_message(&config).unwrap();
    let wrong_version_header = encode_header(MessageType::ClusterConfig, 2);
    let mut hostile: Vec<u8> = Vec::new();
    hostile.extend_from_slice(&((wrong_version_header.len() + payload.len()) as u32).to_be_bytes());
    hostile.extend_from_slice(&wrong_version_header);
    hostile.extend_from_slice(&payload);
    let err = recv_cluster_config(&mut &hostile[..])
        .await
        .expect_err("version 2 frame must be rejected")
        .to_string();
    assert!(err.contains("unsupported BEP protocol version"), "{err}");
}

// ============================================
// 8. 入站速率限制：帧洪水触发共享 reader 断连（K17，异常路径）
// ============================================

#[tokio::test]
async fn test_inbound_rate_limit_flood_trips_shared_reader() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let (probe_tx, probe_rx) = tokio::sync::oneshot::channel::<()>();

    // 服务端：握手 → 应答首个 Ping → 挂起等主线程装好限速后再发起 Ping 洪水。
    let server = tokio::spawn(async move {
        let (mut sock, _) = listener.accept().await.unwrap();
        let _client_hello = recv_hello(&mut sock).await.unwrap();
        send_hello(&mut sock, &hello_for("flooder")).await.unwrap();

        let (_version, msg_type, payload) = raw_read_frame(&mut sock).await;
        assert_eq!(msg_type, MessageType::Ping);
        let ping: Ping = decode_message(&payload).unwrap();
        let body = encode_message(&Ping::new(ping.id)).unwrap();
        raw_write_frame(&mut sock, MessageType::Pong, &body).await;

        let _ = probe_rx.await;
        // 洪水：持续灌入远超速配额度的合法 Ping 帧。
        for id in 1i64..=12 {
            let body = encode_message(&Ping::new(id)).unwrap();
            let header = encode_header(MessageType::Ping, BEP_VERSION);
            let total_len = (header.len() + body.len()) as u32;
            if sock.write_u32(total_len).await.is_err()
                || sock.write_all(&header).await.is_err()
                || sock.write_all(&body).await.is_err()
            {
                break; // 客户端已断开：洪水写入失败即预期终点之一
            }
            let _ = sock.flush().await;
        }
        sock
    });

    let sock = TcpStream::connect(addr).await.unwrap();
    let (client, _) = BepRawConnection::connect(sock, "flood-client", "syncthing-rust", "0.1.0")
        .await
        .unwrap();

    // 首个往返：验证正常流量在默认限速下不受影响，并借此启动共享 reader。
    let pong = client
        .send_ping(Duration::from_secs(3))
        .await
        .expect("normal keepalive traffic must pass the default limit");
    assert_eq!(pong.id, 1);
    let stats = client.stats();
    assert!(
        stats.messages_sent >= 2 && stats.messages_received >= 1,
        "normal keepalive traffic must be counted, got {stats:?}"
    );

    // 收紧限速（默认应远比这小）并确认 getter 回读一致。
    let default_limit = client.inbound_rate_limit();
    assert_eq!(
        default_limit.max_frames,
        bep_protocol::connection::DEFAULT_INBOUND_MAX_FRAMES
    );
    client.set_inbound_rate_limit(InboundRateLimit {
        max_frames: 4,
        window: Duration::from_secs(60),
    });
    assert_eq!(client.inbound_rate_limit().max_frames, 4);

    probe_tx.send(()).unwrap();

    // reader 在窗口配额打满后必须自行触发：连接进入 Disconnected。
    let deadline = Instant::now() + Duration::from_secs(3);
    while client.is_alive() && Instant::now() < deadline {
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert!(
        !client.is_alive(),
        "frame flood must trip the inbound rate limit via the shared reader"
    );
    assert_eq!(client.state(), ConnectionState::Disconnected);
    assert_eq!(client.pending().pending_requests(), 0);
    assert_eq!(client.pending().pending_pings(), 0);

    // 触发后出站快速失败（不再挂半死流等超时）。
    let err = client
        .send_ping(Duration::from_secs(5))
        .await
        .expect_err("send after rate-limit trip must fail fast");
    assert!(
        matches!(err, SyncthingError::Connection { .. }),
        "expected connection error, got {err:?}"
    );
    assert!(err.to_string().contains("not active"), "{err}");

    // 服务端洪水写入随客户端断链自然结束（写失败分支提前退出），不 panic。
    let _ = server.await;
}
