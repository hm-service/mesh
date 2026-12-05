//! 与控制面的绑定：连接、请求代次、在途状态、失败档位与下一次联系的时刻。
//!
//! 心跳线程不碰这里：它拿一份请求发出去，结论回到引擎之后由本模块记账。
//! 字段只有五个转换能改（`begin` / `succeeded` / `failed` / `delay` / `rebind`），
//! 其余地方只能读——「下一次联系控制面是什么时候」因此只有一个答案。

use mesh_remote as remote;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// 心跳间隔。
pub(crate) const HEARTBEAT_INTERVAL: Duration = Duration::from_secs(30);
/// 连接失败后的退避上限（Go：10s 起步，每次 ×1.5，最多 60s）。
const BACKOFF_MAX: Duration = Duration::from_secs(60);

/// 控制面生命周期的全部可变状态。
///
/// `due` 是唯一的时间状态：请求在途时为 `None`，否则是下一次联系控制面的时刻。
#[derive(Default)]
pub(crate) struct Control {
    /// 当前绑定：按 `client.json` 的地址与本机私钥建出来的连接。只用于下载与启动器
    /// 替换；是不是「在线」由心跳结论回答，不看它。
    api: Option<Arc<remote::Client>>,
    /// 请求代次：每发一次加一，旧代次的结果不认。
    gen: u64,
    /// 身份代次：只在绑定换了一代（重置、换绑、失效）时加一。与请求代次分开，
    /// 因为心跳每拍都会推进请求代次，而服务清单、探测结果与在途探测属于身份而不是
    /// 某一次请求。
    identity: u64,
    /// 连续失败次数：连接退避的档位。
    failures: u32,
    /// 下一次联系控制面的时刻；`None` 表示有请求在途。
    due: Option<Instant>,
    /// 最近一次成功心跳的时刻（unix 秒）；0 表示还没有成功过。
    last_beat: i64,
}

impl Control {
    pub(crate) fn api(&self) -> Option<Arc<remote::Client>> {
        self.api.clone()
    }

    /// 记下这一轮用的连接。地址或身份换了，下一轮取样自然会换成新的。
    pub(crate) fn bind(&mut self, api: Arc<remote::Client>) {
        self.api = Some(api);
    }

    /// 这一代是不是当前的。
    pub(crate) fn is_current(&self, gen: u64) -> bool {
        gen == self.gen
    }

    /// 当前身份代次。服务清单、探测结果与在途探测都按它归属。
    pub(crate) fn identity(&self) -> u64 {
        self.identity
    }

    /// 绑定换了一代：本机身份换了控制面（或换掉了同一地址上的身份）。
    pub(crate) fn identity_changed(&mut self) {
        self.identity = self.identity.wrapping_add(1);
    }

    /// 发一代新请求：代次加一，请求在途（不再有期限）。返回这一代的代次。
    pub(crate) fn begin(&mut self) -> u64 {
        self.gen = self.gen.wrapping_add(1);
        self.due = None;
        self.gen
    }

    /// 成功一次：档位归零，按心跳间隔排下一次。
    pub(crate) fn succeeded(&mut self, now: Instant, at: i64) {
        self.failures = 0;
        self.last_beat = at;
        self.due = Some(now + HEARTBEAT_INTERVAL);
    }

    /// 失败一次：档位加一，按退避排下一次。
    pub(crate) fn failed(&mut self, now: Instant) {
        self.failures = self.failures.saturating_add(1);
        self.due = Some(now + backoff(self.failures));
    }

    /// 这一次没有可做的事（本地状态读不出来、没有配置）：不推进档位，只排下一次。
    /// `None` 表示除了等别人叫醒之外无事可做（没有身份时等设置页）。
    pub(crate) fn delay(&mut self, due: Option<Instant>) {
        self.due = due;
    }

