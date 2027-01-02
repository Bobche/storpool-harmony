//! BEP Connection Implementation
//!
//! 实现BEP协议的连接层，包含完整的Hello消息交换

use std::collections::{HashMap, VecDeque};
use std::net::SocketAddr;
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicI64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use parking_lot::RwLock;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{tcp, TcpStream};
use tokio::sync::{oneshot, Mutex};
use tokio::task::JoinHandle;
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

// ============================================
// K17: 入站帧速率限制（DoS 面）
// ============================================

/// 入站帧速率限制默认窗口。
pub const DEFAULT_INBOUND_RATE_WINDOW: Duration = Duration::from_secs(1);

/// 默认窗口内允许的入站帧上限。取值刻意宽松（2000 帧/秒），正常同步流量
/// 不会触发，仅拦截单方连接上的帧洪水。
pub const DEFAULT_INBOUND_MAX_FRAMES: u64 = 2000;

/// 可配置的入站帧速率限制（K17）。
///
/// 固定窗口计数：每 `window` 时段内至多接受 `max_frames` 个入站帧；超限
/// 立即返回 protocol 错误并断开连接/拒绝继续处理（reader 停用、pending
/// 清理、状态置 `Disconnected`）。默认 [`DEFAULT_INBOUND_MAX_FRAMES`] 帧 /
/// [`DEFAULT_INBOUND_RATE_WINDOW`]，正常用量不受影响。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InboundRateLimit {
    /// 窗口内允许的入站帧上限（`u64::MAX` 表示不限制）。
    pub max_frames: u64,
    /// 速率限制窗口长度。
    pub window: Duration,
}

impl Default for InboundRateLimit {
    fn default() -> Self {
        Self {
            max_frames: DEFAULT_INBOUND_MAX_FRAMES,
            window: DEFAULT_INBOUND_RATE_WINDOW,
        }
    }
}

impl InboundRateLimit {
    /// 不限速的显式构造（特殊场景/压测）。
    pub fn disabled() -> Self {
        Self {
            max_frames: u64::MAX,
            window: DEFAULT_INBOUND_RATE_WINDOW,
        }
    }
}

/// 固定窗口的入站帧计数器（[`InboundRateLimit`] 的执行体）。
#[derive(Debug, Clone)]
struct FrameRateLimiter {
    config: InboundRateLimit,
    window_started: Instant,
    seen: u64,
}

impl FrameRateLimiter {
    fn new(config: InboundRateLimit) -> Self {
        Self {
            config,
            window_started: Instant::now(),
            seen: 0,
        }
    }

    /// 登记一个入站帧。超出窗口配额时返回 protocol 错误（K17）。
    /// 违规后不改窗：后续帧继续被拒绝，直到连接被关闭。
    fn note_frame(&mut self, now: Instant) -> Result<()> {
        if self.config.max_frames == u64::MAX {
            return Ok(());
        }
        if now.duration_since(self.window_started) >= self.config.window {
            self.window_started = now;
            self.seen = 0;
        }
        self.seen += 1;
        if self.seen > self.config.max_frames {
            return Err(SyncthingError::protocol(format!(
                "inbound frame rate limit exceeded: {} frames within {:?} (limit {})",
                self.seen, self.config.window, self.config.max_frames
            )));
        }
        Ok(())
    }
}

/// BEP连接结构
///
/// 封装底层TCP连接，提供BEP协议支持
pub struct BepRawConnection {
    /// 连接ID
    id: uuid::Uuid,
    /// 底层流：读半部（K7 流水线的唯一读者是共享 reader 任务）
    read_half: Arc<Mutex<tcp::OwnedReadHalf>>,
    /// 底层流：写半部（与各等待者并发写头/载荷，永不与读互阻）
    write_half: Arc<Mutex<tcp::OwnedWriteHalf>>,
    /// 连接状态（K12：Arc 共享给 reader 任务，断链/限速时同步流转）
    state: Arc<RwLock<ConnectionState>>,
    /// 连接统计
    stats: Arc<RwLock<ConnectionStats>>,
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
    last_activity: Arc<RwLock<Instant>>,
    /// 消息 id -> pending 等待者 的匹配表（K8 请求/响应 + K9 Ping/Pong）
    pending: Arc<PendingRegistry>,
    /// 下一个 Request id 生成器
    next_request_id: AtomicI32,
    /// 下一个 Ping id 生成器
    next_ping_id: AtomicI64,
    /// K7 共享 reader 的运行标志：关闭/断开时置 false。
    reader: Arc<AtomicBool>,
    /// K7 共享 reader 的退出原因（等待方 oneshot Closed 时透传真实断链原因）。
    reader_error: Arc<RwLock<Option<String>>>,
    /// 未被控制/匹配路径消费的入站帧缓存（K7：业务帧不丢弃，等待层取走）。
    unconsumed: Arc<parking_lot::Mutex<VecDeque<(u8, MessageType, Vec<u8>)>>>,
    /// K7 共享 reader 任务是否已启动（懒启动、幂等）。
    reader_started: AtomicBool,
    /// K7 共享 reader 任务句柄（Drop 时 abort 释放共享子状态）。
    shared_reader: parking_lot::Mutex<Option<JoinHandle<()>>>,
    /// K17 入站帧速率限制计数器（reader 任务与手动帧处理路径共享）。
    rate: Arc<RwLock<FrameRateLimiter>>,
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

/// K7 流水线：reader 任务的共享视图。
///
/// reader 任务仅持有这些 Arc 子状态、不持有 `Arc<Self>`，因此：
/// - 任务与连接对象之间不形成引用环，断开/关闭后连接可正常 Drop；
/// - 由唯一 reader 任务从底层流串行读帧并按 id 分发给 [`PendingRegistry`]；
///   任何等待路径都不触碰字节流，单条请求超时/退出不会丢弃或撕坏
///   其它请求的帧（修正旧实现“等待方各自抢读 read_frame、超时取消
///   半途帧”的并发正确性问题）。
#[derive(Clone)]
struct ReaderHandle {
    read_half: Arc<Mutex<tcp::OwnedReadHalf>>,
    write_half: Arc<Mutex<tcp::OwnedWriteHalf>>,
    pending: Arc<PendingRegistry>,
    stats: Arc<RwLock<ConnectionStats>>,
    last_activity: Arc<RwLock<Instant>>,
    reader: Arc<AtomicBool>,
    reader_error: Arc<RwLock<Option<String>>>,
    unconsumed: Arc<parking_lot::Mutex<VecDeque<(u8, MessageType, Vec<u8>)>>>,
    /// K12：reader 观察到断链/致命错误时同步连接状态机。
    state: Arc<RwLock<ConnectionState>>,
    /// K17：每个入站帧先过入站速率限制，超限停用 reader 并断开连接。
    rate: Arc<RwLock<FrameRateLimiter>>,
}

impl ReaderHandle {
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

