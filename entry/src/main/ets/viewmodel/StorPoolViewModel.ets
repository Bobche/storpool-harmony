import { ControlPlaneClient, RegisterResponse, HeartbeatResponse, HttpError } from '../net/ControlPlaneClient';
import { DeviceIdentity } from '../model/DeviceIdentity';
import { KeepAliveResult } from '../model/BackgroundKeeper';
import keeper from '../model/backgroundKeeperInstance';
import { fmtTime } from '../common/Format';
import { common } from '@kit.AbilityKit';

/**
 * P1-7：主页 ViewModel——H1（设备注册/心跳/401 自愈）与 H3（保活）域的
 * 单一状态源（@Observed，供 section 组件 @ObjectLink 观察）。
 * 逻辑从 pages/Index.ets 逐行迁移，行为零变更；页面组件不再直接
 * new ControlPlaneClient / 操作 timer——调用形态与 07c71a8（rcp Session）
 * 完全一致，不受 B 侧 net/ 面内部重构影响。
 */

const HEARTBEAT_INTERVAL_MS = 15000;
const SELF_HEAL_COOLDOWN_MS = 30000;

// B-7：设备注册有限次指数退避重试（网络瞬时失败时避免用户手动重进页面）
const REG_MAX_ATTEMPTS = 4;        // 最多尝试 4 次（含首次）
const REG_BASE_BACKOFF_MS = 800;   // 首次退避 800ms，随后逐次翻倍
const REG_MAX_BACKOFF_MS = 8000;   // 退避上限，避免等待过久

/** 指数退避等待（ArkTS：Promise + setTimeout，避免阻塞 UI 线程） */
function backoffDelay(ms: number): Promise<void> {
  return new Promise<void>((resolve) => {
    setTimeout(() => {
      resolve();
    }, ms);
  });
}

@Observed
export class StorPoolViewModel {
  // ---- H1：设备注册与心跳 ----
  ctrlUrl: string = 'http://10.0.2.2:8765';
  regStatus: string = '未注册';
  regOk: boolean = false;
  deviceName: string = '';
  deviceId: string = '';
  deviceToken: string = '';
  hbCount: number = 0;
  hbLastTime: string = '';
  hbRunning: boolean = false;
  hbStatus: string = '';

  // ---- H3：后台保活 ----
  kaStatus: string = '未申请';
  kaRunning: boolean = false;
  netStatus: string = '未知';

  private identity: DeviceIdentity = new DeviceIdentity();
  private hbTimer: number = -1;
  // P0-2：401 自愈冷却（重注册成功前连续 401 时防重注册风暴）
  private lastSelfHealAt: number = 0;
  // 页面生命周期内注入的 UIAbility Context（注册/自愈路径复用）
  private ctx: common.UIAbilityContext | null = null;
  // B-7：页面销毁标记——销毁后不再写状态/启动心跳
  private disposed: boolean = false;
  // B-7：注册进行中标记——防止并发重复注册（连点按钮 / 自愈重入）
  private registering: boolean = false;

  bindContext(ctx: common.UIAbilityContext): void {
    this.ctx = ctx;
    // 页面（重新）挂载：清除销毁标记，允许后续注册/心跳
    this.disposed = false;
  }

  // ================= H1：注册 + 心跳 =================

  async ensureRegistration(ctx: common.UIAbilityContext): Promise<void> {
    // B-7：页面已销毁或已有注册在进行 → 直接返回，避免重复注册
    if (this.disposed || this.registering) {
      return;
    }
    this.registering = true;
    try {
      this.regStatus = '初始化…';

      // B-7：区分「身份读取失败」与「未注册」。
      // load() 抛错代表 Asset/Preferences 读取失败，此时绝不做全新注册，
      // 否则会把瞬时 I/O 失败误判为「未注册」而多注册一个设备身份。
      try {
        await this.identity.load(ctx);
      } catch (loadErr) {
        if (!this.disposed) {
          this.regOk = false;
          this.regStatus = `身份读取失败，暂不注册（请重试）: ${loadErr}`;
        }
        return;
      }
      if (this.disposed) {
        return;
      }

      if (this.identity.isRegistered()) {
        this.deviceId = this.identity.getDeviceId();
        this.deviceToken = this.identity.getDeviceToken();
        this.deviceName = this.identity.getDeviceName();
        this.regOk = true;
        this.regStatus = '已注册（本地身份复用）';
        this.startHeartbeat();
        return;
      }

      // P0-2：自愈重注册时复用持久化 deviceName（clear() 有意保留），首次注册才生成新名
      let name: string = this.identity.getDeviceName();
      if (name.length === 0) {
        name = DeviceIdentity.generateDeviceName();
      }
      const client = new ControlPlaneClient(this.ctrlUrl);

      // B-7：仅对 register 调用本身做有限次指数退避重试
      let attempt = 0;
      let resp: RegisterResponse | null = null;
      while (attempt < REG_MAX_ATTEMPTS) {
        attempt += 1;
        if (this.disposed) {
          return;
        }
        this.regStatus = `注册中…（第 ${attempt}/${REG_MAX_ATTEMPTS} 次）`;
        try {
          resp = await client.register(name, 'harmonyos');
          break;
        } catch (e) {
          if (this.disposed) {
            return;
          }
          if (attempt >= REG_MAX_ATTEMPTS) {
            this.regOk = false;
            this.regStatus = `注册失败: ${e}（已重试 ${attempt} 次）`;
            return;
          }
          const delayMs = Math.min(REG_BASE_BACKOFF_MS * Math.pow(2, attempt - 1), REG_MAX_BACKOFF_MS);
          this.regStatus = `注册失败，将于 ${delayMs}ms 后重试（第 ${attempt}/${REG_MAX_ATTEMPTS} 次）: ${e}`;
          await backoffDelay(delayMs);
        }
      }
      if (resp === null) {
        return;
      }
      const regResp: RegisterResponse = resp;
      // 服务端已建身份：此后的 save 失败不可再重试 register，否则会多注册一个设备
      try {
        await this.identity.save(regResp.deviceId, regResp.deviceToken, name);
      } catch (saveErr) {
        if (!this.disposed) {
          this.regOk = false;
          this.regStatus = `注册成功但身份保存失败: ${saveErr}`;
        }
        return;
      }
      if (this.disposed) {
        return;
      }
      this.deviceId = regResp.deviceId;
      this.deviceToken = regResp.deviceToken;
      this.deviceName = name;
      this.regOk = true;
      this.regStatus = `注册成功（serverTime=${regResp.serverTime}）`;
      this.startHeartbeat();
    } finally {
      this.registering = false;
    }
  }

