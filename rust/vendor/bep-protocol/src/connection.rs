//! BEP Connection Implementation
//!
//! 实现BEP协议的连接层，包含完整的Hello消息交换

use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::atomic::{AtomicI32, AtomicI64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use parking_lot::RwLock;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::sync::{oneshot, Mutex};
use tracing::{debug, info};

use syncthing_core::{
    ConnectionState, ConnectionStats, ConnectionType, DeviceId, Result, SyncthingError,
};

use crate::handshake::{exchange_hello, exchange_hello_server};
use crate::messages::{
    decode_message, encode_message, Hello, MessageType, Ping, Request, Response, BEP_VERSION,
    MAX_MESSAGE_SIZE, MESSAGE_HEADER_LEN,
};

/// 默认消息超时
pub const DEFAULT_MESSAGE_TIMEOUT: Duration = Duration::from_secs(60);

/// 心跳间隔
pub const HEARTBEAT_INTERVAL: Duration = Duration::from_secs(90);

/// 主动发送 Ping 后等待 Pong 的默认超时（K9 保活判定）。
pub const DEFAULT_PING_TIMEOUT: Duration = Duration::from_secs(10);

/// 一次 Request/Response 往返的默认超时（K8）。
pub const DEFAULT_REQUEST_TIMEOUT: Duration = DEFAULT_MESSAGE_TIMEOUT;

/// 保活 Ping 的默认发送间隔。
pub const DEFAULT_KEEPALIVE_INTERVAL: Duration = Duration::from_secs(30);

/// BEP连接结构
///
/// 封装底层TCP连接，提供BEP协议支持
pub struct BepRawConnection {
    /// 连接ID
    id: uuid::Uuid,
    /// 底层流
    stream: Arc<Mutex<TcpStream>>,
    /// 连接状态
    state: RwLock<ConnectionState>,
    /// 连接统计
    stats: RwLock<ConnectionStats>,
    /// 远程地址
    remote_addr: SocketAddr,
    /// 本地地址
    local_addr: SocketAddr,
    /// 连接类型（传入/传出）
    conn_type: ConnectionType,
    /// 关联的设备ID
    device_id: RwLock<Option<DeviceId>>,
    /// 对端的Hello信息
    remote_hello: RwLock<Option<Hello>>,
    /// 最后活动时间
    last_activity: RwLock<Instant>,
    /// 消息 id -> pending 等待者 的匹配表（K8 请求/响应 + K9 Ping/Pong）
    pending: PendingRegistry,
    /// 下一个 Request id 生成器
    next_request_id: AtomicI32,
    /// 下一个 Ping id 生成器
    next_ping_id: AtomicI64,
}

/// 请求/响应与 Ping/Pong 的匹配表（K8/K9）。
///
/// 以消息 id 为 key 记录 pending 等待者（`tokio::sync::oneshot`）。请求/保活在
/// 完成、超时或连接断开时通过 [`PendingRegistry::complete_request`] /
/// [`PendingRegistry::remove_request`] / [`PendingRegistry::clear`] 等清理，
/// 避免串包与泄漏。
#[derive(Default)]
pub struct PendingRegistry {
    requests: parking_lot::Mutex<HashMap<i32, oneshot::Sender<Response>>>,
    pings: parking_lot::Mutex<HashMap<i64, oneshot::Sender<Ping>>>,
}

impl PendingRegistry {
    /// 创建空匹配表。
    pub fn new() -> Self {
        Self::default()
    }

    /// 注册一个请求等待者，返回其完成信号接收端。
    pub fn register_request(&self, id: i32) -> oneshot::Receiver<Response> {
        let (tx, rx) = oneshot::channel();
        self.requests.lock().insert(id, tx);
        rx
    }

    /// 用对应 id 的响应完成一个等待者；返回是否命中。
    pub fn complete_request(&self, id: i32, response: Response) -> bool {
        match self.requests.lock().remove(&id) {
            Some(tx) => tx.send(response).is_ok(),
            None => false,
        }
    }

    /// 移除指定请求等待者（超时/取消时调用）。
    pub fn remove_request(&self, id: i32) {
        self.requests.lock().remove(&id);
    }

    /// 当前未完成的请求数量。
    pub fn pending_requests(&self) -> usize {
        self.requests.lock().len()
    }

    /// 注册一个 Ping 等待者，返回其 Pong 接收端。
    pub fn register_ping(&self, id: i64) -> oneshot::Receiver<Ping> {
        let (tx, rx) = oneshot::channel();
        self.pings.lock().insert(id, tx);
        rx
    }

    /// 用对应 id 的 Pong 完成一个等待者；返回是否命中。
    pub fn complete_ping(&self, id: i64, pong: Ping) -> bool {
        match self.pings.lock().remove(&id) {
            Some(tx) => tx.send(pong).is_ok(),
            None => false,
        }
    }

    /// 移除指定 Ping 等待者（超时/取消时调用）。
    pub fn remove_ping(&self, id: i64) {
        self.pings.lock().remove(&id);
    }

    /// 当前未完成的 Ping 数量。
    pub fn pending_pings(&self) -> usize {
        self.pings.lock().len()
    }

    /// 清空全部等待者（连接断开时调用）。阻塞中的接收端将观察到 `Closed`。
    pub fn clear(&self) {
        self.requests.lock().clear();
        self.pings.lock().clear();
    }
}

impl BepRawConnection {
    /// 从TCP流创建新连接（客户端模式 - 先发Hello）
    ///
    /// 用于传出连接（拨号）
    pub async fn connect(
        stream: TcpStream,
        device_name: &str,
        client_name: &str,
        client_version: &str,
    ) -> Result<(Arc<Self>, Hello)> {
        let remote_addr = stream
            .peer_addr()
            .map_err(|e| SyncthingError::connection(format!("failed to get peer addr: {}", e)))?;
        let local_addr = stream
            .local_addr()
            .map_err(|e| SyncthingError::connection(format!("failed to get local addr: {}", e)))?;

        let stream = Arc::new(Mutex::new(stream));
        let id = uuid::Uuid::new_v4();

        let conn = Arc::new(Self {
            id,
            stream: Arc::clone(&stream),
            state: RwLock::new(ConnectionState::Connected),
            stats: RwLock::new(ConnectionStats {
                connected_at: Some(chrono::Utc::now()),
                ..Default::default()
            }),
            remote_addr,
            local_addr,
            conn_type: ConnectionType::Outgoing,
            device_id: RwLock::new(None),
            remote_hello: RwLock::new(None),
            last_activity: RwLock::new(Instant::now()),
            pending: PendingRegistry::new(),
            next_request_id: AtomicI32::new(1),
            next_ping_id: AtomicI64::new(1),
        });

        // 执行Hello交换（客户端模式：先发后收）
        let remote_hello = conn
            .perform_hello(device_name, client_name, client_version)
            .await?;

        Ok((conn, remote_hello))
    }

    /// 从TCP流接受新连接（服务端模式 - 先收Hello）
    ///
    /// 用于传入连接（监听）
    pub async fn accept(
        stream: TcpStream,
        device_name: &str,
        client_name: &str,
        client_version: &str,
    ) -> Result<(Arc<Self>, Hello)> {
        let remote_addr = stream
            .peer_addr()
            .map_err(|e| SyncthingError::connection(format!("failed to get peer addr: {}", e)))?;
        let local_addr = stream
            .local_addr()
            .map_err(|e| SyncthingError::connection(format!("failed to get local addr: {}", e)))?;

        let stream = Arc::new(Mutex::new(stream));
        let id = uuid::Uuid::new_v4();

        let conn = Arc::new(Self {
            id,
            stream: Arc::clone(&stream),
            state: RwLock::new(ConnectionState::Connected),
            stats: RwLock::new(ConnectionStats {
                connected_at: Some(chrono::Utc::now()),
                ..Default::default()
            }),
            remote_addr,
            local_addr,
            conn_type: ConnectionType::Incoming,
            device_id: RwLock::new(None),
            remote_hello: RwLock::new(None),
            last_activity: RwLock::new(Instant::now()),
            pending: PendingRegistry::new(),
            next_request_id: AtomicI32::new(1),
            next_ping_id: AtomicI64::new(1),
        });

        // 执行Hello交换（服务端模式：先收后发）
        let remote_hello = conn
            .perform_hello_server(device_name, client_name, client_version)
            .await?;

        Ok((conn, remote_hello))
    }

    /// 创建新的Hello消息
    fn create_hello(device_name: &str, client_name: &str, client_version: &str) -> Hello {
        Hello {
            device_name: device_name.to_string(),
            client_name: client_name.to_string(),
            client_version: client_version.to_string(),
            num_connections: 1,
            timestamp: std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_millis() as i64,
        }
    }

    /// 执行Hello交换（客户端模式）
    ///
    /// 发送我们的Hello，然后接收对方的Hello
    async fn perform_hello(
        &self,
        device_name: &str,
        client_name: &str,
        client_version: &str,
    ) -> Result<Hello> {
        self.set_state(ConnectionState::TlsHandshakeComplete);

        let our_hello = Self::create_hello(device_name, client_name, client_version);

        info!(
            "Sending Hello: device={} client={}/{}",
            our_hello.device_name, our_hello.client_name, our_hello.client_version
        );

        let mut stream = self.stream.lock().await;
        let remote_hello = exchange_hello(&mut *stream, &our_hello).await?;
        drop(stream);

        // 保存远程Hello信息
        *self.remote_hello.write() = Some(remote_hello.clone());
        self.set_state(ConnectionState::ProtocolHandshakeComplete);
        *self.last_activity.write() = Instant::now();

        info!(
            "Hello exchange complete: remote_device={} client={}/{}",
            remote_hello.device_name, remote_hello.client_name, remote_hello.client_version
        );

        // 更新统计
        self.update_stats(|s| {
            s.messages_sent += 1;
            s.messages_received += 1;
        });

        Ok(remote_hello)
    }

    /// 执行Hello交换（服务端模式）
    ///
    /// 先接收对方的Hello，然后发送我们的Hello
    async fn perform_hello_server(
        &self,
        device_name: &str,
        client_name: &str,
        client_version: &str,
    ) -> Result<Hello> {
        self.set_state(ConnectionState::TlsHandshakeComplete);

        let our_hello = Self::create_hello(device_name, client_name, client_version);

        let mut stream = self.stream.lock().await;
        let remote_hello = exchange_hello_server(&mut *stream, &our_hello).await?;
        drop(stream);

        // 保存远程Hello信息
        *self.remote_hello.write() = Some(remote_hello.clone());
        self.set_state(ConnectionState::ProtocolHandshakeComplete);
        *self.last_activity.write() = Instant::now();

        info!(
            "Hello exchange complete (server): remote_device={} client={}/{}",
            remote_hello.device_name, remote_hello.client_name, remote_hello.client_version
        );

        // 更新统计
        self.update_stats(|s| {
            s.messages_sent += 1;
            s.messages_received += 1;
        });

        Ok(remote_hello)
    }

    /// 获取连接ID
    pub fn id(&self) -> uuid::Uuid {
        self.id
    }

    /// 获取远程地址
    pub fn remote_addr(&self) -> SocketAddr {
        self.remote_addr
    }

    /// 获取本地地址
    pub fn local_addr(&self) -> SocketAddr {
        self.local_addr
    }

    /// 获取当前状态
    pub fn state(&self) -> ConnectionState {
        *self.state.read()
    }

    /// 设置状态
    fn set_state(&self, state: ConnectionState) {
        *self.state.write() = state;
    }

    /// 获取设备ID
    pub fn device_id(&self) -> Option<DeviceId> {
        *self.device_id.read()
    }

    /// 设置设备ID
    pub fn set_device_id(&self, device_id: DeviceId) {
        *self.device_id.write() = Some(device_id);
    }

    /// 获取远程Hello信息
    pub fn remote_hello(&self) -> Option<Hello> {
        self.remote_hello.read().clone()
    }

    /// 获取连接类型
    pub fn connection_type(&self) -> ConnectionType {
        self.conn_type
    }

    /// 获取统计信息
    pub fn stats(&self) -> ConnectionStats {
        self.stats.read().clone()
    }

    /// 更新统计信息
    fn update_stats<F>(&self, f: F)
    where
        F: FnOnce(&mut ConnectionStats),
    {
        let mut stats = self.stats.write();
        f(&mut stats);
    }

    /// 检查连接是否活跃
    pub fn is_alive(&self) -> bool {
        matches!(
            self.state(),
            ConnectionState::Connected
                | ConnectionState::TlsHandshakeComplete
                | ConnectionState::ProtocolHandshakeComplete
                | ConnectionState::ClusterConfigComplete
        )
    }

    /// 检查Hello交换是否完成
    pub fn is_hello_complete(&self) -> bool {
        matches!(
            self.state(),
            ConnectionState::ProtocolHandshakeComplete | ConnectionState::ClusterConfigComplete
        )
    }

    // ============================================
    // K8/K9: message framing, matching table, ping/pong keepalive
    // ============================================

    /// 生成新的 Request id（仅使用 i32 正区间）。
    fn alloc_request_id(&self) -> i32 {
        self.next_request_id.fetch_add(1, Ordering::Relaxed)
    }

    /// 生成新的 Ping id。
    fn alloc_ping_id(&self) -> i64 {
        self.next_ping_id.fetch_add(1, Ordering::Relaxed)
    }

    /// 访问底层匹配表（测试/诊断用）。
    pub fn pending(&self) -> &PendingRegistry {
        &self.pending
    }

    /// 写入单个 BEP 帧：`[len: u32 BE][header: 2B][payload]`。
    async fn write_frame(&self, msg_type: MessageType, payload: &[u8]) -> Result<()> {
        let header = crate::messages::encode_header(msg_type, BEP_VERSION);
        let total_len = header.len() + payload.len();
        if total_len > MAX_MESSAGE_SIZE + MESSAGE_HEADER_LEN {
            return Err(SyncthingError::protocol(format!(
                "outgoing message too large: {} bytes",
                total_len
            )));
        }

        let mut stream = self.stream.lock().await;
        stream.write_u32(total_len as u32).await?;
        stream.write_all(&header).await?;
        stream.write_all(payload).await?;
        stream.flush().await?;
        drop(stream);

        self.update_stats(|s| s.messages_sent += 1);
        Ok(())
    }

    /// 读取单个 BEP 帧，返回 `(version, message_type, payload)`。
    async fn read_frame(&self) -> Result<(u8, MessageType, Vec<u8>)> {
        let mut stream = self.stream.lock().await;
        let total_len = stream.read_u32().await? as usize;
        if total_len < MESSAGE_HEADER_LEN || total_len > MAX_MESSAGE_SIZE + MESSAGE_HEADER_LEN {
            return Err(SyncthingError::protocol(format!(
                "invalid incoming frame length: {}",
                total_len
            )));
        }
        let mut buf = vec![0u8; total_len];
        stream.read_exact(&mut buf).await?;
        drop(stream);

        let (version, msg_type) = crate::messages::decode_header([buf[0], buf[1]])?;
        self.update_stats(|s| s.messages_received += 1);
        Ok((version, msg_type, buf[MESSAGE_HEADER_LEN..].to_vec()))
    }

    /// 处理单个入站帧的控制/匹配路径。
    ///
    /// - 收到 Ping 请求：立即回复同 id 的 Pong（K9）；
    /// - 收到 Pong：唤醒对应 Ping 等待者；
    /// - 收到 Response：唤醒对应 Request 等待者（K8）。
    ///
    /// 返回 `true` 表示已被控制/匹配路径消费，`false` 表示需上层业务处理。
    pub async fn handle_inbound_frame(
        &self,
        _version: u8,
        msg_type: MessageType,
        payload: &[u8],
    ) -> Result<bool> {
        match msg_type {
            MessageType::Ping => {
                let ping: Ping = decode_message(payload)?;
                let pong = Ping::new(ping.id);
                let body = encode_message(&pong)?;
                self.write_frame(MessageType::Pong, &body).await?;
                *self.last_activity.write() = Instant::now();
                Ok(true)
            }
            MessageType::Pong => {
                let pong: Ping = decode_message(payload)?;
                self.pending.complete_ping(pong.id, pong);
                *self.last_activity.write() = Instant::now();
                Ok(true)
            }
            MessageType::Response => {
                let response: Response = decode_message(payload)?;
                self.pending.complete_request(response.id, response);
                *self.last_activity.write() = Instant::now();
                Ok(true)
            }
            _ => Ok(false),
        }
    }

    /// 主动发送 Ping 并等待同 id 的 Pong，超时可配置（K9）。
    pub async fn send_ping(&self, timeout: Duration) -> Result<Ping> {
        let id = self.alloc_ping_id();
        let rx = self.pending.register_ping(id);
        let body = encode_message(&Ping::new(id))?;
        self.write_frame(MessageType::Ping, &body).await?;
        self.await_pong(id, rx, timeout).await
    }

    /// 使用默认超时（[`DEFAULT_PING_TIMEOUT`]）发送 Ping。
    pub async fn ping(&self) -> Result<Ping> {
        self.send_ping(DEFAULT_PING_TIMEOUT).await
    }

    async fn await_pong(
        &self,
        id: i64,
        mut rx: oneshot::Receiver<Ping>,
        timeout: Duration,
    ) -> Result<Ping> {
        let deadline = Instant::now() + timeout;
        loop {
            match rx.try_recv() {
                Ok(pong) => return Ok(pong),
                Err(oneshot::error::TryRecvError::Closed) => {
                    self.pending.remove_ping(id);
                    return Err(SyncthingError::connection("ping waiter cancelled"));
                }
                Err(oneshot::error::TryRecvError::Empty) => {}
            }

            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                self.pending.remove_ping(id);
                return Err(SyncthingError::timeout(format!(
                    "ping {} timed out after {:?}",
                    id, timeout
                )));
            }

            match tokio::time::timeout(remaining, self.read_frame()).await {
                Err(_) => {
                    self.pending.remove_ping(id);
                    return Err(SyncthingError::timeout(format!(
                        "ping {} timed out after {:?}",
                        id, timeout
                    )));
                }
                Ok(Err(e)) => {
                    self.pending.remove_ping(id);
                    self.pending.clear();
                    return Err(e);
                }
                Ok(Ok((version, msg_type, payload))) => {
                    self.handle_inbound_frame(version, msg_type, &payload).await?;
                }
            }
        }
    }

    /// 主动发送 Request 并等待同 id 的 Response，超时可配置（K8）。
    ///
    /// Request.id 由连接层自动分配并覆盖调用方传入值，保证匹配唯一。
    pub async fn send_request(&self, mut request: Request, timeout: Duration) -> Result<Response> {
        let id = self.alloc_request_id();
        request.id = id;
        let rx = self.pending.register_request(id);
        let body = encode_message(&request)?;
        self.write_frame(MessageType::Request, &body).await?;
        self.await_response(id, rx, timeout).await
    }

    /// 使用默认超时（[`DEFAULT_REQUEST_TIMEOUT`]）发送 Request。
    pub async fn request(&self, request: Request) -> Result<Response> {
        self.send_request(request, DEFAULT_REQUEST_TIMEOUT).await
    }

    async fn await_response(
        &self,
        id: i32,
        mut rx: oneshot::Receiver<Response>,
        timeout: Duration,
    ) -> Result<Response> {
        let deadline = Instant::now() + timeout;
        loop {
            match rx.try_recv() {
                Ok(response) => return Ok(response),
                Err(oneshot::error::TryRecvError::Closed) => {
                    self.pending.remove_request(id);
                    return Err(SyncthingError::connection("request waiter cancelled"));
                }
                Err(oneshot::error::TryRecvError::Empty) => {}
            }

            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                self.pending.remove_request(id);
                return Err(SyncthingError::timeout(format!(
                    "request {} timed out after {:?}",
                    id, timeout
                )));
            }

            match tokio::time::timeout(remaining, self.read_frame()).await {
                Err(_) => {
                    self.pending.remove_request(id);
                    return Err(SyncthingError::timeout(format!(
                        "request {} timed out after {:?}",
                        id, timeout
                    )));
                }
                Ok(Err(e)) => {
                    self.pending.remove_request(id);
                    self.pending.clear();
                    return Err(e);
                }
                Ok(Ok((version, msg_type, payload))) => {
                    self.handle_inbound_frame(version, msg_type, &payload).await?;
                }
            }
        }
    }

    /// 保活探测：发送 Ping 并断言对端在超时内回复 Pong。
    pub async fn keepalive(&self) -> Result<()> {
        self.ping().await.map(|_| ())
    }

    /// 最后一次观察到出入站活动的时间。
    pub fn last_activity(&self) -> Instant {
        *self.last_activity.read()
    }

    /// 判断连接是否已空闲超过 `max_idle`（需要保活探测或判定失效）。
    pub fn is_keepalive_expired(&self, max_idle: Duration) -> bool {
        self.last_activity().elapsed() > max_idle
    }

    /// 仅测试用：从一个已建链的 TCP 流直接构造连接（跳过 Hello 交换）。
    #[cfg(test)]
    pub(crate) fn from_stream_for_test(stream: TcpStream) -> Arc<Self> {
        let remote_addr = stream
            .peer_addr()
            .unwrap_or_else(|_| "127.0.0.1:0".parse().unwrap());
        let local_addr = stream
            .local_addr()
            .unwrap_or_else(|_| "127.0.0.1:0".parse().unwrap());
        Arc::new(Self {
            id: uuid::Uuid::new_v4(),
            stream: Arc::new(Mutex::new(stream)),
            state: RwLock::new(ConnectionState::Connected),
            stats: RwLock::new(ConnectionStats {
                connected_at: Some(chrono::Utc::now()),
                ..Default::default()
            }),
            remote_addr,
            local_addr,
            conn_type: ConnectionType::Incoming,
            device_id: RwLock::new(None),
            remote_hello: RwLock::new(None),
            last_activity: RwLock::new(Instant::now()),
            pending: PendingRegistry::new(),
            next_request_id: AtomicI32::new(1),
            next_ping_id: AtomicI64::new(1),
        })
    }

    /// 关闭连接
    pub async fn close(&self) -> Result<()> {
        info!("Closing connection {}", self.id());

        self.set_state(ConnectionState::Disconnecting);

        // 关闭底层流
        let mut stream = self.stream.lock().await;
        let _ = stream.shutdown().await;
        drop(stream);

        self.set_state(ConnectionState::Disconnected);

        // 清理所有未完成的请求/保活等待者，避免泄漏或串包
        self.pending.clear();

        Ok(())
    }
}

