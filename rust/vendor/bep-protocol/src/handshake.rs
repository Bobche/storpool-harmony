//! BEP Protocol Handshake
//!
//! 实现BEP协议的Hello消息交换
//! 参考: syncthing/lib/protocol/bep_hello.go

use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tracing::{debug, info};

use crate::messages::{
    decode_header, decode_message, encode_header, encode_message, ClusterConfig, Hello,
    MessageType, BEP_VERSION, MAX_MESSAGE_SIZE, MESSAGE_HEADER_LEN,
};
use crate::{Result, SyncthingError};
use prost::Message;

/// Hello Magic Number (4 bytes, big-endian)
pub const HELLO_MAGIC: u32 = 0x2EA7D90B;

/// 最大Hello消息大小 (1KB)
pub const MAX_HELLO_SIZE: usize = 1024;

/// 旧版本协议Magic Number（用于错误检测）
const OLD_MAGIC_1: u32 = 0x00010000;
const OLD_MAGIC_2: u32 = 0x00010001;

/// 发送Hello消息
///
/// 消息格式:
/// ```text
/// [4 bytes]  Magic: 0x2EA7D90B
/// [2 bytes]  Length (big-endian)
/// [N bytes]  Protobuf encoded Hello message
/// ```
pub async fn send_hello<W: AsyncWrite + Unpin>(writer: &mut W, hello: &Hello) -> Result<()> {
    // 编码Hello消息
    let msg_bytes = hello.encode_to_vec();

    if msg_bytes.len() > MAX_HELLO_SIZE {
        return Err(SyncthingError::protocol(format!(
            "Hello too large: {} > {}",
            msg_bytes.len(),
            MAX_HELLO_SIZE
        )));
    }

    debug!(
        "Sending Hello: device={}, client={}/{}",
        hello.device_name, hello.client_name, hello.client_version
    );

    // 写入Magic (4 bytes, big-endian)
    writer.write_u32(HELLO_MAGIC).await?;

    // 写入长度 (2 bytes, big-endian)
    writer.write_u16(msg_bytes.len() as u16).await?;

    // 写入消息
    writer.write_all(&msg_bytes).await?;

    // 刷新
    writer.flush().await?;

    info!(
        "Hello sent: device={} client={}/{} num_connections={}",
        hello.device_name, hello.client_name, hello.client_version, hello.num_connections
    );

    Ok(())
}

/// 接收Hello消息
///
/// 读取并解码对端发送的Hello消息
pub async fn recv_hello<R: AsyncRead + Unpin>(reader: &mut R) -> Result<Hello> {
    // 读取Magic (4 bytes, big-endian)
    let magic = reader.read_u32().await?;

    if magic != HELLO_MAGIC {
        if magic == OLD_MAGIC_1 || magic == OLD_MAGIC_2 {
            return Err(SyncthingError::protocol(
                "the remote device speaks an older version of the protocol".to_string(),
            ));
        }
        return Err(SyncthingError::protocol(format!(
            "unexpected magic: expected 0x{:08X}, got 0x{:08X}",
            HELLO_MAGIC, magic
        )));
    }

    // 读取长度 (2 bytes, big-endian)
    let len = reader.read_u16().await? as usize;

    if len > MAX_HELLO_SIZE {
        return Err(SyncthingError::protocol(format!(
            "Hello too large: {} > {}",
            len, MAX_HELLO_SIZE
        )));
    }

    // 读取消息体
    let mut buf = vec![0u8; len];
    reader.read_exact(&mut buf).await?;

    // 解码Hello消息
    let hello = Hello::decode(&buf[..])
        .map_err(|e| SyncthingError::protocol(format!("hello decode: {}", e)))?;

    info!(
        "Hello received: device={} client={}/{} num_connections={} timestamp={}",
        hello.device_name,
        hello.client_name,
        hello.client_version,
        hello.num_connections,
        hello.timestamp
    );

    Ok(hello)
}

/// 交换Hello消息
///
/// 发送我们的Hello并接收对方的Hello
pub async fn exchange_hello<S: AsyncRead + AsyncWrite + Unpin>(
    stream: &mut S,
    our_hello: &Hello,
) -> Result<Hello> {
    // 发送我们的Hello
    send_hello(stream, our_hello).await?;

    // 接收对方的Hello
    let their_hello = recv_hello(stream).await?;

    info!(
        "Hello exchange complete: remote_device={}, client={}/{}",
        their_hello.device_name, their_hello.client_name, their_hello.client_version
    );

    Ok(their_hello)
}