    /// 重新开始：请求代次加一让在途结果作废，旧连接、档位与上次成功一起忘掉，
    /// 立刻到期。下一拍取样会按当下的地址重建连接。
    ///
    /// 身份代次不动：手工重连、只改设备名都还是同一个控制面下的同一份身份，服务
    /// 清单与探测结果继续有效。真正换绑由调用方在写新 `client.json` 之前调用
    /// [`Control::identity_changed`]。
    pub(crate) fn rebind(&mut self, now: Instant) {
        self.gen = self.gen.wrapping_add(1);
        self.api = None;
        self.failures = 0;
        self.last_beat = 0;
        self.due = Some(now);
    }

    /// 绑定失效：本地已经没有可用的身份（删配置、读不出配置）。
    ///
    /// 与 `rebind` 的差别只在「之后还有没有可联系的地址」：这里连地址都没有了，
    /// `due` 只能是 `None`，等设置页或下一次启动重新给出身份。代次加一让重置之前
    /// 发出去的那一代结果全部作废——否则它们回来时会用旧控制面的配置、凭据与发布
    /// 声明，把刚清空的身份重新写回磁盘。
    pub(crate) fn unbound(&mut self) {
        self.gen = self.gen.wrapping_add(1);
        self.identity = self.identity.wrapping_add(1);
        self.api = None;
        self.failures = 0;
        self.last_beat = 0;
        self.due = None;
    }

    /// 下一次联系控制面的时刻。
    pub(crate) fn due(&self) -> Option<Instant> {
        self.due
    }

    pub(crate) fn is_due(&self, now: Instant) -> bool {
        self.due.is_some_and(|due| due <= now)
    }

    pub(crate) fn failures(&self) -> u32 {
        self.failures
    }

    pub(crate) fn last_beat(&self) -> i64 {
        self.last_beat
    }

    /// 与主控平面的连接：失败过算不通，成功过算通，都没有就是没有结论。
    pub(crate) fn state(&self) -> Option<bool> {
        if self.failures > 0 {
            return Some(false);
        }
        if self.last_beat > 0 {
            return Some(true);
        }
        None
    }
}

/// 连接失败的退避：10s 起步，每次 ×1.5，最多 60s。
fn backoff(failures: u32) -> Duration {
    let mut wait = Duration::from_secs(10);
    let mut step = 1;
    while step < failures && wait < BACKOFF_MAX {
        wait = wait.mul_f64(1.5);
        step += 1;
    }
    wait.min(BACKOFF_MAX)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 重置身份之后，重置之前发出去的那一代结果不能再被接受，也不再排下一次。
    #[test]
    fn unbinding_voids_in_flight_requests() {
        let mut control = Control::default();
        let gen = control.begin();
        assert!(control.is_current(gen));
        let identity = control.identity();
        control.unbound();
        assert!(!control.is_current(gen), "旧一代必须作废");
        assert_ne!(control.identity(), identity, "重置是身份换代");
        assert_eq!(control.due(), None, "没有身份时不排下一次");
        assert_eq!(control.state(), None);
    }

    /// 手工重连只推进请求代次：同一个控制面下的服务清单与探测结果仍然属于当前身份。
    #[test]
    fn reconnecting_keeps_the_identity_generation() {
        let mut control = Control::default();
        let gen = control.begin();
        let identity = control.identity();
        let now = Instant::now();
        control.rebind(now);
        assert!(!control.is_current(gen), "旧请求仍然作废");
        assert_eq!(control.identity(), identity, "重连不换身份");
        assert_eq!(control.due(), Some(now), "重连立刻排下一拍");
    }

    /// 换绑（同一控制面地址也可能换了身份）显式换代。
    #[test]
    fn an_identity_change_advances_the_generation() {
        let mut control = Control::default();
        let identity = control.identity();
        control.identity_changed();
        assert_ne!(control.identity(), identity);
    }

    #[test]
    fn connect_backoff_grows_and_caps() {
        assert_eq!(backoff(1), Duration::from_secs(10));
        assert_eq!(backoff(2), Duration::from_secs(15));
        let mut previous = Duration::ZERO;
        for failures in 1..=12 {
            let wait = backoff(failures);
            assert!(wait >= previous, "退避不应变小：{failures}");
            assert!(wait <= BACKOFF_MAX);
            previous = wait;
        }
        assert_eq!(previous, BACKOFF_MAX);
    }
}