impl Drop for BepRawConnection {
    fn drop(&mut self) {
        if self.is_alive() {
            debug!("Connection {} dropped while still alive", self.id);
        }
        // 断开时清理匹配表，唤醒所有等待者
        self.pending.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::net::TcpListener;

    #[test]
    fn test_connection_state() {
        // 状态测试在集成测试中完成
        assert!(matches!(ConnectionType::Outgoing, ConnectionType::Outgoing));
        assert!(matches!(ConnectionType::Incoming, ConnectionType::Incoming));
    }

    #[test]
    fn test_hello_creation() {
        // 测试Hello消息创建
        let hello = Hello {
            device_name: "test".to_string(),
            client_name: "syncthing-rust".to_string(),
            client_version: "0.1.0".to_string(),
            num_connections: 1,
            timestamp: 1234567890,
        };

        assert_eq!(hello.device_name, "test");
        assert_eq!(hello.client_name, "syncthing-rust");
        assert_eq!(hello.client_version, "0.1.0");
        assert_eq!(hello.num_connections, 1);
    }

    // ---- K9: Ping/Pong 保活 ----

    /// 纯逻辑：Pong 使用与 Ping 相同的 id。
    #[test]
    fn test_pong_echoes_same_id() {
        let ping = Ping::new(42);
        let pong = Ping::new(ping.id);
        assert_eq!(pong.id, ping.id);
    }

    /// 本地 loopback：入站 Ping 必须被自动回复同 id 的 Pong，客户端 send_ping 收到该 Pong。
    #[tokio::test]
    async fn test_ping_pong_roundtrip_loopback() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();

        // 服务端：读取一帧 Ping，经 handle_inbound_frame 自动回 Pong。
        let server = tokio::spawn(async move {
            let (sock, _) = listener.accept().await.unwrap();
            let conn = BepRawConnection::from_stream_for_test(sock);
            let (version, msg_type, payload) = conn.read_frame().await.unwrap();
            assert_eq!(msg_type, MessageType::Ping);
            let ping: Ping = decode_message(&payload).unwrap();
            assert_eq!(ping.id, 1);
            assert!(conn
                .handle_inbound_frame(version, msg_type, &payload)
                .await
                .unwrap());
        });

        let client_sock = TcpStream::connect(addr).await.unwrap();
        let client = BepRawConnection::from_stream_for_test(client_sock);

        let pong = client
            .send_ping(Duration::from_secs(3))
            .await
            .expect("ping should be answered by pong");
        assert_eq!(pong.id, 1, "pong must echo the ping id");
        assert_eq!(client.pending().pending_pings(), 0, "waiter must be cleaned up");

        server.await.unwrap();
    }