/// 作为服务端交换Hello消息（先接收后发送）
///
/// 对于传入连接，我们需要先接收客户端的Hello，然后发送我们的响应
pub async fn exchange_hello_server<S: AsyncRead + AsyncWrite + Unpin>(
    stream: &mut S,
    our_hello: &Hello,
) -> Result<Hello> {
    // 先接收客户端的Hello
    let their_hello = recv_hello(stream).await?;

    // 然后发送我们的Hello
    send_hello(stream, our_hello).await?;

    info!(
        "Hello exchange complete (server): remote_device={}, client={}/{}",
        their_hello.device_name, their_hello.client_name, their_hello.client_version
    );

    Ok(their_hello)
}

// ============================================
// K10: ClusterConfig 交换（Hello 之后的第一条集群配置消息）
// ============================================

/// 发送 ClusterConfig（K10）。
///
/// 帧格式与连接层一致：`[len: u32 BE][header: 2B][payload]`，帧头版本固定
/// [`BEP_VERSION`]。发送前先经 [`ClusterConfig::validate`] 校验载荷语义，
/// 校验失败不写出任何字节。
pub async fn send_cluster_config<W: AsyncWrite + Unpin>(
    writer: &mut W,
    config: &ClusterConfig,
) -> Result<()> {
    config.validate()?;
    let payload = encode_message(config)?;
    let header = encode_header(MessageType::ClusterConfig, BEP_VERSION);
    let total_len = header.len() + payload.len();
    if total_len > MAX_MESSAGE_SIZE + MESSAGE_HEADER_LEN {
        return Err(SyncthingError::protocol(format!(
            "ClusterConfig too large: {} bytes",
            total_len
        )));
    }

    writer.write_u32(total_len as u32).await?;
    writer.write_all(&header).await?;
    writer.write_all(&payload).await?;
    writer.flush().await?;

    debug!(
        "ClusterConfig sent: {} folder(s), secondary={}",
        config.folders.len(),
        config.secondary
    );
    Ok(())
}

/// 接收 ClusterConfig（K10 + K11）。
///
/// 校验帧长上限、帧头协议版本（[`decode_header`] 对不受支持版本返回 protocol
/// 错误，不静默放行）、消息类型必须为 `ClusterConfig`，以及载荷语义
/// （[`ClusterConfig::validate`]）。
pub async fn recv_cluster_config<R: AsyncRead + Unpin>(reader: &mut R) -> Result<ClusterConfig> {
    let total_len = reader.read_u32().await? as usize;
    if total_len < MESSAGE_HEADER_LEN || total_len > MAX_MESSAGE_SIZE + MESSAGE_HEADER_LEN {
        return Err(SyncthingError::protocol(format!(
            "invalid ClusterConfig frame length: {}",
            total_len
        )));
    }
    let mut buf = vec![0u8; total_len];
    reader.read_exact(&mut buf).await?;

    let (version, msg_type) = decode_header([buf[0], buf[1]])?;
    if msg_type != MessageType::ClusterConfig {
        return Err(SyncthingError::protocol(format!(
            "expected ClusterConfig, got {:?}",
            msg_type
        )));
    }
    let config: ClusterConfig = decode_message(&buf[MESSAGE_HEADER_LEN..])?;
    config.validate()?;

    info!(
        "ClusterConfig received (version {}): {} folder(s), secondary={}",
        version,
        config.folders.len(),
        config.secondary
    );
    Ok(config)
}