        let mut stream = self.write_half.lock().await;
        stream.write_u32(total_len as u32).await?;
        stream.write_all(&header).await?;
        stream.write_all(payload).await?;
        stream.flush().await?;
        drop(stream);

        let mut stats = self.stats.write();
        stats.messages_sent += 1;
        drop(stats);
        Ok(())
    }

    /// 读取单个 BEP 帧，返回 `(version, message_type, payload)`。
    async fn read_frame(&self) -> Result<(u8, MessageType, Vec<u8>)> {
        let mut stream = self.read_half.lock().await;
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
        let mut stats = self.stats.write();
        stats.messages_received += 1;
        drop(stats);
        Ok((version, msg_type, buf[MESSAGE_HEADER_LEN..].to_vec()))
    }

    /// 单个入站帧的控制/匹配路径（与 [`BepRawConnection::handle_inbound_frame`] 同语义）。
    async fn handle_inbound_frame(
        &self,
        _version: u8,
        msg_type: MessageType,
        payload: &[u8],
    ) -> Result<bool> {
        // K17：入站帧统一先过速率限制。超限即拒绝继续处理——停 reader、
        // 清等待者、状态置 Disconnected，并把原因写入 reader_error，使
        // 在途等待者经 Closed 感知真实断链原因。
        if let Err(limit_err) = self.rate.write().note_frame(Instant::now()) {
            *self.reader_error.write() = Some(limit_err.to_string());
            self.reader.store(false, Ordering::SeqCst);
            *self.state.write() = ConnectionState::Disconnected;
            self.pending.clear();
            debug!("inbound rate limit tripped: {}", limit_err);
            return Err(limit_err);
        }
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

    /// 读取一帧并执行控制/匹配路径。
    async fn read_and_dispatch(&self) -> Result<()> {
        let (version, msg_type, payload) = self.read_frame().await?;
        let consumed = self.handle_inbound_frame(version, msg_type, &payload).await?;
        if !consumed {
            // 未消费的业务帧（Index/ClusterConfig 等）入缓存不丢弃，等待层取走。
            self.unconsumed.lock().push_back((version, msg_type, payload));
        }
        Ok(())
    }

    /// K7 唯一读取循环：运行到流错误、解码失败、速率超限或外部停止。退出时
    /// 记录原因并清空匹配表——与旧实现“等待方读错误 → `pending.clear()`”
    /// 的断开清理语义一致，等待方将以 `Closed` 感知。
    ///
    /// K12：reader 观察到的断链/致命错误必须同步进连接状态机——状态置
    /// `Disconnected`、`is_alive()` 随即为 false，上层后续发送快速失败而非
    /// 在半死流上等待超时；并 shutdown 写半部向对端及时发出 FIN。
    async fn run(self) {
        while self.reader.load(Ordering::SeqCst) {
            if let Err(e) = self.read_and_dispatch().await {
                *self.reader_error.write() = Some(e.to_string());
                self.reader.store(false, Ordering::SeqCst);
                *self.state.write() = ConnectionState::Disconnected;
                self.pending.clear();
                let mut write_half = self.write_half.lock().await;
                let _ = write_half.shutdown().await;
                drop(write_half);
                debug!("pipelined reader stopped: {}", e);
                break;
            }
        }
    }
}

impl BepRawConnection {
    /// 从TCP流创建新连接（客户端模式 - 先发Hello）
    ///
    /// 用于传出连接（拨号）。K7：在完整流上完成 Hello 交换后把 TCP 拆成
    /// 读/写半部——此后唯一 reader 任务只占读半部，与各等待者的写路径
    /// 永不互阻。
    pub async fn connect(
        mut stream: TcpStream,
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

        // 执行Hello交换（客户端模式：先发后收）
        let our_hello = Self::create_hello(device_name, client_name, client_version);
        info!(
            "Sending Hello: device={} client={}/{}",
            our_hello.device_name, our_hello.client_name, our_hello.client_version
        );
        let remote_hello = exchange_hello(&mut stream, &our_hello).await?;

        // Hello 完成后拆分流：读半部交 reader 任务，写半部供帧发送。
        let (read_half, write_half) = stream.into_split();

        let id = uuid::Uuid::new_v4();
        // K7 流水线：reader 任务所需的共享子状态（不持有连接本体，避免引用环）
        let pending = Arc::new(PendingRegistry::new());
        let stats = Arc::new(RwLock::new(ConnectionStats {
            connected_at: Some(chrono::Utc::now()),
            ..Default::default()
        }));
        let last_activity = Arc::new(RwLock::new(Instant::now()));
        let reader = Arc::new(AtomicBool::new(true));
        let reader_error = Arc::new(RwLock::new(None));
        let unconsumed = Arc::new(parking_lot::Mutex::new(VecDeque::new()));
        // K12：状态机 Arc 化供 reader 任务同步；K17：默认宽松限速。
        let state = Arc::new(RwLock::new(ConnectionState::ProtocolHandshakeComplete));
        let rate = Arc::new(RwLock::new(FrameRateLimiter::new(InboundRateLimit::default())));

        let conn = Arc::new(Self {
            id,
            read_half: Arc::new(Mutex::new(read_half)),
            write_half: Arc::new(Mutex::new(write_half)),
            state,
            stats: stats.clone(),
            remote_addr,
            local_addr,
            conn_type: ConnectionType::Outgoing,
            // K12：Hello 载荷不含设备 ID——device_id 由上层（TLS/传输层
            // 对端身份）经 set_device_id 注入；握手完成判定只依赖
            // 状态机 + remote_hello（见 is_hello_complete）。
            device_id: RwLock::new(None),
            remote_hello: RwLock::new(Some(remote_hello.clone())),
            last_activity,
            pending,
            next_request_id: AtomicI32::new(1),
            next_ping_id: AtomicI64::new(1),
            reader,
            reader_error,
            unconsumed,
            reader_started: AtomicBool::new(false),
            shared_reader: parking_lot::Mutex::new(None),
            rate,
        });

        info!(
            "Hello exchange complete: remote_device={} client={}/{}",
            remote_hello.device_name, remote_hello.client_name, remote_hello.client_version
        );

        // 更新统计
        conn.update_stats(|s| {
            s.messages_sent += 1;
            s.messages_received += 1;
        });

        Ok((conn, remote_hello))
    }