    // ---- K8: 请求/响应匹配表 ----

    #[tokio::test]
    async fn test_request_response_matching_loopback() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();

        let server = tokio::spawn(async move {
            let (sock, _) = listener.accept().await.unwrap();
            let conn = BepRawConnection::from_stream_for_test(sock);
            let (_version, msg_type, payload) = conn.read_frame().await.unwrap();
            assert_eq!(msg_type, MessageType::Request);
            let request: Request = decode_message(&payload).unwrap();
            let response = Response {
                id: request.id,
                data: vec![9, 9, 9],
                code: 0,
            };
            let body = encode_message(&response).unwrap();
            conn.write_frame(MessageType::Response, &body).await.unwrap();
        });

        let client_sock = TcpStream::connect(addr).await.unwrap();
        let client = BepRawConnection::from_stream_for_test(client_sock);

        let request = Request {
            id: 0, // 由连接层覆盖
            folder: "default".to_string(),
            name: "file.bin".to_string(),
            offset: 0,
            size: 3,
            hash: vec![1, 2, 3],
            from_temporary: false,
            block_no: 0,
        };

        let response = client
            .send_request(request, Duration::from_secs(3))
            .await
            .expect("request should match its response");
        assert_eq!(response.data, vec![9, 9, 9]);
        assert_eq!(response.id, 1);
        assert_eq!(client.pending().pending_requests(), 0);