/// 与对端交换 ClusterConfig：发送我方配置，随后接收对端配置（K10）。
pub async fn exchange_cluster_config<S: AsyncRead + AsyncWrite + Unpin>(
    stream: &mut S,
    our_config: &ClusterConfig,
) -> Result<ClusterConfig> {
    send_cluster_config(stream, our_config).await?;
    let their_config = recv_cluster_config(stream).await?;

    info!(
        "ClusterConfig exchange complete: {} local folder(s), {} remote folder(s)",
        our_config.folders.len(),
        their_config.folders.len()
    );
    Ok(their_config)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::messages::{Ping, WireDevice, WireFolder};

    #[tokio::test]
    async fn test_hello_roundtrip() {
        let hello = Hello {
            device_name: "test-device".to_string(),
            client_name: "syncthing-rust".to_string(),
            client_version: "0.1.0".to_string(),
            num_connections: 1,
            timestamp: 1234567890,
        };

        let mut buf = Vec::new();
        send_hello(&mut buf, &hello).await.unwrap();

        // 验证Magic
        assert_eq!(&buf[0..4], &[0x2E, 0xA7, 0xD9, 0x0B]);

        // 验证长度
        let len = u16::from_be_bytes([buf[4], buf[5]]) as usize;
        assert!(len > 0);

        let received = recv_hello(&mut &buf[..]).await.unwrap();
        assert_eq!(received.device_name, hello.device_name);
        assert_eq!(received.client_name, hello.client_name);
        assert_eq!(received.client_version, hello.client_version);
        assert_eq!(received.num_connections, hello.num_connections);
        assert_eq!(received.timestamp, hello.timestamp);
    }

    #[tokio::test]
    async fn test_exchange_hello() {
        let our_hello = Hello {
            device_name: "local-device".to_string(),
            client_name: "syncthing-rust".to_string(),
            client_version: "0.1.0".to_string(),
            num_connections: 1,
            timestamp: 1234567890,
        };

        // 模拟对端响应
        let their_hello = Hello {
            device_name: "remote-device".to_string(),
            client_name: "syncthing-go".to_string(),
            client_version: "1.27.0".to_string(),
            num_connections: 1,
            timestamp: 1234567891,
        };

        // 创建双向管道
        let (mut client, server) = tokio::io::duplex(1024);

        // 在单独任务中运行服务端
        let server_handle = tokio::spawn(async move {
            let mut server_clone = server;
            // 客户端先发Hello，所以服务端先接收
            let received = recv_hello(&mut server_clone).await.unwrap();
            // 然后发送响应
            send_hello(&mut server_clone, &their_hello).await.unwrap();
            received
        });

        // 客户端执行交换
        let result = exchange_hello(&mut client, &our_hello).await.unwrap();

        // 验证服务端收到的Hello
        let server_received = server_handle.await.unwrap();
        assert_eq!(server_received.device_name, "local-device");

        // 验证客户端收到的Hello
        assert_eq!(result.device_name, "remote-device");
        assert_eq!(result.client_name, "syncthing-go");
        assert_eq!(result.client_version, "1.27.0");
    }

    #[tokio::test]
    async fn test_invalid_magic() {
        let buf = [0x00, 0x00, 0x00, 0x00]; // Invalid magic
        let result = recv_hello(&mut &buf[..]).await;
        assert!(result.is_err());
    }

    #[tokio::test]
    async fn test_old_magic_error() {
        // 旧版本协议Magic Number应该返回特定错误
        let mut buf = Vec::new();
        buf.extend_from_slice(&0x00010000u32.to_be_bytes());

        let result = recv_hello(&mut &buf[..]).await;
        assert!(result.is_err());
        let err_msg = result.unwrap_err().to_string();
        assert!(
            err_msg.contains("older version"),
            "Error should mention older version: {}",
            err_msg
        );
    }

    #[tokio::test]
    async fn test_hello_too_large() {
        // 尝试发送超过最大大小的Hello消息
        let hello = Hello {
            device_name: "x".repeat(MAX_HELLO_SIZE + 1),
            client_name: String::new(),
            client_version: String::new(),
            num_connections: 0,
            timestamp: 0,
        };

        let mut buf = Vec::new();
        let result = send_hello(&mut buf, &hello).await;
        assert!(result.is_err());
        assert!(result.unwrap_err().to_string().contains("too large"));
    }

    #[test]
    fn test_magic_constants() {
        assert_eq!(HELLO_MAGIC, 0x2EA7D90B);
        assert_eq!(MAX_HELLO_SIZE, 1024);
    }

    // ---- K10/K11: ClusterConfig 交换 ----

    fn sample_config(name: &str) -> ClusterConfig {
        ClusterConfig {
            folders: vec![WireFolder {
                id: format!("folder-{}", name),
                label: name.to_string(),
                r#type: 0, // SendReceive
                stop_reason: 0, // Running
                devices: vec![WireDevice {
                    id: vec![0x22; 32],
                    name: name.to_string(),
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

    #[tokio::test]
    async fn test_exchange_cluster_config_roundtrip() {
        let (mut alice, mut bob) = tokio::io::duplex(4096);
        let alice_cc = sample_config("alice");
        let bob_cc = sample_config("bob");

        let bob_handle = tokio::spawn(async move {
            recv_cluster_config(&mut bob).await.unwrap();
            send_cluster_config(&mut bob, &bob_cc).await.unwrap();
        });

        // exchange：先发后收，与 bob 的先收后发对称
        let received = exchange_cluster_config(&mut alice, &alice_cc)
            .await
            .expect("cluster config exchange should succeed");
        assert_eq!(received.folders.len(), 1);
        assert_eq!(received.folders[0].id, "folder-bob");
        bob_handle.await.unwrap();
    }

    #[tokio::test]
    async fn test_recv_cluster_config_rejects_unsupported_version() {
        // K11：手工构造 version=2 的 ClusterConfig 帧，必须被明确拒绝而非静默放行
        let payload = encode_message(&sample_config("bad")).unwrap();
        let header = encode_header(MessageType::ClusterConfig, 2);
        let mut buf: Vec<u8> = Vec::new();
        buf.extend_from_slice(&((header.len() + payload.len()) as u32).to_be_bytes());
        buf.extend_from_slice(&header);
        buf.extend_from_slice(&payload);

        let err = recv_cluster_config(&mut &buf[..])
            .await
            .expect_err("version 2 frame must be rejected")
            .to_string();
        assert!(err.contains("unsupported BEP protocol version"), "{}", err);
    }

    #[tokio::test]
    async fn test_recv_cluster_config_rejects_wrong_type() {
        // 帧头类型不是 ClusterConfig 时必须报错
        let payload = encode_message(&Ping::new(1)).unwrap();
        let header = encode_header(MessageType::Ping, BEP_VERSION);
        let mut buf: Vec<u8> = Vec::new();
        buf.extend_from_slice(&((header.len() + payload.len()) as u32).to_be_bytes());
        buf.extend_from_slice(&header);
        buf.extend_from_slice(&payload);

        let err = recv_cluster_config(&mut &buf[..])
            .await
            .expect_err("Ping frame must be rejected")
            .to_string();
        assert!(err.contains("expected ClusterConfig"), "{}", err);
    }

    #[tokio::test]
    async fn test_send_cluster_config_validates_payload() {
        // 载荷校验失败时不得向流上写出任何字节
        let mut cc = sample_config("broken");
        cc.folders[0].devices[0].id = vec![0x33; 16]; // device id 长度非法
        let mut buf: Vec<u8> = Vec::new();
        let err = send_cluster_config(&mut buf, &cc)
            .await
            .expect_err("invalid device id must be rejected")
            .to_string();
        assert!(err.contains("device id must be 32 bytes"), "{}", err);
        assert!(buf.is_empty(), "no bytes may be written on validation failure");
    }

    #[tokio::test]
    async fn test_recv_cluster_config_rejects_bad_frame_length() {
        // 帧长上限（MAX_MESSAGE_SIZE + header）之外的长度必须拒绝
        let mut buf: Vec<u8> = Vec::new();
        buf.extend_from_slice(&((MAX_MESSAGE_SIZE + MESSAGE_HEADER_LEN + 1) as u32).to_be_bytes());
        let err = recv_cluster_config(&mut &buf[..])
            .await
            .expect_err("oversized frame length must be rejected")
            .to_string();
        assert!(err.contains("invalid ClusterConfig frame length"), "{}", err);

        // 帧长小于 header 长度同样非法
        let mut buf: Vec<u8> = Vec::new();
        buf.extend_from_slice(&1u32.to_be_bytes());
        let err = recv_cluster_config(&mut &buf[..])
            .await
            .expect_err("short frame length must be rejected")
            .to_string();
        assert!(err.contains("invalid ClusterConfig frame length"), "{}", err);
    }

    /// Integration test using an in-memory duplex pipe instead of real TCP sockets.
    #[tokio::test]
    async fn test_hello_over_memory_pipe() {
        // 注：原 `syncthing_test_utils::memory_pipe_pair` 未随 vendor 迁入本仓（该 crate
        // 不存在，导致 --tests 无法编译）。改用 tokio 自带的全双工内存管道，语义等价。
        let (mut alice, mut bob) = tokio::io::duplex(1024);

        let alice_hello = Hello {
            device_name: "alice".to_string(),
            client_name: "syncthing-rust".to_string(),
            client_version: "0.1.0".to_string(),
            num_connections: 1,
            timestamp: 1,
        };

        let bob_hello = Hello {
            device_name: "bob".to_string(),
            client_name: "syncthing-rust".to_string(),
            client_version: "0.1.0".to_string(),
            num_connections: 1,
            timestamp: 2,
        };

        let bob_handle = tokio::spawn(async move {
            let received = recv_hello(&mut bob).await.unwrap();
            send_hello(&mut bob, &bob_hello).await.unwrap();
            received
        });

        send_hello(&mut alice, &alice_hello).await.unwrap();
        let received = recv_hello(&mut alice).await.unwrap();

        let bob_received = bob_handle.await.unwrap();
        assert_eq!(bob_received.device_name, "alice");
        assert_eq!(received.device_name, "bob");
    }
}