  startHeartbeat(): void {
    this.stopHeartbeat();
    if (!this.identity.isRegistered()) {
      return;
    }
    this.hbRunning = true;
    this.hbStatus = '心跳已启动';
    this.hbTimer = setInterval(() => {
      this.doHeartbeat();
    }, HEARTBEAT_INTERVAL_MS);
    this.doHeartbeat(); // 立即执行一次
  }

  stopHeartbeat(): void {
    if (this.hbTimer >= 0) {
      clearInterval(this.hbTimer);
      this.hbTimer = -1;
    }
    this.hbRunning = false;
  }

  async doHeartbeat(): Promise<void> {
    const deviceId = this.identity.getDeviceId();
    const token = this.identity.getDeviceToken();
    if (deviceId.length === 0 || token.length === 0) {
      return;
    }
    try {
      const client = new ControlPlaneClient(this.ctrlUrl);
      const resp: HeartbeatResponse = await client.heartbeat(deviceId, token);
      if (resp.status === 'ok') {
        this.hbCount += 1;
        this.hbLastTime = fmtTime(Date.now());
        this.hbStatus = '在线';
        // H3：保活运行中时，每次心跳联动更新实况窗进度（防 dataTransfer 10 分钟无进度被取消）
        // P0-3：无传输任务时进度合规传 0（实况窗进度不得伪造，真实进度由 ChunkedDownloader 上报）
        if (keeper.isRunning()) {
          keeper.publishProgress(`StorPool 在线（心跳 ${this.hbCount} 次，无传输任务）`, 'heartbeat', 0);
        }
      } else {
        this.hbStatus = `心跳异常: status=${resp.status}`;
      }
    } catch (e) {
      if (e instanceof HttpError && e.statusCode === 401) {
        // P0-2：token/身份失效自愈（mock 重启内存丢失、服务端重置均会 401）
        this.selfHeal('heartbeat');
      } else {
        this.hbStatus = `心跳失败: ${e}`;
      }
    }
  }

  /**
   * P0-2：401 自愈——清身份 → 重新注册 → 恢复心跳。
   * 30s 冷却：重注册成功前若连续 401，只写状态不再触发，避免重注册风暴。
   */
  async selfHeal(source: string): Promise<void> {
    const now = Date.now();
    if (now - this.lastSelfHealAt < SELF_HEAL_COOLDOWN_MS) {
      this.hbStatus = `身份失效（401，${source}），自愈冷却中（30s）`;
      return;
    }
    this.lastSelfHealAt = now;
    this.hbStatus = '身份失效（401）→ 清身份 → 自动重注册…';
    try {
      await this.identity.clear();
    } catch (err) {
      // 未加载/清除失败不阻塞重注册路径
    }
    this.reRegister();
  }

  reRegister(): void {
    this.stopHeartbeat();
    this.hbCount = 0;
    this.hbLastTime = '';
    this.hbStatus = '';
    this.regOk = false;
    this.regStatus = '重新注册中…';
    // 重新注册：复用已有 deviceName（若存在），否则生成新的（逻辑在 ensureRegistration 内）
    if (this.ctx !== null) {
      this.ensureRegistration(this.ctx);
    }
  }

  // ================= H3：后台保活 =================

  async doStartKeepAlive(): Promise<void> {
    if (this.ctx === null) {
      this.kaStatus = '获取 Context 失败';
      return;
    }
    this.kaStatus = '申请中…';
    const result: KeepAliveResult = await keeper.startKeepAlive(
      this.ctx,
      (online: boolean) => {
        this.netStatus = online ? '在线（netAvailable）' : '离线（netLost）';
      });
    if (result.ok) {
      this.kaRunning = true;
      this.kaStatus = `已保活 nid=${result.notificationId}`;
      // P0-3：初始无传输任务，进度合规传 0（真实进度由 ChunkedDownloader 上报）
      keeper.publishProgress('StorPool 在线（无传输任务）', 'heartbeat', 0);
    } else {
      this.kaRunning = false;
      this.kaStatus = `申请失败 ${result.errorCode} ${result.errorMessage}`;
    }
  }

  async doStopKeepAlive(): Promise<void> {
    if (this.ctx === null) {
      return;
    }
    const result: KeepAliveResult = await keeper.stopKeepAlive(this.ctx);
    this.kaRunning = false;
    this.kaStatus = result.ok ? '已停止' : `停止失败 ${result.errorCode} ${result.errorMessage}`;
  }

  /** 页面卸载时释放 timer（不杀 keeper——长时任务跨页面存续是 H3 语义） */
  dispose(): void {
    // B-7：标记已销毁，阻止销毁后仍在途的注册/退避继续写状态或启动心跳
    this.disposed = true;
    this.stopHeartbeat();
  }
}