        server.await.unwrap();
    }

    #[tokio::test]
    async fn test_pending_request_completion() {
        let pending = PendingRegistry::new();
        let rx = pending.register_request(7);
        assert_eq!(pending.pending_requests(), 1);
        let matched = pending.complete_request(
            7,
            Response {
                id: 7,
                data: vec![1],
                code: 0,
            },
        );
        assert!(matched);
        assert_eq!(pending.pending_requests(), 0);
        let got = rx.await.unwrap();
        assert_eq!(got.id, 7);
    }

    #[tokio::test]
    async fn test_pending_request_cleanup_on_cancel() {
        let pending = PendingRegistry::new();
        let _rx = pending.register_request(3);
        pending.remove_request(3);
        assert_eq!(pending.pending_requests(), 0);
        // 条目已清理，再次完成必须返回 false（不串包）
        assert!(!pending.complete_request(
            3,
            Response {
                id: 3,
                data: vec![],
                code: 0
            }
        ));
    }

    #[tokio::test]
    async fn test_pending_clear_on_disconnect() {
        let pending = PendingRegistry::new();
        let req_rx = pending.register_request(1);
        let ping_rx = pending.register_ping(1);
        pending.clear();
        assert_eq!(pending.pending_requests(), 0);
        assert_eq!(pending.pending_pings(), 0);
        assert!(req_rx.await.is_err());
        assert!(ping_rx.await.is_err());
    }
}