    /// 从TCP流接受新连接（服务端模式 - 先收Hello）
    ///
    /// 用于传入连接（监听）。K7：Hello 完成后拆分流，读/写各持一把锁。
    pub async fn accept(
        mut stream: TcpStream,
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

        // 执行Hello交换（服务端模式：先收后发）
        let our_hello = Self::create_hello(device_name, client_name, client_version);
        let remote_hello = exchange_hello_server(&mut stream, &our_hello).await?;

        // Hello 完成后拆分流：读半部交 reader 任务，写半部供帧发送。
        let (read_half, write_half) = stream.into_split();

        let id = uuid::Uuid::new_v4();
        // K7 流水线：reader 任务所需的共享子状态（不持有连接本体，避免引用环）
        let pending = Arc::new(PendingRegistry::new());
        let stats = Arc::new(RwLock::new(ConnectionStats {
            connected_at: Some(chrono::Utc::now()),
            ..Default::default()
        }));
        let last_activity = Arc::new(RwLock::new(Instant::now()));
        let reader = Arc::new(AtomicBool::new(true));
        let reader_error = Arc::new(RwLock::new(None));
        let unconsumed = Arc::new(parking_lot::Mutex::new(VecDeque::new()));
        // K12：状态机 Arc 化供 reader 任务同步；K17：默认宽松限速。
        let state = Arc::new(RwLock::new(ConnectionState::ProtocolHandshakeComplete));
        let rate = Arc::new(RwLock::new(FrameRateLimiter::new(InboundRateLimit::default())));

        let conn = Arc::new(Self {
            id,
            read_half: Arc::new(Mutex::new(read_half)),
            write_half: Arc::new(Mutex::new(write_half)),
            state,
            stats: stats.clone(),
            remote_addr,
            local_addr,
            conn_type: ConnectionType::Incoming,
            // K12：device_id 由上层注入（见 connect() 同注释），握手完成
            // 判定只依赖状态机 + remote_hello。
            device_id: RwLock::new(None),
            remote_hello: RwLock::new(Some(remote_hello.clone())),
            last_activity,
            pending,
            next_request_id: AtomicI32::new(1),
            next_ping_id: AtomicI64::new(1),
            reader,
            reader_error,
            unconsumed,
            reader_started: AtomicBool::new(false),
            shared_reader: parking_lot::Mutex::new(None),
            rate,
        });

        info!(
            "Hello exchange complete (server): remote_device={} client={}/{}",
            remote_hello.device_name, remote_hello.client_name, remote_hello.client_version
        );

        // 更新统计
        conn.update_stats(|s| {
            s.messages_sent += 1;
            s.messages_received += 1;
        });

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
    ///
    /// K12：判定与 Hello 整合结果强一致——状态机已越过协议握手阶段，
    /// 且 `remote_hello` 确实持有对端 Hello（防御任何只推进状态而未
    /// 落 Hello 的路径；`connect`/`accept` 正常路径下两者同步成立）。
    pub fn is_hello_complete(&self) -> bool {
        matches!(
            self.state(),
            ConnectionState::ProtocolHandshakeComplete | ConnectionState::ClusterConfigComplete
        ) && self.remote_hello.read().is_some()
    }

    /// K17：配置本连接的入站帧速率限制（窗口/上限）。超限帧将被拒绝，
    /// reader 停止、连接状态置 `Disconnected`。配置后计数窗口重置。
    pub fn set_inbound_rate_limit(&self, limit: InboundRateLimit) {
        let mut rate = self.rate.write();
        rate.config = limit;
        rate.window_started = Instant::now();
        rate.seen = 0;
    }

    /// K17：读取当前入站帧速率限制配置。
    pub fn inbound_rate_limit(&self) -> InboundRateLimit {
        self.rate.read().config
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
        self.reader_view().write_frame(msg_type, payload).await
    }

    /// 读取单个 BEP 帧，返回 `(version, message_type, payload)`。
    ///
    /// K7 后等待路径不再抢读（帧由共享 reader 分发），保留本原语供
    /// 传入连接（接受方）等手动读帧角色与测试使用。
    #[allow(dead_code)]
    async fn read_frame(&self) -> Result<(u8, MessageType, Vec<u8>)> {
        self.reader_view().read_frame().await
    }

    /// 处理单个入站帧的控制/匹配路径。
    ///
    /// - 收到 Ping 请求：立即回复同 id 的 Pong（K9）；
    /// - 收到 Pong：唤醒对应 Ping 等待者；
    /// - 收到 Response：唤醒对应 Request 等待者（K8）。
    ///
    /// 返回 `true` 表示已被控制/匹配路径消费，`false` 表示需上层业务处理。
    /// K7 流水线下由共享 reader 统一调用；上层手动分发亦复用本入口。
    pub async fn handle_inbound_frame(
        &self,
        version: u8,
        msg_type: MessageType,
        payload: &[u8],
    ) -> Result<bool> {
        self.reader_view()
            .handle_inbound_frame(version, msg_type, payload)
            .await
    }

    /// 构造 reader 任务/帧读写原语共享的子状态视图。
    fn reader_view(&self) -> ReaderHandle {
        ReaderHandle {
            read_half: Arc::clone(&self.read_half),
            write_half: Arc::clone(&self.write_half),
            pending: Arc::clone(&self.pending),
            stats: Arc::clone(&self.stats),
            last_activity: Arc::clone(&self.last_activity),
            reader: Arc::clone(&self.reader),
            reader_error: Arc::clone(&self.reader_error),
            unconsumed: Arc::clone(&self.unconsumed),
            state: Arc::clone(&self.state),
            rate: Arc::clone(&self.rate),
        }
    }

    /// 启动 K7 唯一共享 reader 任务（懒启动、幂等）。
    ///
    /// 所有 `send_request`/`send_ping` 调用点保证启动，使多条 in-flight 请求
    /// 的响应由同一 reader 按 id 分发。无 tokio runtime 的纯同步环境退化为
    /// “等待方不触碰流”的纯等待语义，帧需上层手动经 [`Self::handle_inbound_frame`]
    /// 喂入。
    fn ensure_shared_reader(&self) {
        if tokio::runtime::Handle::try_current().is_err() {
            debug!(
                "Connection {}: no tokio runtime, pipelined reader not started",
                self.id
            );
            return;
        }
        if self.reader_started.swap(true, Ordering::SeqCst) {
            return;
        }
        let handle = tokio::spawn(ReaderHandle::run(self.reader_view()));
        *self.shared_reader.lock() = Some(handle);
    }

    /// 取走一帧 reader 未消费的入站帧（如 Index/ClusterConfig 等业务帧），交上层处理（K7）。
    pub fn take_unconsumed_frame(&self) -> Option<(u8, MessageType, Vec<u8>)> {
        self.unconsumed.lock().pop_front()
    }

    /// 当前缓存的未消费上层帧数量。
    pub fn unconsumed_frame_count(&self) -> usize {
        self.unconsumed.lock().len()
    }

    /// oneshot 被 Closed 时的等待方错误：reader 已知断链原因时构造为
    /// `io` 类错误（与旧实现“等待方 read 直接返回 io/disconnect 错误”
    /// 保持一致的外部观察），否则按原有文案返回连接错误（K7）。
    fn closed_error(&self, fallback: &str) -> SyncthingError {
        match self.reader_error.read().as_deref() {
            Some(reason) => SyncthingError::io(format!("{}: {}", fallback, reason)),
            None => SyncthingError::connection(fallback),
        }
    }

    /// K12：出站守卫——连接状态机处于终态（断开中/已断开/错误）时快速
    /// 返回连接错误，不再向已死的流写帧或挂起至超时。活跃态判定与
    /// [`Self::is_alive`] 一致，不改变既有正常路径语义。
    fn ensure_sendable(&self) -> Result<()> {
        if self.is_alive() {
            Ok(())
        } else {
            Err(SyncthingError::connection(format!(
                "connection {} is not active (state: {:?})",
                self.id,
                self.state()
            )))
        }
    }

    /// 主动发送 Ping 并等待同 id 的 Pong，超时可配置（K9）。
    ///
    /// K7：可与多条 Request 并发在途，由共享 reader 按 id 分发，互不串扰。
    pub async fn send_ping(&self, timeout: Duration) -> Result<Ping> {
        self.ensure_sendable()?;
        self.ensure_shared_reader();
        let id = self.alloc_ping_id();
        let rx = self.pending.register_ping(id);
        let body = match encode_message(&Ping::new(id)) {
            Ok(body) => body,
            Err(e) => {
                self.pending.remove_ping(id);
                return Err(e);
            }
        };
        if let Err(e) = self.write_frame(MessageType::Ping, &body).await {
            self.pending.remove_ping(id);
            return Err(e);
        }
        self.await_pong(id, rx, timeout).await
    }

    /// 使用默认超时（[`DEFAULT_PING_TIMEOUT`]）发送 Ping。
    pub async fn ping(&self) -> Result<Ping> {
        self.send_ping(DEFAULT_PING_TIMEOUT).await
    }

    /// 纯 oneshot 等待 Pong（K7）：不读取底层流，超时/退出只清理自身登记，
    /// 不影响其它在途请求，也不会撕坏字节流。
    async fn await_pong(
        &self,
        id: i64,
        rx: oneshot::Receiver<Ping>,
        timeout: Duration,
    ) -> Result<Ping> {
        let mut rx = std::pin::pin!(rx);
        let deadline = Instant::now() + timeout;
        loop {
            match rx.try_recv() {
                Ok(pong) => return Ok(pong),
                Err(oneshot::error::TryRecvError::Closed) => {
                    self.pending.remove_ping(id);
                    return Err(self.closed_error("ping waiter cancelled"));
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

            match tokio::time::timeout(remaining, rx.as_mut()).await {
                Ok(Ok(pong)) => return Ok(pong),
                Ok(Err(_)) => {
                    self.pending.remove_ping(id);
                    return Err(self.closed_error("ping waiter cancelled"));
                }
                Err(_elapsed) => {
                    self.pending.remove_ping(id);
                    return Err(SyncthingError::timeout(format!(
                        "ping {} timed out after {:?}",
                        id, timeout
                    )));
                }
            }
        }
    }

    /// 主动发送 Request 并等待同 id 的 Response，超时可配置（K8）。
    ///
    /// Request.id 由连接层自动分配并覆盖调用方传入值，保证匹配唯一。
    /// 可在同一连接上并发调用多条（K7 流水线）：响应乱序返回时仍按 id
    /// 匹配到各自的等待者，超时/取消不丢帧、不串包。
    pub async fn send_request(&self, mut request: Request, timeout: Duration) -> Result<Response> {
        self.ensure_sendable()?;
        self.ensure_shared_reader();
        let id = self.alloc_request_id();
        request.id = id;
        let rx = self.pending.register_request(id);
        let body = match encode_message(&request) {
            Ok(body) => body,
            Err(e) => {
                self.pending.remove_request(id);
                return Err(e);
            }
        };
        if let Err(e) = self.write_frame(MessageType::Request, &body).await {
            self.pending.remove_request(id);
            return Err(e);
        }
        self.await_response(id, rx, timeout).await
    }

    /// 使用默认超时（[`DEFAULT_REQUEST_TIMEOUT`]）发送 Request。
    pub async fn request(&self, request: Request) -> Result<Response> {
        self.send_request(request, DEFAULT_REQUEST_TIMEOUT).await
    }

    /// 纯 oneshot 等待 Response（K7）：见 [`Self::await_pong`] 同款说明。
    async fn await_response(
        &self,
        id: i32,
        rx: oneshot::Receiver<Response>,
        timeout: Duration,
    ) -> Result<Response> {
        let mut rx = std::pin::pin!(rx);
        let deadline = Instant::now() + timeout;
        loop {
            match rx.try_recv() {
                Ok(response) => return Ok(response),
                Err(oneshot::error::TryRecvError::Closed) => {
                    self.pending.remove_request(id);
                    return Err(self.closed_error("request waiter cancelled"));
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

            match tokio::time::timeout(remaining, rx.as_mut()).await {
                Ok(Ok(response)) => return Ok(response),
                Ok(Err(_)) => {
                    self.pending.remove_request(id);
                    return Err(self.closed_error("request waiter cancelled"));
                }
                Err(_elapsed) => {
                    self.pending.remove_request(id);
                    return Err(SyncthingError::timeout(format!(
                        "request {} timed out after {:?}",
                        id, timeout
                    )));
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
    ///
    /// K7：共享 reader 在首次 `send_request`/`send_ping` 时懒启动；测试中
    /// 手动读帧的服务端角色不会启动 reader 任务，因此不与自己抢帧。
    #[cfg(test)]
    pub(crate) fn from_stream_for_test(stream: TcpStream) -> Arc<Self> {
        let remote_addr = stream
            .peer_addr()
            .unwrap_or_else(|_| "127.0.0.1:0".parse().unwrap());
        let local_addr = stream
            .local_addr()
            .unwrap_or_else(|_| "127.0.0.1:0".parse().unwrap());
        let pending = Arc::new(PendingRegistry::new());
        let stats = Arc::new(RwLock::new(ConnectionStats {
            connected_at: Some(chrono::Utc::now()),
            ..Default::default()
        }));
        let last_activity = Arc::new(RwLock::new(Instant::now()));
        let reader = Arc::new(AtomicBool::new(true));
        let reader_error = Arc::new(RwLock::new(None));
        let unconsumed = Arc::new(parking_lot::Mutex::new(VecDeque::new()));
        let state = Arc::new(RwLock::new(ConnectionState::Connected));
        let rate = Arc::new(RwLock::new(FrameRateLimiter::new(InboundRateLimit::default())));
        let (read_half, write_half) = stream.into_split();
        Arc::new(Self {
            id: uuid::Uuid::new_v4(),
            read_half: Arc::new(Mutex::new(read_half)),
            write_half: Arc::new(Mutex::new(write_half)),
            state: state.clone(),
            stats: stats.clone(),
            remote_addr,
            local_addr,
            conn_type: ConnectionType::Incoming,
            device_id: RwLock::new(None),
            remote_hello: RwLock::new(None),
            last_activity: last_activity.clone(),
            pending: pending.clone(),
            next_request_id: AtomicI32::new(1),
            next_ping_id: AtomicI64::new(1),
            reader: reader.clone(),
            reader_error: reader_error.clone(),
            unconsumed: unconsumed.clone(),
            reader_started: AtomicBool::new(false),
            shared_reader: parking_lot::Mutex::new(None),
            rate: rate.clone(),
        })
    }

    /// 关闭连接
    pub async fn close(&self) -> Result<()> {
        info!("Closing connection {}", self.id());

        self.set_state(ConnectionState::Disconnecting);
        // K7：先停共享 reader，再关底层流
        self.reader.store(false, Ordering::SeqCst);

        // 关闭底层流（写半部 shutdown 通知对端 FIN；reader 任务经对端
        // 关闭/读错误自然退出，Drop 兜底 abort）
        let mut write_half = self.write_half.lock().await;
        let _ = write_half.shutdown().await;
        drop(write_half);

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
        // 停止 K7 reader 任务并释放其持有的共享子状态
        self.reader.store(false, Ordering::SeqCst);
        if let Some(handle) = self.shared_reader.lock().take() {
            handle.abort();
        }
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

    // ---- K7: 消息流水线（多条 in-flight 请求并发） ----

    /// 构造测试 Request：`name` 同时作为期望回显的载荷。
    fn pipelined_request(name: &str) -> Request {
        Request {
            id: 0, // 由连接层覆盖
            folder: "default".to_string(),
            name: name.to_string(),
            offset: 0,
            size: name.len() as i32,
            hash: vec![],
            from_temporary: false,
            block_no: 0,
        }
    }

    /// K7：三条请求并发在途，服务端按“到达顺序的反序”应答（乱序返回），
    /// 共享 reader 仍必须把每条 Response 按 id 匹配回各自的等待者。
    ///
    /// 若实现退回“串行发出”（第一条未收到响应前不发第二条），本用例会因
    /// 服务端等满 3 条请求才应答而死锁超时——即流水线能力的回归哨兵。
    #[tokio::test]
    async fn test_pipelined_concurrent_requests_out_of_order() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();

        // 服务端：收齐 3 条 Request 后按逆序回 Response，data 回显请求 name。
        let server = tokio::spawn(async move {
            let (sock, _) = listener.accept().await.unwrap();
            let conn = BepRawConnection::from_stream_for_test(sock);
            let mut requests = Vec::new();
            while requests.len() < 3 {
                let (_version, msg_type, payload) = conn.read_frame().await.unwrap();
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
                conn.write_frame(MessageType::Response, &body).await.unwrap();
            }
        });

        let client_sock = TcpStream::connect(addr).await.unwrap();
        let client = BepRawConnection::from_stream_for_test(client_sock);

        // 三条请求并发发出（流水线），共享同一连接。
        let (r1, r2, r3) = tokio::join!(
            client.send_request(pipelined_request("alpha"), Duration::from_secs(3)),
            client.send_request(pipelined_request("beta"), Duration::from_secs(3)),
            client.send_request(pipelined_request("gamma"), Duration::from_secs(3)),
        );

        let mut ids = Vec::new();
        for (response, name) in [(r1, "alpha"), (r2, "beta"), (r3, "gamma")] {
            let response = response.unwrap_or_else(|e| panic!("request {name} failed: {e}"));
            assert_eq!(
                response.data,
                name.as_bytes(),
                "response payload must not be crossed between in-flight requests"
            );
            ids.push(response.id);
        }
        ids.sort();
        ids.dedup();
        assert_eq!(ids.len(), 3, "each in-flight request must own a unique id");
        assert_eq!(
            client.pending().pending_requests(),
            0,
            "all waiters must be cleaned up"
        );

        client.close().await.unwrap();
        server.await.unwrap();
    }

    /// K7：单条请求超时只影响自己——其它在途请求仍正常完成、匹配表清理，
    /// 超时不会取消半途读取从而撕坏/丢弃其它请求的帧。
    #[tokio::test]
    async fn test_pipelining_timeout_isolated_and_stream_intact() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();

        // 服务端：忽略 name=="slow" 的请求，其余回显。
        let server = tokio::spawn(async move {
            let (sock, _) = listener.accept().await.unwrap();
            let conn = BepRawConnection::from_stream_for_test(sock);
            let mut answered = 0;
            while answered < 2 {
                let (_version, msg_type, payload) = conn.read_frame().await.unwrap();
                assert_eq!(msg_type, MessageType::Request);
                let request = decode_message::<Request>(&payload).unwrap();
                if request.name == "slow" {
                    continue; // 故意不回答
                }
                let response = Response {
                    id: request.id,
                    data: request.name.into_bytes(),
                    code: 0,
                };
                let body = encode_message(&response).unwrap();
                conn.write_frame(MessageType::Response, &body).await.unwrap();
                answered += 1;
            }
        });

        let client_sock = TcpStream::connect(addr).await.unwrap();
        let client = BepRawConnection::from_stream_for_test(client_sock);

        // 正常请求 (fast1) 与永不应答的请求 (slow, 300ms 超时) 并发在途。
        let (fast, slow) = tokio::join!(
            client.send_request(pipelined_request("fast1"), Duration::from_secs(3)),
            client.send_request(pipelined_request("slow"), Duration::from_millis(300)),
        );

        let fast = fast.expect("sibling request must not be affected by another one's timeout");
        assert_eq!(fast.data, b"fast1");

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

        // 超时后字节流完好：再来一轮往返必须照常成功。
        let next = client
            .send_request(pipelined_request("fast2"), Duration::from_secs(3))
            .await
            .expect("stream must remain usable after a peer request timeout");
        assert_eq!(next.data, b"fast2");
        assert_eq!(client.pending().pending_requests(), 0);

        client.close().await.unwrap();
        server.await.unwrap();
    }

    /// K7：Request 与保活 Ping 混合并发在途，共享 reader 统一按类型/id 分发，
    /// Response 与 Pong 互不串扰（K8 + K9 同一条流水线）。
    #[tokio::test]
    async fn test_pipelining_mixes_request_and_ping() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();

        // 服务端：Request 回 Response（data=请求 id 字节），Ping 经
        // handle_inbound_frame 自动回同 id Pong。
        let server = tokio::spawn(async move {
            let (sock, _) = listener.accept().await.unwrap();
            let conn = BepRawConnection::from_stream_for_test(sock);
            let mut answered = 0;
            while answered < 2 {
                let (version, msg_type, payload) = conn.read_frame().await.unwrap();
                let is_request = msg_type == MessageType::Request;
                if is_request {
                    let request = decode_message::<Request>(&payload).unwrap();
                    let response = Response {
                        id: request.id,
                        data: vec![request.id as u8],
                        code: 0,
                    };
                    let body = encode_message(&response).unwrap();
                    conn.write_frame(MessageType::Response, &body).await.unwrap();
                    answered += 1;
                } else {
                    assert!(conn
                        .handle_inbound_frame(version, msg_type, &payload)
                        .await
                        .unwrap());
                }
            }
        });

        let client_sock = TcpStream::connect(addr).await.unwrap();
        let client = BepRawConnection::from_stream_for_test(client_sock);

        let (pong, r1, r2) = tokio::join!(
            client.send_ping(Duration::from_secs(3)),
            client.send_request(pipelined_request("m1"), Duration::from_secs(3)),
            client.send_request(pipelined_request("m2"), Duration::from_secs(3)),
        );

        let pong = pong.expect("ping must be answered with pong on the same pipeline");
        let r1 = r1.expect("first request must match its response");
        let r2 = r2.expect("second request must match its response");

        assert_eq!(r1.data, vec![r1.id as u8]);
        assert_eq!(r2.data, vec![r2.id as u8]);
        assert_ne!(r1.id, r2.id);
        assert_eq!(client.pending().pending_requests(), 0);
        assert_eq!(client.pending().pending_pings(), 0);
        let _ = pong.id;

        client.close().await.unwrap();
        server.await.unwrap();
    }

    // ---- K12: Hello 交换整合与连接状态流转 ----

    /// K12：`connect`/`accept` 完成 Hello 交换后，状态机、`remote_hello`、
    /// `device_id` 访问器与握手完成判定必须一致（双向）。
    #[tokio::test]
    async fn test_k12_hello_exchange_integrates_connection_state() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();

        let server = tokio::spawn(async move {
            let (sock, _) = listener.accept().await.unwrap();
            let (conn, hello) =
                BepRawConnection::accept(sock, "server-device", "syncthing-go", "1.27.0")
                    .await
                    .expect("accept should exchange hello");
            assert_eq!(hello.device_name, "client-device");
            (
                conn.state(),
                conn.is_hello_complete(),
                conn.remote_hello().map(|h| h.device_name),
                conn.device_id(),
            )
        });

        let sock = TcpStream::connect(addr).await.unwrap();
        let (client, remote_hello) =
            BepRawConnection::connect(sock, "client-device", "syncthing-rust", "0.1.0")
                .await
                .expect("connect should exchange hello");

        assert_eq!(remote_hello.device_name, "server-device");
        assert_eq!(client.state(), ConnectionState::ProtocolHandshakeComplete);
        assert!(client.is_alive());
        assert!(client.is_hello_complete());
        let stored = client
            .remote_hello()
            .expect("remote_hello must be populated by the exchange");
        assert_eq!(stored.device_name, "server-device");
        assert_eq!(stored.client_version, "1.27.0");
        // Hello 载荷不含设备 ID：握手完成后 device_id 初始为 None，
        // 由上层（TLS/传输对端身份）经 set_device_id 注入，注入后访问器一致。
        assert_eq!(client.device_id(), None);
        let id = DeviceId::from_bytes_array([0x11; 32]);
        client.set_device_id(id);
        assert_eq!(client.device_id(), Some(id));
        assert!(client.is_hello_complete());

        let (server_state, server_hello_done, server_remote, server_device) =
            server.await.unwrap();
        assert_eq!(server_state, ConnectionState::ProtocolHandshakeComplete);
        assert!(server_hello_done);
        assert_eq!(server_remote.as_deref(), Some("client-device"));
        assert_eq!(server_device, None);
    }

    /// K12：握手完成判定与状态机、`remote_hello` 保持一致——仅推进状态而
    /// Hello 未落盘时判定为 false；Hello 落盘后为 true；断开进入终态后回到 false。
    #[tokio::test]
    async fn test_k12_is_hello_complete_consistent_with_remote_hello() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let sock = TcpStream::connect(listener.local_addr().unwrap())
            .await
            .unwrap();
        drop(listener);
        let conn = BepRawConnection::from_stream_for_test(sock);

        // 测试连接只“建链未握手”：Connected、无对端 Hello。
        assert!(!conn.is_hello_complete());
        assert!(conn.remote_hello().is_none());

        // 防御性一致：状态机推进但 Hello 未落盘时，判定必须为 false。
        conn.set_state(ConnectionState::ProtocolHandshakeComplete);
        assert!(!conn.is_hello_complete());

        // Hello 落盘后，判定与访问器一致（与 connect/accept 正常路径同源）。
        *conn.remote_hello.write() = Some(Hello {
            device_name: "peer".to_string(),
            client_name: "syncthing-go".to_string(),
            client_version: "1.27.0".to_string(),
            num_connections: 1,
            timestamp: 7,
        });
        assert!(conn.is_hello_complete());

        // 断开：状态流转终态，握手完成判定回到 false。
        conn.close().await.unwrap();
        assert_eq!(conn.state(), ConnectionState::Disconnected);
        assert!(!conn.is_alive());
        assert!(!conn.is_hello_complete());
    }

    /// K12：reader 观察到对端断链后，连接状态必须同步为 Disconnected；
    /// 后续发送在终态快速返回连接错误，不再等待半死流超时。
    #[tokio::test]
    async fn test_k12_reader_disconnect_updates_state() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();

        // 服务端接受后立即关闭 socket：客户端后续读取将得到断链错误。
        let server = tokio::spawn(async move {
            let (sock, _) = listener.accept().await.unwrap();
            drop(sock);
        });

        let sock = TcpStream::connect(addr).await.unwrap();
        let client = BepRawConnection::from_stream_for_test(sock);
        assert!(client.is_alive());

        // 发一次 Ping 启动共享 reader；对端已消失，等待 reader 退出并流转状态。
        let _ = client.send_ping(Duration::from_secs(3)).await;
        let deadline = Instant::now() + Duration::from_secs(3);
        while client.is_alive() && Instant::now() < deadline {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        assert!(
            !client.is_alive(),
            "reader-detected disconnect must update ConnectionState"
        );
        assert_eq!(client.state(), ConnectionState::Disconnected);
        assert!(!client.is_hello_complete());

        // 状态终态：新的发送在进入帧等待路径前就返回连接错误（快速失败）。
        let err = client
            .send_ping(Duration::from_secs(3))
            .await
            .expect_err("send on disconnected connection must fail fast");
        assert!(
            matches!(err, SyncthingError::Connection { .. }),
            "expected connection error, got {err:?}"
        );
        server.await.unwrap();
    }

    // ---- K17: 入站帧速率限制 ----

    /// K17（未触发）：默认限速下正常量级入站流量全部放行、连接保持活跃。
    #[tokio::test]
    async fn test_k17_default_rate_limit_allows_normal_traffic() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let sock = TcpStream::connect(listener.local_addr().unwrap())
            .await
            .unwrap();
        drop(listener);
        let conn = BepRawConnection::from_stream_for_test(sock);

        let limit = conn.inbound_rate_limit();
        assert!(
            limit.max_frames >= 1000 && !limit.window.is_zero(),
            "default rate limit should be lenient, got {limit:?}"
        );

        for i in 0..500usize {
            let consumed = conn
                .handle_inbound_frame(BEP_VERSION, MessageType::Index, &[i as u8])
                .await
                .expect("normal traffic must pass the default rate limit");
            assert!(!consumed, "Index frames are left for the upper layer");
        }
        assert!(conn.is_alive());
        assert!(!conn.is_hello_complete());
    }

    /// K17（触发）：超过窗口配额立即返回明确限速错误，连接置 Disconnected，
    /// 后续入站与出站均被拒绝（继续处理被切断）。
    #[tokio::test]
    async fn test_k17_rate_limit_trips_and_rejects() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let sock = TcpStream::connect(listener.local_addr().unwrap())
            .await
            .unwrap();
        drop(listener);
        let conn = BepRawConnection::from_stream_for_test(sock);

        conn.set_inbound_rate_limit(InboundRateLimit {
            max_frames: 3,
            window: Duration::from_secs(60),
        });
        assert_eq!(conn.inbound_rate_limit().max_frames, 3);

        for i in 0..3u8 {
            conn.handle_inbound_frame(BEP_VERSION, MessageType::Index, &[i])
                .await
                .expect("within quota");
        }
        let err = conn
            .handle_inbound_frame(BEP_VERSION, MessageType::Index, &[3])
            .await
            .expect_err("over-quota frames must be rejected");
        assert!(
            matches!(err, SyncthingError::Protocol { .. }),
            "expected protocol error, got {err:?}"
        );
        assert!(
            err.to_string().contains("rate limit"),
            "error should be explicit, got: {err}"
        );
        assert_eq!(conn.state(), ConnectionState::Disconnected);
        assert!(!conn.is_alive());

        // 触发后拒绝继续处理：后续入站帧仍被拒（已断开），发送快速失败。
        conn.handle_inbound_frame(BEP_VERSION, MessageType::Index, &[4])
            .await
            .expect_err("tripped limiter must keep rejecting inbound frames");
        let err = conn
            .send_request(pipelined_request("post-trip"), Duration::from_millis(500))
            .await
            .expect_err("send on disconnected connection must fail fast");
        assert!(
            matches!(err, SyncthingError::Connection { .. }),
            "expected connection error, got {err:?}"
        );
    }

    /// K17（窗口滑动）：窗口过期后配额恢复；未超限的跨窗口流量不误伤，
    /// 单个窗口内超限仍触发。
    #[tokio::test]
    async fn test_k17_rate_limit_window_slides() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let sock = TcpStream::connect(listener.local_addr().unwrap())
            .await
            .unwrap();
        drop(listener);
        let conn = BepRawConnection::from_stream_for_test(sock);

        conn.set_inbound_rate_limit(InboundRateLimit {
            max_frames: 2,
            window: Duration::from_millis(150),
        });
        conn.handle_inbound_frame(BEP_VERSION, MessageType::Index, &[0])
            .await
            .unwrap();
        conn.handle_inbound_frame(BEP_VERSION, MessageType::Index, &[1])
            .await
            .unwrap();

        // 窗口过期（>150ms）后新窗口配额恢复：再进两帧仍放行。
        tokio::time::sleep(Duration::from_millis(220)).await;
        conn.handle_inbound_frame(BEP_VERSION, MessageType::Index, &[2])
            .await
            .expect("new window must restore quota");
        conn.handle_inbound_frame(BEP_VERSION, MessageType::Index, &[3])
            .await
            .unwrap();
        // 新窗口内的第三帧超限：照常触发。
        conn.handle_inbound_frame(BEP_VERSION, MessageType::Index, &[4])
            .await
            .expect_err("per-window quota must apply to the new window too");
        assert_eq!(conn.state(), ConnectionState::Disconnected);
    }

    /// K17：限速对 K7 共享 reader 自动读取路径同样生效——对端帧洪水自行
    /// 触发：reader 停止、连接 Disconnected，reader_error 携带限速原因。
    #[tokio::test]
    async fn test_k17_rate_limit_trips_in_shared_reader() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();

        // 服务端：接受后直接回写 4 帧洪水（不读取客户端帧）。
        let server = tokio::spawn(async move {
            let (sock, _) = listener.accept().await.unwrap();
            let conn = BepRawConnection::from_stream_for_test(sock);
            for id in 1..=4i64 {
                let body = encode_message(&Ping::new(id)).unwrap();
                conn.write_frame(MessageType::Pong, &body).await.unwrap();
            }
            conn
        });

        let sock = TcpStream::connect(addr).await.unwrap();
        let client = BepRawConnection::from_stream_for_test(sock);
        client.set_inbound_rate_limit(InboundRateLimit {
            max_frames: 2,
            window: Duration::from_secs(60),
        });

        // send_ping 启动 reader；第一帧 Pong（id=1）匹配完成本次请求。
        let pong = client
            .send_ping(Duration::from_secs(3))
            .await
            .expect("first pong must match its ping id");
        assert_eq!(pong.id, 1);

        // 第 3 帧超限：reader 自行触发，状态同步为 Disconnected。
        let deadline = Instant::now() + Duration::from_secs(3);
        while client.is_alive() && Instant::now() < deadline {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        assert_eq!(
            client.state(),
            ConnectionState::Disconnected,
            "shared reader must trip the rate limit on frame flooding"
        );
        let reason = client.reader_error.read().clone().unwrap_or_default();
        assert!(
            reason.contains("rate limit"),
            "reader must record the rate-limit reason, got: {reason}"
        );

        drop(server.await.unwrap());
    }
}
