use crate::args::Source;
use crate::launch;
use crate::log;
use mesh_install::artifact;
use mesh_install::failures::Failures;
use mesh_install::layout;
use mesh_install::lock::{
    acquire as acquire_lock, acquire_existing as acquire_existing_lock, Lock,
};
use mesh_install::manifest::{self, Manifest};
use mesh_install::platform;
use mesh_install::signing;
use mesh_install::version as version_order;
use mesh_text::id;
use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

// 槽目录、`bin/current` 与待装包的形状归 mesh-install::layout 管：客户端也要用同一套
// 判据（提交当前槽、读当前版本），各写一份迟早分叉。
pub(crate) use mesh_install::layout::UPDATE_FILE;

/// WAIT_CLIENT 是“等旧客户端退出”的上限，与客户端调用时的预期一致。
const WAIT_CLIENT: Duration = Duration::from_secs(60);
/// WAIT_BOOT 是“等新版确认启动”的上限。客户端在引擎与面板就位时提交 `bin/current`，
/// 不等网络，所以正常情况下是秒级。
pub(crate) const WAIT_BOOT: Duration = Duration::from_secs(60);
/// 等启动确认时的轮询间隔。
const POLL: Duration = Duration::from_millis(200);
/// 包本身的字节上限。与控制面发布时的 200MB 对齐：那边收不下更大的，这边也不装。
const PACKAGE_BYTES: u64 = 200 << 20;
/// --url 下载的总时限。与客户端下包那条路的上限同量级，只是各自判一次的代价。
const DOWNLOAD_DEADLINE: Duration = Duration::from_secs(300);
/// 待装包摘要记录的上限：64 位十六进制加一点空白就是全部合法内容。
#[cfg(unix)]
const MAX_DIGEST_BYTES: usize = 128;
/// SHA-256 的十六进制长度。
#[cfg(unix)]
const SHA256_HEX_LEN: usize = 64;
/// 一次槽验证最多读多少字节。
///
/// 槽里只有客户端、mini core 与运行库，正常合计几十 MiB。这个上限不是工件预算，
/// 它只把「验证一个槽」变成一次有界的读：清单是签名过的，但只写摘要、不写大小。
const MAX_SLOT_BYTES: u64 = artifact::MAX_DIGEST_BYTES;

/// 解包的隔离暂存目录（`bin/.staging`）。
///
/// 包先解到这里，全部校验通过之后才改名成候选槽：坏包与预检失败都不碰候选槽，
/// 也不会留下半包。它与候选槽在同一个文件系统里，提升只是一次改名。事务被中断
/// 时只可能留下这一个固定目录，下一次事务开解包之前把它删掉。
const STAGING: &str = ".staging";

/// 一次安装对工件的预算：条目数、清单字节、解压后字节、总时限。
///
/// 包与清单都是外部字节，没有上限就等于把安装根的存亡交给它。四个数字集中在这里，
/// 解包（含读清单）在同一遍里判完：分成两套，迟早有一处漏。
#[derive(Clone, Copy)]
struct Budget {
    /// 包里的条目数。正常客户端包十几个文件。
    entries: usize,
    /// 包根清单（version.json）的字节数：正常是一小段 JSON。
    manifest: u64,
    /// 解包后的总字节数。正常包 11–20 MiB。
    unpacked: u64,
    /// 读清单与解包的**同一个**截止时刻。契约里的 120 s 是这两步合起来的预算：
    /// 各自新建一个等于把上限翻倍。
    deadline: Instant,
}

impl Budget {
    /// 一个包允许的最大开销。留了两个数量级余量，同时把「把安装根写满」与
    /// 「解一辈子」挡在外面。
    ///
    /// 清单字节数与 [`manifest::MANIFEST_BYTES`] 是同一个数字：包里的清单与已安装
    /// 槽里的清单没有理由用两套上限。
    fn package() -> Self {
        Self {
            entries: 1024,
            manifest: manifest::MANIFEST_BYTES,
            unpacked: 256 << 20,
            deadline: Instant::now() + Duration::from_secs(120),
        }
    }
}

/// 解压器的窗口预算：zstd 的窗口最大 2^26 = 64 MiB。
///
/// 与 [`Budget::unpacked`] 是两个预算：那个管写出多少字节，这个管解压器自己要占
/// 多少内存。窗口大小由包在帧头里声明，不设上限就等于把启动器的内存交给包——
/// 一个 20 MiB 的包可以声明 4 GiB 的窗口。
const UNPACK_WINDOW_LOG: u32 = 26;

/// 选中的槽：名字与清单里的版本号。
#[derive(Debug)]
pub(crate) struct Selected {
    pub(crate) name: &'static str,
    pub(crate) version: String,
}

/// 候选槽试运行失败时的三种形状。调用方不能把它们收成一个 String：
/// 「没创建出来」「确认失败且已停止」按版本计次、可以回退；「停不下来」的进程
/// 事实还在，既不能计次，也不能在它脚下把旧槽拉起来。
#[derive(Debug)]
pub(crate) enum BootFailure {
    /// 候选槽的客户端进程没能创建。
    Create(String),
    /// 拉起成功但没等到 `bin/current`，且已经确认候选进程退出。
    Confirm(String),
    /// 没等到确认，且没能确认候选进程退出：它可能还活着。
    NotStopped(String),
}

impl BootFailure {
    /// 给日志与调用方看的原文。三种形状的文案在产生处就已经写清原因。
    pub(crate) fn reason(&self) -> &str {
        match self {
            BootFailure::Create(reason)
            | BootFailure::Confirm(reason)
            | BootFailure::NotStopped(reason) => reason,
        }
    }
}

/// 取安装根写权失败的三种形状。写路径据此终止；普通启动只对「不可写」退到只读。
enum OwnError {
    /// 另一个写者正持有锁。
    Busy,
    /// 安装根不可写（没提权）。
    ReadOnly(String),
    /// 其他错误。
    Failed(String),
}

impl OwnError {
    /// 写路径的消息：锁被占与权限不足都要给出能照做的原因。
    fn message(self) -> String {
        match self {
            OwnError::Busy => mesh_text::get(id::LAUNCHER_ERROR_INSTALL_ROOT_BUSY).to_string(),
            OwnError::ReadOnly(reason) => format!(
                "{}（{reason}）",
                mesh_text::get(id::LAUNCHER_ERROR_NEED_ADMIN)
            ),
            OwnError::Failed(reason) => reason,
        }
    }
}

/// 写安装事务：唯一改安装根的对象，构造成功即持有真实的 `install.lock`。
///
/// 拿不到锁就没有这个对象——修复 `current`、装包、消费待装包、删旧槽都不存在
/// 「无锁继续写」的形状。普通启动只在需要写时才构造它。
pub(crate) struct Tx {
    /// 安装根：槽目录与 `bin/current`。
    root: PathBuf,
    /// 数据根：待装包、失败计数与 `launcher.json`。
    data: PathBuf,
    /// 验清单签名用的公钥。生产代码用编进二进制的发布公钥；轮换与测试换这一项。
    public: String,
    /// 安装根的写者锁，生命周期就是这一次事务。
    _lock: Lock,
}

/// 取安装根的写权。已有写者或安装根不可写都直接失败，不排队。
pub(crate) fn own(root: &Path, data: &Path) -> Result<Tx, String> {
    own_with_key(root, data, signing::RELEASE_PUBLIC_KEY)
}

/// 用给定公钥验清单的 [`own`]。轮换公钥与测试走这一条，写权语义完全相同。
fn own_with_key(root: &Path, data: &Path, public_hex: &str) -> Result<Tx, String> {
    try_own_with_key(root, data, public_hex).map_err(OwnError::message)
}

fn try_own_with_key(root: &Path, data: &Path, public_hex: &str) -> Result<Tx, OwnError> {
    // 文案与客户端的单实例锁分开：占着安装根的可能是另一个启动器，那时「已有客户端
    // 实例在运行」是错的（客户端可能早就退出了）。非争用错误照原样上抛。
    // 安装根的写权由安装根自己标定：两个数据根指向同一个安装根时，仍然只有一个写者。
    let lock = match acquire_lock(&Lock::owner_path(root)) {
        Ok(lock) => lock,
        Err(mesh_install::Error::AlreadyRunning) => return Err(OwnError::Busy),
        // 装到系统目录时启动器是普通权限：锁文件建不出来（或打不开），那条路上
        // 不可能有写事务，普通启动不必因此失败。
        Err(mesh_install::Error::Io(source))
            if source.kind() == std::io::ErrorKind::PermissionDenied =>
        {
            return Err(OwnError::ReadOnly(source.to_string()))
        }
        Err(err) => return Err(OwnError::Failed(err.to_string())),
    };
    Ok(Tx {
        root: root.to_path_buf(),
        data: data.to_path_buf(),
        public: public_hex.to_string(),
        _lock: lock,
    })
}

/// 只读的安装根现状：`bin/current` 与两个槽的经验证版本。
///
/// 选槽是它的纯方法，不写盘；修复 `current`、装包、删槽都要求 [`Tx`]。
struct State {
    current: Option<&'static str>,
    alice: Option<String>,
    bob: Option<String>,
}

impl State {
    /// 读一遍安装根：两个槽各自验清单签名与文件集合，`current` 只读一行。
    fn read(root: &Path, public_hex: &str) -> Self {
        Self {
            current: layout::read_current(root),
            alice: valid_version(&layout::slot_dir(root, layout::SLOT_ALICE), public_hex),
            bob: valid_version(&layout::slot_dir(root, layout::SLOT_BOB), public_hex),
        }
    }

    fn version(&self, slot: &str) -> Option<&str> {
        match slot {
            layout::SLOT_ALICE => self.alice.as_deref(),
            layout::SLOT_BOB => self.bob.as_deref(),
            _ => None,
        }
    }

    /// 选槽：`current` 有效就用它；否则在有效槽里取目录名字典序最大的（bob 优先）。
    /// 只看名字，不看目录时间，也不看清单里的版本号。
    fn selected(&self) -> Option<Selected> {
        let name = match self.current {
            Some(slot) if self.version(slot).is_some() => slot,
            _ if self.bob.is_some() => layout::SLOT_BOB,
            _ if self.alice.is_some() => layout::SLOT_ALICE,
            _ => return None,
        };
        Some(Selected {
            name,
            version: self.version(name)?.to_string(),
        })
    }

    /// `current` 与选中的槽不一致：需要补写一次。
    fn needs_repair(&self) -> bool {
        self.selected()
            .is_some_and(|selected| self.current != Some(selected.name))
    }

    /// 两个槽都无效、`current` 却还指着一个槽：那个值不可达，会与下一次安装的
    /// 候选槽撞名（首次安装固定进 `alice`）。
    fn stale_current(&self) -> bool {
        self.selected().is_none() && self.current.is_some()
    }
}

/// 一次写事务要做的事：两个入口只在这一项上不同。
pub(crate) enum Job<'a> {
    /// 有「请安装」信号就消费它，否则拉起当前槽（Linux 常驻启动器的每轮）。
    #[cfg(unix)]
    Pending,
    /// 显式安装调用方给的包（`--file` / `--url`）。
    Package { pkg: &'a Path, force: bool },
}

/// 事务的结局。调用方按各自的进程模型收尾，但不再自行组合选槽、计数与回退。
pub(crate) enum Outcome {
    /// 客户端起来了；装了包的话，确认与删旧槽已经完成。
    Running(launch::Client),
    /// 装的这一版没起来、候选已确认停止。还有没有旧槽可回由调用方看现状。
    Failed { failure: BootFailure },
    /// 候选停不下来：不能回退，也不计数。
    NotStopped(BootFailure),
}

/// 事务失败的位置：预检（还没碰候选槽）与包不可用分开——只有后者才要在 Windows
/// 上把当前槽拉回来。
pub(crate) enum AdvanceError {
    BeforeInstall(String),
    Install(String),
}

impl AdvanceError {
    pub(crate) fn reason(&self) -> &str {
        match self {
            AdvanceError::BeforeInstall(reason) | AdvanceError::Install(reason) => reason,
        }
    }
}

impl Tx {
    /// 读取现状。不写盘。
    fn state(&self) -> State {
        State::read(&self.root, &self.public)
    }

    /// 修复 `current`：缺失、值非法或指向的槽无效时补写一次；两个槽都无效时删掉
    /// 不可达的遗留指针。
    ///
    /// 写不进去就是安装根写不动，返回错误——启动确认的前提是「拉起之前 `current`
    /// 不等于候选槽」，指针修不出来时那次观察没有意义。
    fn reconcile(&self, state: &State) -> Result<(), String> {
        match state.selected() {
            Some(selected) if state.current != Some(selected.name) => {
                log::line(&mesh_text::format(
                    id::LAUNCHER_TEXT_REPAIR_CURRENT,
                    &[&selected.name],
                ));
                layout::write_current(&self.root, selected.name).map_err(|err| {
                    write_error(
                        id::LAUNCHER_ERROR_CURRENT_WRITE,
                        &layout::current_path(&self.root),
                        &err,
                    )
                })
            }
            Some(_) => Ok(()),
            None if state.stale_current() => {
                // 两个槽都无效：这个指针无论指向哪个槽都不可达，留着只会在下一次
                // 安装里与候选槽撞名。删掉它等于回到契约里的「还没有提交过」。
                remove_path(&layout::current_path(&self.root));
                Ok(())
            }
            None => Ok(()),
        }
    }

    /// advance 是安装事务的公共规则：选槽、修复 `current`、装包（待装包或显式包）、
    /// 拉起并确认。两个平台与两个入口的差别只在包从哪来、失败后谁拉回旧槽。
    pub(crate) fn advance(&self, job: Job<'_>) -> Result<Outcome, AdvanceError> {
        let state = self.state();
        self.reconcile(&state)
            .map_err(AdvanceError::BeforeInstall)?;
        let selected = state.selected();
        let installed = match job {
            #[cfg(unix)]
            Job::Pending => match self.apply_pending(&state) {
                Ok(installed) => installed,
                Err(reason) => {
                    // 包不可用：丢弃之后按普通启动继续，这一次不装。
                    log::line(&mesh_text::format(
                        id::LAUNCHER_TEXT_UPDATE_UNUSABLE,
                        &[&reason],
                    ));
                    None
                }
            },
            Job::Package { pkg, force } => Some(
                self.install(
                    pkg,
                    candidate(selected.as_ref()),
                    selected.as_ref().map(|slot| slot.version.as_str()),
                    force,
                )
                .map_err(AdvanceError::Install)?,
            ),
        };
        let Some(installed) = installed else {
            let Some(current) = selected.as_ref() else {
                return Err(AdvanceError::BeforeInstall(no_slot_error()));
            };
            return self
                .boot_current(current)
                .map(Outcome::Running)
                .map_err(|reason| {
                    // 普通启动失败不删任何文件，只把实际错误报出去。
                    log::line(&mesh_text::format(
                        id::LAUNCHER_TEXT_START_FAILED,
                        &[&current.version, &reason],
                    ));
                    AdvanceError::BeforeInstall(reason)
                });
        };
        match self.boot_candidate(&installed) {
            Ok(client) => Ok(Outcome::Running(client)),
            Err(failure @ BootFailure::NotStopped(_)) => {
                log::line(&mesh_text::format(
                    id::LAUNCHER_TEXT_START_FAILED,
                    &[&installed.version, &failure.reason()],
                ));
                Ok(Outcome::NotStopped(failure))
            }
            Err(failure) => {
                log::line(&mesh_text::format(
                    id::LAUNCHER_TEXT_START_FAILED,
                    &[&installed.version, &failure.reason()],
                ));
                Ok(Outcome::Failed { failure })
            }
        }
    }

    /// install 把包装进候选槽：先解到暂存目录，按最终落盘的内容校验，再提升为候选槽。
    ///
    /// 校验不过（解包出来的清单缺失、验签不过、文件集合不符）说明包本身不可用：
    /// 丢弃暂存目录、不记失败次数——记了只会让一个坏包把版本号钉死。拉起与启动确认
    /// 是下一步，失败才按版本计次。
    fn install(
        &self,
        pkg: &Path,
        target: &'static str,
        current_version: Option<&str>,
        force: bool,
    ) -> Result<Selected, String> {
        // 所有进入安装的包走同一道字节闸：Linux 的 update.tar.zst 不经过 run()，
        // 只在那里判等于给这条路留了后门。
        check_package_bytes(pkg)?;
        // 不变量：开始试运行之前 current 不得已经等于本次候选槽。
        //
        // 启动确认的唯一判据是「current 变成正在跑的那个槽」。若它本来就是这个槽，
        // 拉起之后的第一眼就会看见它，一次根本没提交过的安装会被当成确认成功，
        // 随后删掉旧槽。这个形状只能来自遗留指针（两个槽都无效时的 current 已被
        // reconcile 清掉），在这里明确拒绝，不去猜。
        if layout::read_current(&self.root) == Some(target) {
            return Err(mesh_text::format(
                id::LAUNCHER_ERROR_CANDIDATE_IS_CURRENT,
                &[&target],
            ));
        }
        let budget = Budget::package();
        let staging = staging_dir(&self.root);
        // 上一次事务被中断留下的暂存目录：一次事务只清理这一个固定路径，容量以
        // 一次解包预算为界。
        remove_dir(&staging)?;
        fs::create_dir_all(&staging)
            .map_err(|e| write_error(id::LAUNCHER_ERROR_CREATE_SLOT, &staging, &e))?;

        let outcome = self.fill_candidate(pkg, target, &staging, budget, current_version, force);
        if outcome.is_err() {
            // 坏包只留在暂存目录：候选槽一个字节都没动。
            remove_path(&staging);
        }
        outcome
    }

    /// 一次受预算的解包：在暂存目录里读出清单、验签、判版本与失败次数，再按最终
    /// 落盘内容核对文件集合，全部通过才提升为候选槽。
    fn fill_candidate(
        &self,
        pkg: &Path,
        target: &'static str,
        staging: &Path,
        budget: Budget,
        current_version: Option<&str>,
        force: bool,
    ) -> Result<Selected, String> {
        let manifest = unpack_package(pkg, staging, budget)?;
        // 签名与本机适用性一起判：签名证明清单出自发布私钥，不证明它是这一份。
        check_manifest(&manifest, &self.public)?;
        let version = manifest.version().to_string();

        // 降级防护：服务端把发布记录指回旧包时，客户端会当成“有新版本”下载下来。
        // 2026-11-26 两个种子就是这么被降级到 -3 的。 --force 留给手动修机器。
        if !force {
            if let Some(old) = current_version {
                if !version_order::is_newer(&version, old) {
                    return Err(mesh_text::format(
                        id::LAUNCHER_ERROR_NOT_NEWER,
                        &[&version, &old],
                    ));
                }
            }
            let failed = Failures::load(&self.data);
            if failed.exhausted(&version) {
                return Err(mesh_text::format(
                    id::LAUNCHER_ERROR_FAILURES_EXHAUSTED,
                    &[&version, &failed.count(&version)],
                ));
            }
        }
        log::line(&mesh_text::format(
            id::LAUNCHER_TEXT_INSTALLING,
            &[&version, &manifest.files().len()],
        ));

        // 按最终落盘的内容核对：签名授权的是一个文件集合，落盘结果必须与它一致。
        verify(staging, &manifest)?;
        // 提升之前再确认一次槽归属：解包期间 current 不得变成候选槽，否则接下来的
        // 启动确认在第一眼就会为真。
        if layout::read_current(&self.root) == Some(target) {
            return Err(mesh_text::format(
                id::LAUNCHER_ERROR_CANDIDATE_IS_CURRENT,
                &[&target],
            ));
        }
        self.promote(staging, &layout::slot_dir(&self.root, target))?;
        log::line(mesh_text::get(id::LAUNCHER_TEXT_VERIFIED));
        Ok(Selected {
            name: target,
            version,
        })
    }

    /// 暂存目录提升为候选槽：校验全部通过之后才动候选槽。
    ///
    /// 与解包同一文件系统，改名不复制字节。中断语义：候选槽被删掉而改名尚未完成
    /// 时它不存在（等价于没有有效清单），残留的暂存目录由下一次事务清掉。
    fn promote(&self, staging: &Path, slot: &Path) -> Result<(), String> {
        remove_dir(slot)?;
        fs::rename(staging, slot).map_err(|e| {
            mesh_text::format(
                id::LAUNCHER_ERROR_UNPACK,
                &[
                    &slot.display(),
                    &format!("从暂存目录改名失败：{}", io_reason(&e)),
                ],
            )
        })
    }

    /// 消费待装包 `<root>/update.tar.zst` 与它的摘要。
    ///
    /// `Ok(None)` 表示盘上没有包；`Err` 表示包不可用（已丢弃），调用方按普通启动
    /// 继续。无论哪种结局，包与摘要都不再有用。
    ///
    /// 只有 Linux 的常驻启动器消费 `update.tar.zst`：Windows 的交接走 `--file`，
    /// 包是命令参数，摘要也在命令行上。
    #[cfg(unix)]
    fn apply_pending(&self, state: &State) -> Result<Option<Selected>, String> {
        let pkg = self.data.join(UPDATE_FILE);
        if !pkg.is_file() {
            return Ok(None);
        }
        let digest = self.data.join(layout::UPDATE_DIGEST);
        let origin = state.selected();
        // 摘要就是客户端验过发布签名的那一份：对不上说明盘上的字节已经不是被授权
        // 的那一份，连候选槽都不该动。哈希之前先按文件大小拒绝：整包求摘要本身
        // 就是一次不受长度限制的读。
        let outcome = match check_package_bytes(&pkg) {
            Err(reason) => Err(reason),
            // 自动交接必须带摘要：没有它，盘上这份包与控制面授权的那一份之间只剩
            // 包内清单，安装就在缺一条授权记录的前提下发生了。手动安装是操作者
            // 的显式选择，走 run()，不经过这里。
            Ok(()) => match pending_digest(&digest) {
                Ok(None) => Err(mesh_text::format(
                    id::LAUNCHER_ERROR_PENDING_DIGEST,
                    &[&digest.display()],
                )),
                Ok(Some(want)) => match sha256_file(&pkg) {
                    Ok(got) if got.eq_ignore_ascii_case(&want) => self
                        .install(
                            &pkg,
                            candidate(origin.as_ref()),
                            origin.as_ref().map(|slot| slot.version.as_str()),
                            false,
                        )
                        .map(Some),
                    Ok(got) => Err(mesh_text::format(
                        id::LAUNCHER_ERROR_DIGEST_MISMATCH,
                        &[&got, &want],
                    )),
                    Err(e) => Err(e),
                },
                Err(e) => Err(e),
            },
        };
        // 安装事务是唯一可以删待装包的：普通启动不碰它，否则 Linux 上的更新永远装不上。
        // 摘要与包同生命周期：读到就一起删，别让下一份包继承上一份的摘要。
        remove_path(&pkg);
        remove_path(&digest);
        outcome
    }

    /// 拉起当前槽；普通启动的出口。
    ///
    /// 不做启动确认：`current` 本来就指着这个槽，确认恒为真，等下去只会多一条
    /// 永远走不进的分支。进程是死是活由调用方守着——Linux 的常驻启动器等它退出，
    /// Windows 的启动器拉起来就放手。
    fn boot_current(&self, selected: &Selected) -> Result<launch::Client, String> {
        start(&self.root, &self.data, selected.name, &self.public)
    }

    /// 拉起刚装好的候选槽并等它提交 `bin/current`；安装路径的出口。
    ///
    /// 失败时停掉候选槽、按版本记一次失败：`current` 不动、候选槽留着。
    /// 停不掉就不计数——它可能还活着，「起不来」还没被证明。调用方必须按
    /// BootFailure 的三种形状分别收尾，不能把它们当成同一种失败。
    fn boot_candidate(&self, installed: &Selected) -> Result<launch::Client, BootFailure> {
        log::line(&mesh_text::format(
            id::LAUNCHER_TEXT_STARTING,
            &[&installed.version],
        ));
        let mut client = match start(&self.root, &self.data, installed.name, &self.public) {
            Ok(client) => client,
            Err(reason) => {
                // 进程都没创建出来：这一次必然失败，按版本计次，免得同一版本被
                // 反复拉起、反复在同一个地方失败。
                record_failure(&self.data, &installed.version);
                return Err(BootFailure::Create(reason));
            }
        };
        match self.confirm(installed.name, &mut client) {
            Ok(()) => {
                clear_failure(&self.data, &installed.version);
                self.drop_old_slot(installed.name);
                Ok(client)
            }
            Err(reason) => {
                log::line(&mesh_text::format(
                    id::LAUNCHER_TEXT_BOOT_FAILED,
                    &[&installed.name],
                ));
                Err(self.candidate_failed(installed, reason, client.stop()))
            }
        }
    }

    /// 提交之后旧槽才是可丢的：此刻 `current` 已经指向新槽，旧槽既不是在跑的那一份，
    /// 也不是回滚材料。
    ///
    /// 只能在这里删：启动器无法区分一个有效槽是「上一次提交留下的旧版本」，还是
    /// 「这一次刚装好、还没确认的候选槽」——按「另一个槽有效就删」去做，会把刚失败
    /// 的候选槽一起删掉，那次安装从此无法重试。
    fn drop_old_slot(&self, keep: &str) {
        let old = other_slot(keep);
        if layout::slot_dir(&self.root, old).exists() {
            log::line(&mesh_text::format(id::LAUNCHER_TEXT_CLEAN_SLOT, &[&old]));
            remove_path(&layout::slot_dir(&self.root, old));
        }
    }

    /// 确认失败之后的收尾：先停掉候选槽，再按「停没停掉」分成两个结局。
    ///
    /// 停掉了才是「这一版起不来」，按版本记一次失败。停不掉则进程事实还在，
    /// 计数与回退都会把它当成「没在跑」——那会把一个还占着 TUN 与实例锁的进程
    /// 留在后面每一次安装的脚下。
    fn candidate_failed(
        &self,
        installed: &Selected,
        reason: String,
        stopped: Result<(), String>,
    ) -> BootFailure {
        match stopped {
            Ok(()) => {
                record_failure(&self.data, &installed.version);
                BootFailure::Confirm(reason)
            }
            Err(e) => {
                log::line(&mesh_text::format(id::LAUNCHER_TEXT_STOP_FAILED, &[&e]));
                BootFailure::NotStopped(mesh_text::format(
                    id::LAUNCHER_ERROR_CANDIDATE_NOT_STOPPED,
                    &[&installed.name, &e],
                ))
            }
        }
    }

    /// 等 `bin/current` 变成这个槽。客户端提交之后启动才算确认。
    fn confirm(&self, slot: &str, client: &mut launch::Client) -> Result<(), String> {
        wait_current(&self.root, slot, Instant::now() + WAIT_BOOT, || {
            client.exited()
        })?;
        log::line(&mesh_text::format(
            id::LAUNCHER_TEXT_BOOT_CONFIRMED,
            &[&slot],
        ));
        Ok(())
    }
}

/// 普通启动：选槽、必要时修复 `current`，然后拉起选中的槽。
///
/// 安装根可写时整段在写事务里；不可写时用只读句柄占住同一把锁——普通启动不写
/// 安装根，但仍要与写事务互斥，否则可能在别人换槽的脚下拉起旧槽。`current` 的
/// 修复只在能写时发生，客户端启动成功后会自己提交。
pub(crate) fn launch(root: &Path, data: &Path) -> Result<launch::Client, String> {
    launch_with_key(root, data, signing::RELEASE_PUBLIC_KEY)
}

/// 用给定公钥选槽并拉起的 [`launch`]。轮换公钥与测试走这一条，其余相同。
fn launch_with_key(root: &Path, data: &Path, public_hex: &str) -> Result<launch::Client, String> {
    match try_own_with_key(root, data, public_hex) {
        Ok(tx) => {
            let state = tx.state();
            if let Err(err) = tx.reconcile(&state) {
                // 普通启动不要求安装根可写：修不了就保持原样，启动确认不经过这里。
                log::line(&err);
            }
            let selected = state.selected().ok_or_else(no_slot_error)?;
            start(root, data, selected.name, public_hex)
        }
        Err(OwnError::ReadOnly(_)) => {
            // 锁留在这个作用域里：拉起客户端这一段与写事务互斥。
            let _guard = read_guard(root)?;
            let state = State::read(root, public_hex);
            let selected = state.selected().ok_or_else(no_slot_error)?;
            if state.needs_repair() {
                log::line(&mesh_text::format(
                    id::LAUNCHER_TEXT_REPAIR_CURRENT,
                    &[&selected.name],
                ));
                log::line(&mesh_text::format(
                    id::LAUNCHER_ERROR_CURRENT_WRITE,
                    &[
                        &layout::current_path(root).display(),
                        &mesh_text::get(id::LAUNCHER_ERROR_NEED_ADMIN),
                    ],
                ));
            }
            // 安装根不可写：收紧 DACL 这一步做不了（普通权限的启动器改不动它），
            // 但合格的安装树必须通过只读校验；不合格就拒绝启动，不给「先跑起来
            // 再让客户端补」留口子——客户端还没启动，没有第二次机会。
            start_read_only(root, data, selected.name, public_hex)
        }
        Err(err) => Err(err.message()),
    }
}

/// 安装根不可写时，用只读句柄占住同一把锁：普通启动仍与写事务互斥。
///
/// 锁文件不存在（还没人写过安装根）或读不了时返回 `None`：没有可占的对象，
/// 只读启动照常进行——安装根只读时也必须能启动。
fn read_guard(root: &Path) -> Result<Option<Lock>, String> {
    match acquire_existing_lock(&Lock::owner_path(root)) {
        Ok(lock) => Ok(lock),
        Err(mesh_install::Error::AlreadyRunning) => {
            Err(mesh_text::get(id::LAUNCHER_ERROR_INSTALL_ROOT_BUSY).to_string())
        }
        Err(mesh_install::Error::Io(err)) if err.kind() == std::io::ErrorKind::PermissionDenied => {
            Ok(None)
        }
        Err(err) => Err(err.to_string()),
    }
}

/// 普通启动出口：拉起选中的槽，随即放手。
#[cfg(windows)]
pub(crate) fn launch_installed(root: &Path, data: &Path) -> Result<(), String> {
    let client = launch(root, data)?;
    drop(client);
    Ok(())
}

/// 两个槽互为候选：非当前槽就是候选槽，不需要任何记录。
fn other_slot(slot: &str) -> &'static str {
    if slot == layout::SLOT_ALICE {
        layout::SLOT_BOB
    } else {
        layout::SLOT_ALICE
    }
}

/// 装包的目标槽：有可判定的当前槽就装另一个，判不出来（首次安装）固定 `alice`。
fn candidate(selected: Option<&Selected>) -> &'static str {
    selected.map_or(layout::SLOT_ALICE, |slot| other_slot(slot.name))
}

/// 没有可启动版本时的错误。首次安装也走这里：装包路径不会用到它。
fn no_slot_error() -> String {
    mesh_text::get(id::LAUNCHER_ERROR_NO_SLOT).to_string()
}

/// run 是手动安装入口（--file / --url）。
///
/// 顺序是契约里的那条：等旧客户端让位 → 清理与选槽 → 装进候选槽 → 拉起并等它提交。
/// 失败一律经 [`settle`] 收口：客户端已经退出，没有人替它把节点拉回来。
pub fn run(
    root: &Path,
    data: &Path,
    source: Source,
    want_sha: Option<String>,
    wait_for: Option<u32>,
    force: bool,
) -> Result<(), String> {
    // 整个事务在所有权之内：从等旧客户端、清理槽到启动确认，中间不放锁。
    let tx = own(root, data)?;
    match run_locked(&tx, source, want_sha, wait_for, force) {
        Ok(()) => Ok(()),
        Err(failure) => Err(settle(&tx, failure)),
    }
}

/// 事务失败的两类结局：原因，以及「能不能把可信旧槽拉回来」。
///
/// 结论只由进程事实给出，不由实例锁观测代替：候选进程没创建、或已确认停止，旧槽
/// 才值得拉回来；停止未确认时它可能还活着，再起一个只会与它抢 `instance.lock`
/// 与同一个 TUN。
enum RunFailure {
    /// 进程事实说明没有候选实例留下：可以恢复旧槽。
    Recoverable(String),
    /// 候选是否停止未确认：不得恢复，也不得当作可重试的失败。
    NotStopped(String),
}

impl RunFailure {
    /// 候选启动失败的分类：三种形状里只有「停止未确认」不允许恢复。
    fn from_boot(failure: BootFailure) -> Self {
        match failure {
            BootFailure::NotStopped(reason) => RunFailure::NotStopped(reason),
            BootFailure::Create(reason) | BootFailure::Confirm(reason) => {
                RunFailure::Recoverable(reason)
            }
        }
    }
}

/// 拿到安装根写权之后要做的全部事。失败按进程事实分类，由 [`settle`] 决定要不要
/// 把旧版本拉回来——包缺失、摘要读不出、下载失败这些早期出口同样要能
/// 恢复，不只是安装与启动确认。
fn run_locked(
    tx: &Tx,
    source: Source,
    want_sha: Option<String>,
    wait_for: Option<u32>,
    force: bool,
) -> Result<(), RunFailure> {
    let data = tx.data.as_path();
    if let Some(pid) = wait_for {
        log::line(&mesh_text::format(id::LAUNCHER_TEXT_WAIT_PROCESS, &[&pid]));
        launch::wait_exit(pid, WAIT_CLIENT).map_err(RunFailure::Recoverable)?;
    }
    // 等一个进程退出只是一条生命周期信息：它不证明实例锁已经放开（等的可能不是
    // 那个客户端，等待期间也可能又起了一个）。装包前统一按实例锁确认一次，否则
    // 就是在别人的脚下换槽目录。
    if client_running(data) {
        return Err(RunFailure::Recoverable(
            mesh_text::get(id::INSTALL_ERROR_ALREADY_RUNNING).to_string(),
        ));
    }

    let pkg = match source {
        Source::File(p) => p,
        Source::Url(url) => {
            let dest = data.join(UPDATE_FILE);
            log::line(&mesh_text::format(id::LAUNCHER_TEXT_DOWNLOAD, &[&url]));
            download(&url, &dest).map_err(RunFailure::Recoverable)?;
            dest
        }
    };

    // 摘要之前先按文件大小拒绝：--file 收的是用户给的文件，整包求摘要本身就是
    // 一次不受长度限制的读。这个闸与 install() 里那道是同一个函数、同一组上限。
    check_package_bytes(&pkg).map_err(RunFailure::Recoverable)?;
    // 这一条只防“下载完成到安装之间”包被换掉，与解包结果无关。
    let sum = sha256_file(&pkg).map_err(RunFailure::Recoverable)?;
    // 只有自己下载到 <root>/update.tar.zst 的那份才删：--file 给的是用户的文件，
    // 同样的路径成功安装时反而保留，两种结果不该由失败与否决定。
    let downloaded = pkg == data.join(UPDATE_FILE);
    if let Some(want) = want_sha {
        if !sum.eq_ignore_ascii_case(&want) {
            if downloaded {
                let _ = fs::remove_file(&pkg);
            }
            return Err(RunFailure::Recoverable(mesh_text::format(
                id::LAUNCHER_ERROR_DIGEST_MISMATCH,
                &[&sum, &want],
            )));
        }
    }
    log::line(&mesh_text::format(
        id::LAUNCHER_TEXT_PACKAGE_DIGEST,
        &[&sum],
    ));

    let outcome = tx.advance(Job::Package { pkg: &pkg, force });
    if downloaded {
        let _ = fs::remove_file(&pkg);
    }
    match outcome {
        Ok(Outcome::Running(client)) => {
            #[cfg(unix)]
            {
                // Linux 的客户端由常驻启动器托管：这一次拉起只为确认它能跑，确认之后
                // 收手，交给 systemd 的 ExecStart 正式接管——否则系统里会多一个不受
                // 监督的客户端，下一次服务启动还会撞上它的 instance.lock。
                //
                // 停不掉就是失败：临时客户端还握着 instance.lock，systemd 接管的那一份
                // 起不来，而安装已经报「完成」。这里不宣完成。
                let mut client = client;
                client.stop().map_err(|e| {
                    // 停不掉意味着这个进程可能还活着：与 Windows 的 NotStopped 同一类，
                    // 不属于可恢复的安装失败。
                    RunFailure::NotStopped(mesh_text::format(
                        id::LAUNCHER_ERROR_WAIT_CLIENT_EXIT,
                        &[&e],
                    ))
                })?;
                log::line(mesh_text::get(id::LAUNCHER_TEXT_INSTALLED_FOR_SYSTEMD));
            }
            #[cfg(windows)]
            {
                drop(client);
                log::line(mesh_text::get(id::LAUNCHER_TEXT_INSTALLED));
            }
            Ok(())
        }
        // 停不下来：候选进程可能还活着。此刻把当前槽拉起来只会与它抢 instance.lock，
        // 所以不回退、不宣告完成，把失败原样交出去。
        Ok(Outcome::NotStopped(failure)) => Err(RunFailure::from_boot(failure)),
        Ok(Outcome::Failed { failure }) => Err(RunFailure::from_boot(failure)),
        // 选槽或修 current 失败：候选槽还没动，也不该顺手拉起当前槽。
        Err(err @ AdvanceError::BeforeInstall(_)) => {
            Err(RunFailure::Recoverable(err.reason().to_string()))
        }
        Err(AdvanceError::Install(reason)) => {
            log::line(&mesh_text::format(
                id::LAUNCHER_TEXT_INSTALL_FAILED,
                &[&reason],
            ));
            Err(RunFailure::Recoverable(reason))
        }
    }
}

/// 事务出口：按失败分类决定要不要把可信旧槽拉回来。
///
/// 「候选停止未确认」直接报错，不进恢复：那是进程事实，不是安装错误。其余失败都
/// 说明没有候选实例在跑（进程没创建，或确认之后已经停掉），旧槽可以重拉。
fn settle(tx: &Tx, failure: RunFailure) -> String {
    match failure {
        RunFailure::Recoverable(reason) => recover(tx, reason),
        RunFailure::NotStopped(reason) => reason,
    }
}

/// 失败收口：能确认「没有别的实例在跑、还有一个可信旧槽」时把旧版本拉回来。
///
/// 只有 Windows 走这一条：启动器拉起后不保留进程，客户端已经退出，没有人会再
/// 启动旧版本。是否允许恢复由 [`settle`] 按进程事实分类给出（候选停不下来就根本
/// 不进这里）；这里的实例锁观测只回答「此刻有没有另一个客户端在跑」，不代替
/// 候选的停止确认。第一次安装（没有可选中的槽）没有可拉起的版本，也不恢复。
#[cfg(windows)]
fn recover(tx: &Tx, reason: String) -> String {
    if client_running(&tx.data) {
        return reason;
    }
    let Some(current) = tx.state().selected() else {
        return reason;
    };
    match tx.boot_current(&current) {
        Ok(client) => {
            drop(client);
            log::line(mesh_text::get(id::LAUNCHER_TEXT_RELOADED));
            reason
        }
        Err(reload) => {
            mesh_text::format(id::LAUNCHER_ERROR_INSTALL_AND_RELOAD, &[&reason, &reload])
        }
    }
}

/// Linux 上没有「把当前槽拉回来」这一步：下一次启动由常驻启动器负责。
#[cfg(unix)]
fn recover(_tx: &Tx, reason: String) -> String {
    reason
}

/// 有没有客户端正占着这个安装根。
///
/// 判据与客户端自己启动时用的是同一个锁文件（`instance.lock`，在数据根下）：
/// 拿得到就是没人在跑，拿不到就是有。拿到之后立刻放开——这里只是观察；
/// 「观察之后不会又起来一个客户端」由安装事务的 `install.lock` 保证：普通启动
/// 在写安装根或只读占锁之后才拉起客户端。
fn client_running(data: &Path) -> bool {
    match acquire_lock(&Lock::path(data)) {
        Ok(lock) => {
            drop(lock);
            false
        }
        Err(_) => true,
    }
}

fn staging_dir(root: &Path) -> PathBuf {
    root.join(layout::BIN).join(STAGING)
}

/// 写安装根时的 IO 错误：权限不足补一句能照做的提示，其余保留系统原因。
fn io_reason(err: &std::io::Error) -> String {
    if err.kind() == std::io::ErrorKind::PermissionDenied {
        return format!("{}（{err}）", mesh_text::get(id::LAUNCHER_ERROR_NEED_ADMIN));
    }
    err.to_string()
}

fn write_error(context: &'static str, path: &Path, err: &std::io::Error) -> String {
    mesh_text::format(context, &[&path.display(), &io_reason(err)])
}

fn remove_dir(path: &Path) -> Result<(), String> {
    match fs::remove_dir_all(path) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(write_error(id::LAUNCHER_ERROR_REMOVE_DIR, path, &e)),
    }
}

fn remove_path(target: &Path) {
    let outcome = if target.is_dir() {
        fs::remove_dir_all(target)
    } else {
        fs::remove_file(target)
    };
    if let Err(e) = outcome {
        if e.kind() != std::io::ErrorKind::NotFound {
            log::line(&mesh_text::format(
                id::LAUNCHER_TEXT_CLEANUP_FAILED,
                &[&target.display(), &e],
            ));
        }
    }
}

/// 记一次「这个版本没起来」。版本号读不出来（安装根已经坏了）时不记：
/// 一条空键只会让下一次判断更难读。
fn record_failure(root: &Path, version: &str) {
    if !version.is_empty() {
        Failures::load(root).record(version);
    }
}

/// 某个版本确认启动成功后调用，把这个版本的记录抹掉。
fn clear_failure(root: &Path, version: &str) {
    if !version.is_empty() {
        Failures::load(root).clear(version);
    }
}

/// 进入安装的包的字节闸：超过 [`PACKAGE_BYTES`] 的包在求摘要、读清单之前就拒绝。
///
/// 两条入口（`--file` / `--url` 的 `run()`，Linux 常驻启动器的 `update.tar.zst`）
/// 走同一个函数：一个包因为来路不同而免检，等于没有上限。
fn check_package_bytes(pkg: &Path) -> Result<(), String> {
    let size = fs::metadata(pkg)
        .map_err(|e| mesh_text::format(id::LAUNCHER_ERROR_OPEN_PACKAGE, &[&pkg.display(), &e]))?
        .len();
    if size > PACKAGE_BYTES {
        return Err(package_error(
            pkg,
            &format!("包有 {size} 字节，超过上限 {PACKAGE_BYTES} 字节"),
        ));
    }
    Ok(())
}

/// 一遍读完包：按预算把每个条目写进 `dest`，同时读出包根清单。
///
/// 条目数、声明字节、实际写出字节、清单字节、窗口与截止时刻只有这一份实现。
/// 清单必须在动候选槽之前读出来：条目过多、清单过大、条目不是普通文件名，
/// 都在这里拒绝。
fn unpack_package(pkg: &Path, dest: &Path, budget: Budget) -> Result<Manifest, String> {
    unpack_package_with(pkg, dest, budget, UNPACK_WINDOW_LOG)
}

/// 同 [`unpack_package`]，但解压器的窗口上限由调用方给：测试用它证明这一道预算
/// 真的生效。
fn unpack_package_with(
    pkg: &Path,
    dest: &Path,
    budget: Budget,
    window_log: u32,
) -> Result<Manifest, String> {
    let file = File::open(pkg)
        .map_err(|e| mesh_text::format(id::LAUNCHER_ERROR_OPEN_PACKAGE, &[&pkg.display(), &e]))?;
    let mut decoder = zstd::Decoder::new(file).map_err(|e| {
        mesh_text::format(id::LAUNCHER_ERROR_DECOMPRESS_PACKAGE, &[&pkg.display(), &e])
    })?;
    // 窗口大小写在包自己的帧头里：不设上限，一个 20 MiB 的包就能让解压器申请
    // 几 GiB。这一道与「解压后总字节」分开，管的正是解压器要占多少内存。
    decoder.window_log_max(window_log).map_err(|e| {
        mesh_text::format(id::LAUNCHER_ERROR_DECOMPRESS_PACKAGE, &[&pkg.display(), &e])
    })?;
    let mut archive = tar::Archive::new(decoder);
    let entries = archive
        .entries()
        .map_err(|e| mesh_text::format(id::LAUNCHER_ERROR_READ_PACKAGE, &[&e]))?;
    let mut count = 0usize;
    let mut declared = 0u64;
    let mut written = 0u64;
    let mut seen = BTreeSet::new();
    let mut manifest: Option<Manifest> = None;
    let mut buf = [0u8; 64 * 1024];
    for entry in entries {
        let mut entry =
            entry.map_err(|e| mesh_text::format(id::LAUNCHER_ERROR_READ_PACKAGE_ENTRY, &[&e]))?;
        count += 1;
        if count > budget.entries {
            return Err(package_error(
                pkg,
                &format!("条目超过上限 {}", budget.entries),
            ));
        }
        if Instant::now() > budget.deadline {
            return Err(package_error(pkg, "读包超过时限"));
        }
        declared = declared.saturating_add(entry.size());
        if declared > budget.unpacked {
            return Err(package_error(
                pkg,
                &format!("声明的解压后字节数超过上限 {}", budget.unpacked),
            ));
        }
        let path = entry
            .path()
            .map_err(|e| mesh_text::format(id::LAUNCHER_ERROR_READ_ENTRY_NAME, &[&e]))?;
        let Some(name) = path
            .to_str()
            .filter(|name| manifest::is_plain_file_name(name))
        else {
            return Err(package_error(pkg, &format!("条目 {path:?} 不是普通文件名")));
        };
        let is_manifest = path.as_os_str() == layout::MANIFEST;
        let name = name.to_string();
        if !seen.insert(name.clone()) {
            return Err(package_error(pkg, &format!("条目 {name} 出现两次")));
        }
        // 条目类型与名字是两条判据：符号链接、目录、设备节点都不能落盘。
        if !entry.header().entry_type().is_file() {
            return Err(package_error(pkg, &format!("条目 {name} 不是普通文件")));
        }
        let target = dest.join(&name);
        let mut out = File::create(&target).map_err(|e| {
            mesh_text::format(id::LAUNCHER_ERROR_CREATE_FILE, &[&target.display(), &e])
        })?;
        if is_manifest {
            // 清单读进内存并解析，字节数单独有上限；同一份字节也落盘，校验阶段
            // 读的是磁盘上的那一份。
            let text = bounded_text(pkg, &mut entry, budget.manifest)?;
            written += text.len() as u64;
            if written > budget.unpacked {
                return Err(package_error(
                    pkg,
                    &format!("解压后超过上限 {} 字节", budget.unpacked),
                ));
            }
            out.write_all(text.as_bytes()).map_err(|e| {
                mesh_text::format(id::LAUNCHER_ERROR_WRITE_FILE, &[&target.display(), &e])
            })?;
            manifest =
                Some(Manifest::parse(&text).map_err(|e| {
                    mesh_text::format(id::LAUNCHER_ERROR_PARSE_VERSION_JSON, &[&e])
                })?);
        } else {
            loop {
                let n = entry
                    .read(&mut buf)
                    .map_err(|e| mesh_text::format(id::LAUNCHER_ERROR_READ_PACKAGE, &[&e]))?;
                if n == 0 {
                    break;
                }
                written += n as u64;
                if written > budget.unpacked {
                    return Err(package_error(
                        pkg,
                        &format!("解压后超过上限 {} 字节", budget.unpacked),
                    ));
                }
                if Instant::now() > budget.deadline {
                    return Err(package_error(pkg, "解包超过时限"));
                }
                out.write_all(&buf[..n]).map_err(|e| {
                    mesh_text::format(id::LAUNCHER_ERROR_WRITE_FILE, &[&target.display(), &e])
                })?;
            }
        }
        drop(out);
        // 包里每一项都是要执行的东西（清单除外，设了也无害）。文件是逐字节写出来的，
        // 权限得自己给：少了可执行位，拉起就是 EACCES，而清单与文件集合全都是对的，
        // 排查时最容易看错方向。
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&target, fs::Permissions::from_mode(0o755)).map_err(|e| {
                mesh_text::format(id::LAUNCHER_ERROR_CREATE_FILE, &[&target.display(), &e])
            })?;
        }
    }
    manifest.ok_or_else(|| mesh_text::get(id::LAUNCHER_ERROR_NO_VERSION_JSON).to_string())
}

/// 读一个条目的文本，字节数有上限：清单是一小段 JSON，一个 64 KiB 的
/// version.json 已经说明这份包不是出包脚本产出的。
fn bounded_text<R: Read>(pkg: &Path, entry: R, max: u64) -> Result<String, String> {
    let mut text = String::new();
    entry
        .take(max + 1)
        .read_to_string(&mut text)
        .map_err(|e| mesh_text::format(id::LAUNCHER_ERROR_READ_VERSION_JSON, &[&e]))?;
    if text.len() as u64 > max {
        return Err(package_error(pkg, &format!("清单超过上限 {max} 字节")));
    }
    Ok(text)
}

fn package_error(pkg: &Path, reason: &str) -> String {
    mesh_text::format(
        id::LAUNCHER_ERROR_READ_PACKAGE,
        &[&format!("{}（{reason}）", pkg.display())],
    )
}

/// 清单既要是发布方签的，也要是给这台机器的。
///
/// 签名证明内容出自发布私钥，不证明它是**这一份**：别的平台、别的槽位的清单同样
/// 能验签通过，所以槽位与平台由验签方对着自己的环境判断，清单自己说了不算。
/// 装包、选槽、手动装后的拉起都走这一条：三处各自组合检查项，迟早有一处漏。
fn check_manifest(manifest: &Manifest, public_hex: &str) -> Result<(), String> {
    if !manifest.verify_with(public_hex) {
        return Err(mesh_text::get(id::LAUNCHER_ERROR_MANIFEST_SIGNATURE_INVALID).to_string());
    }
    if manifest.slot() != signing::SLOT_CLIENT || manifest.platform() != platform::id() {
        return Err(mesh_text::format(
            id::LAUNCHER_ERROR_MANIFEST_IDENTITY,
            &[
                &manifest.slot(),
                &manifest.platform(),
                &signing::SLOT_CLIENT,
                &platform::id(),
            ],
        ));
    }
    Ok(())
}

/// 待装包的整包摘要：文件不在就是「没有摘要」，自动交接据此拒绝安装。
///
/// 内容是客户端验过发布签名的那一份摘要。文件在但读不出来是明确的失败——写坏的
/// 交接不该悄悄退化成只验清单。长度与字符集在读取之前就卡住：这个文件是外部可写
/// 的输入，一次性读入任意大小的文件不该有机会发生。
#[cfg(unix)]
fn pending_digest(path: &Path) -> Result<Option<String>, String> {
    let meta = match fs::metadata(path) {
        Ok(meta) => meta,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => {
            return Err(mesh_text::format(
                id::LAUNCHER_ERROR_READ_FILE,
                &[&path.display(), &e],
            ))
        }
    };
    if meta.len() > MAX_DIGEST_BYTES as u64 {
        return Err(mesh_text::format(
            id::LAUNCHER_ERROR_PENDING_DIGEST,
            &[&path.display()],
        ));
    }
    match fs::read_to_string(path) {
        Ok(text) => {
            let text = text.trim();
            if text.len() != SHA256_HEX_LEN || !text.bytes().all(|b| b.is_ascii_hexdigit()) {
                return Err(mesh_text::format(
                    id::LAUNCHER_ERROR_PENDING_DIGEST,
                    &[&path.display()],
                ));
            }
            Ok(Some(text.to_ascii_lowercase()))
        }
        Err(e) => Err(mesh_text::format(
            id::LAUNCHER_ERROR_READ_FILE,
            &[&path.display(), &e],
        )),
    }
}

/// 一个槽是否有效：清单验签通过，且目录与清单是**同一个集合**。
///
/// 只核对清单列出的文件不够：签名授权的是一个文件集合，不是一份白名单。目录里
/// 多出来的文件同样会被加载（Windows 的 DLL 搜索、Linux 的 `LD_LIBRARY_PATH` 相邻
/// 目录），所以多一个也是「安装根被人动过」。`version.json` 是唯一例外——它自己
/// 写不进自己的摘要，靠 `signature` 保护。
fn verify_slot(dir: &Path, public_hex: &str) -> Result<Manifest, String> {
    let manifest = manifest::read(&dir.join(layout::MANIFEST)).map_err(|err| err.to_string())?;
    check_manifest(&manifest, public_hex)?;
    verify(dir, &manifest)?;
    Ok(manifest)
}

/// 某个槽的有效版本号；槽无效（没有清单、验签不过、文件集合不符）就是 `None`。
fn valid_version(dir: &Path, public_hex: &str) -> Option<String> {
    verify_slot(dir, public_hex)
        .ok()
        .map(|manifest| manifest.version().to_string())
}

fn verify(bin: &Path, manifest: &Manifest) -> Result<(), String> {
    // 主程序与内核必须出现在清单里：一份「格式合法、内容齐全」却不含这两者的
    // 清单，装上去的结果就是起不来。
    for required in [platform::client_exe(), platform::core_name()] {
        if !manifest.files().contains_key(required) {
            return Err(mesh_text::format(
                id::LAUNCHER_ERROR_MISSING_FILE,
                &[&required],
            ));
        }
    }

    // 先取实际目录：文件名 → 是不是普通文件。遍历里的错误不能吞掉——读不动的
    // 目录不等于「与清单一致」。
    let mut present: BTreeMap<String, bool> = BTreeMap::new();
    let entries = fs::read_dir(bin)
        .map_err(|e| mesh_text::format(id::LAUNCHER_ERROR_READ_DIR, &[&bin.display(), &e]))?;
    for entry in entries {
        let entry = entry.map_err(|e| {
            mesh_text::format(id::LAUNCHER_ERROR_READ_DIR_ENTRY, &[&bin.display(), &e])
        })?;
        let name = entry.file_name().to_string_lossy().into_owned();
        let kind = entry
            .file_type()
            .map_err(|e| mesh_text::format(id::LAUNCHER_ERROR_ENTRY_TYPE, &[&name, &e]))?;
        present.insert(name, kind.is_file());
    }

    // 集合必须精确相等：签名授权的是一个文件集合，不是一份白名单。清单之外的文件
    // 同样会被加载，多一个也算「安装根被人动过」，少一个就是装残了。
    // `version.json` 是唯一例外：它写不进自己的摘要，但类型要跟其余文件一样。
    for (name, regular) in &present {
        if name == layout::MANIFEST {
            if !regular {
                return Err(mesh_text::format(
                    id::LAUNCHER_ERROR_UNEXPECTED_FILE,
                    &[&name],
                ));
            }
            continue;
        }
        if !regular || !manifest.files().contains_key(name) {
            return Err(mesh_text::format(
                id::LAUNCHER_ERROR_UNEXPECTED_FILE,
                &[&name],
            ));
        }
    }

    // 集合对上了才读摘要：读的是清单允许、且确实落在目录里的那几个文件。逐个求
    // 摘要的同时累计字节——清单是签名过的，但它只写摘要、不写大小，一个被塞进
    // 槽里的超大文件会让这一次验证变成没有上限的读。
    let mut total: u64 = 0;
    for (name, want) in manifest.files() {
        if !present.get(name).copied().unwrap_or(false) {
            return Err(mesh_text::format(id::LAUNCHER_ERROR_MISSING_FILE, &[&name]));
        }
        let path = bin.join(name);
        let len = fs::metadata(&path)
            .map_err(|e| write_error(id::LAUNCHER_ERROR_READ_FILE, &path, &e))?
            .len();
        total = total.saturating_add(len);
        if total > MAX_SLOT_BYTES {
            return Err(mesh_text::format(
                id::LAUNCHER_ERROR_SLOT_TOO_LARGE,
                &[&bin.display(), &MAX_SLOT_BYTES],
            ));
        }
        let got = sha256_file(&path)?;
        if !got.eq_ignore_ascii_case(want) {
            return Err(mesh_text::format(
                id::LAUNCHER_ERROR_FILE_DIGEST_MISMATCH,
                &[&name],
            ));
        }
    }
    Ok(())
}

/// 包、或槽里某个文件的完整摘要。读不动时带上路径与系统错误：两条调用路径都要
/// 说清是哪个文件、为什么读不了。
fn sha256_file(path: &Path) -> Result<String, String> {
    artifact::digest(path)
        .map_err(|e| mesh_text::format(id::LAUNCHER_ERROR_READ_FILE, &[&path.display(), &e]))
}

/// 拉起一个槽里的客户端。
///
/// 执行前有两道判据，任一不过都拒绝执行：
///
/// 1. 这一槽的清单签名与逐文件摘要：选槽或装包时验过，但那之后目录仍然可写，
///    改动可以发生在同一个窗口里。它证明「即将执行的字节就是发布方签的那一份」。
/// 2. 安装树的权限：那棵树上没有别人能写的洞（[`mesh_install::ensure_install_tree`]）。
///
/// 第二道现在会拦。启动器拉起客户端时是提权进程（开机自启是最高权限的计划任务，
/// 更新交接由提权的客户端发起），`ensure_install_tree` 的收紧与校验都能做完；
/// 失败说明安装根真的不合格，而不是「先跑起来，等客户端自己补」——客户端还没
/// 启动，没有第二次机会。
fn start(root: &Path, data: &Path, slot: &str, public_hex: &str) -> Result<launch::Client, String> {
    start_with(
        root,
        data,
        slot,
        public_hex,
        mesh_install::ensure_install_tree,
    )
}

/// 拉起一个槽里的客户端，安装树只校验、不收紧。
///
/// 只读普通启动用这一条：安装根不可写时启动器改不动 DACL，但合格的树必须通过
/// 校验；不合格就拒绝启动，不给「先跑起来再让客户端补」留口子。
fn start_read_only(
    root: &Path,
    data: &Path,
    slot: &str,
    public_hex: &str,
) -> Result<launch::Client, String> {
    start_with(
        root,
        data,
        slot,
        public_hex,
        mesh_install::verify_install_tree,
    )
}

/// [`start`] 的可注入版本：`trust` 是执行前对安装树的要求。测试用它替换真实
/// 的 DACL 收紧与校验，不往系统目录里造安装树。
fn start_with(
    root: &Path,
    data: &Path,
    slot: &str,
    public_hex: &str,
    trust: impl FnOnce(&Path, &Path) -> std::io::Result<()>,
) -> Result<launch::Client, String> {
    let dir = layout::slot_dir(root, slot);
    let exe = dir.join(launch::CLIENT_EXE);
    if !exe.is_file() {
        return Err(mesh_text::format(
            id::LAUNCHER_ERROR_CLIENT_MISSING,
            &[&exe.display()],
        ));
    }
    verify_slot(&dir, public_hex).map_err(|reason| {
        mesh_text::format(id::LAUNCHER_ERROR_SLOT_UNTRUSTED, &[&slot, &reason])
    })?;
    trust(root, &dir)
        .map_err(|err| mesh_text::format(id::LAUNCHER_ERROR_SLOT_UNTRUSTED, &[&slot, &err]))?;
    log::line(&mesh_text::format(id::LAUNCHER_TEXT_START_CLIENT, &[&slot]));
    launch::start(&exe, root, data)
}

/// wait_current 等客户端提交这个槽。进程提前退出是「装上就崩」，越早知道越好；
/// 两个平台同一个判据：它是不是还活着由 `exited` 回答（调用方传进程句柄）。
///
/// 前提：拉起之前 `bin/current` 不得已经等于这个槽。安装路径在清空候选槽之前
/// 判过这一条（`Tx::install`），所以「看见 current 等于该槽」才等价于
/// 「这一次启动提交了它」——否则一个遗留指针会让确认在第一眼就为真。
///
/// `exited` 是唯一的可测试缝隙：确认逻辑只有「看到 current、看到进程退出、超时」
/// 三种结局，不必为了测它造一个会写文件的客户端。
fn wait_current(
    root: &Path,
    slot: &str,
    deadline: Instant,
    mut exited: impl FnMut() -> Result<Option<i32>, String>,
) -> Result<(), String> {
    loop {
        if layout::read_current(root).is_some_and(|name| name == slot) {
            return Ok(());
        }
        if let Some(code) = exited()? {
            return Err(mesh_text::format(
                id::LAUNCHER_ERROR_CLIENT_EXITED_IMMEDIATELY,
                &[&code],
            ));
        }
        if Instant::now() >= deadline {
            return Err(mesh_text::format(
                id::LAUNCHER_ERROR_BOOT_TIMEOUT,
                &[&WAIT_BOOT.as_secs()],
            ));
        }
        std::thread::sleep(POLL);
    }
}

/// 下载先落 `<dest>.part`，成功才一次改名到正式名。
///
/// 正式名本身是「请安装」的信号：写到一半的文件被当成信号，启动器下一轮就会去
/// 解一个半截包。字节数与时限在流里判，不靠 `Content-Length`——那是对方的说法。
fn download(url: &str, dest: &Path) -> Result<(), String> {
    let tmp = part_path(dest);
    let _ = fs::remove_file(&tmp);
    download_into(url, &tmp, Instant::now() + DOWNLOAD_DEADLINE)?;
    fs::rename(&tmp, dest).map_err(|e| {
        let _ = fs::remove_file(&tmp);
        mesh_text::format(id::LAUNCHER_ERROR_WRITE_FILE, &[&dest.display(), &e])
    })
}

fn part_path(dest: &Path) -> PathBuf {
    let mut name = dest.as_os_str().to_os_string();
    name.push(".part");
    PathBuf::from(name)
}

/// 手动安装的下载。Linux 版走 system curl：静态 musl 下把 openssl 链进二进制
/// 不值得，而 Linux 上 curl 是标配。两条路的预算同一组数字。
#[cfg(windows)]
fn download_into(url: &str, tmp: &Path, deadline: Instant) -> Result<(), String> {
    let response = ureq::get(url)
        .timeout(DOWNLOAD_DEADLINE)
        .call()
        .map_err(|e| mesh_text::format(id::LAUNCHER_ERROR_DOWNLOAD, &[&e]))?;
    let mut reader = response.into_reader();
    copy_bounded(&mut reader, tmp, PACKAGE_BYTES, deadline).map(|_| ())
}

#[cfg(unix)]
fn download_into(url: &str, tmp: &Path, _deadline: Instant) -> Result<(), String> {
    let status = std::process::Command::new("curl")
        .args(["-fL", "--connect-timeout", "20", "--retry", "2"])
        .arg("--max-time")
        .arg(DOWNLOAD_DEADLINE.as_secs().to_string())
        .arg("--max-filesize")
        .arg(PACKAGE_BYTES.to_string())
        .arg("-o")
        .arg(tmp)
        .arg(url)
        .status()
        .map_err(|e| mesh_text::format(id::LAUNCHER_ERROR_CALL_CURL, &[&e]))?;
    if !status.success() {
        let _ = fs::remove_file(tmp);
        return Err(mesh_text::format(
            id::LAUNCHER_ERROR_DOWNLOAD_CURL,
            &[&status],
        ));
    }
    // curl 的 --max-filesize 在部分协议/版本上不生效，尺寸在这里再判一次。
    let size = fs::metadata(tmp)
        .map_err(|e| mesh_text::format(id::LAUNCHER_ERROR_WRITE_FILE, &[&tmp.display(), &e]))?
        .len();
    if size > PACKAGE_BYTES {
        let _ = fs::remove_file(tmp);
        return Err(mesh_text::format(
            id::LAUNCHER_ERROR_DOWNLOAD,
            &[&format!("包超过 {PACKAGE_BYTES} 字节")],
        ));
    }
    Ok(())
}

/// 把一个流写进临时文件，超过字节上限或时限就失败，并把半截文件删掉。
#[cfg(any(windows, test))]
fn copy_bounded<R: Read>(
    reader: &mut R,
    tmp: &Path,
    max: u64,
    deadline: Instant,
) -> Result<u64, String> {
    let outcome = copy_bounded_inner(reader, tmp, max, deadline);
    if outcome.is_err() {
        let _ = fs::remove_file(tmp);
    }
    outcome
}

#[cfg(any(windows, test))]
fn copy_bounded_inner<R: Read>(
    reader: &mut R,
    tmp: &Path,
    max: u64,
    deadline: Instant,
) -> Result<u64, String> {
    let mut file = File::create(tmp)
        .map_err(|e| mesh_text::format(id::LAUNCHER_ERROR_CREATE_FILE, &[&tmp.display(), &e]))?;
    let mut buf = vec![0u8; 64 * 1024];
    let mut written = 0u64;
    loop {
        if Instant::now() > deadline {
            return Err(mesh_text::format(
                id::LAUNCHER_ERROR_DOWNLOAD,
                &[&format!("下载超过 {}s", DOWNLOAD_DEADLINE.as_secs())],
            ));
        }
        let n = reader
            .read(&mut buf)
            .map_err(|e| mesh_text::format(id::LAUNCHER_ERROR_DOWNLOAD, &[&e]))?;
        if n == 0 {
            break;
        }
        written += n as u64;
        if written > max {
            return Err(mesh_text::format(
                id::LAUNCHER_ERROR_DOWNLOAD,
                &[&format!("包超过 {max} 字节")],
            ));
        }
        file.write_all(&buf[..n])
            .map_err(|e| mesh_text::format(id::LAUNCHER_ERROR_WRITE_FILE, &[&tmp.display(), &e]))?;
    }
    Ok(written)
}

#[cfg(test)]
mod tests {
    use super::*;
    use ed25519_dalek::{Signer, SigningKey};
    use proptest::prelude::*;
    use sha2::{Digest, Sha256};
    use std::collections::BTreeMap;
    use std::path::PathBuf;

    /// 小写十六进制。造摘要与签名只发生在测试里，生产代码不再需要它。
    fn hex(bytes: &[u8]) -> String {
        let mut out = String::with_capacity(bytes.len() * 2);
        for b in bytes {
            out.push_str(&format!("{b:02x}"));
        }
        out
    }

    fn temp_root(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "mesh-launcher-{tag}-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// 一个能通过安装树校验的安装根。
    ///
    /// Windows 上只有 `%ProgramFiles%` 下的目录合格：`%TEMP%` 的祖先链对当前用户
    /// 可写，校验会正确地拒绝它。建不出来（没有管理员权限）就返回 `None`，调用方
    /// 跳过——需要真正拉起客户端的用例在那种机器上没有意义。
    #[cfg(windows)]
    fn trusted_root(tag: &str) -> Option<PathBuf> {
        let base = std::env::var_os("ProgramFiles").map(PathBuf::from)?;
        if !base.is_dir() {
            return None;
        }
        let dir = base.join(format!(
            "mesh-launcher-{tag}-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).ok()?;
        Some(dir)
    }

    /// Unix 上收紧只改 mode，临时目录造得出来就是合格的安装根。
    #[cfg(unix)]
    fn trusted_root(tag: &str) -> Option<PathBuf> {
        Some(temp_root(tag))
    }

    /// 造一个 tar.zst 包：根上是清单，`entries` 是包里的文件。
    fn package(dir: &Path, manifest: &str, entries: &[(&str, &[u8])]) -> PathBuf {
        let path = dir.join("pkg.tar.zst");
        let file = fs::File::create(&path).unwrap();
        let encoder = zstd::Encoder::new(file, 3).unwrap();
        let mut builder = tar::Builder::new(encoder);
        append(&mut builder, "version.json", manifest.as_bytes());
        for (name, body) in entries {
            append(&mut builder, name, body);
        }
        let encoder = builder.into_inner().unwrap();
        encoder.finish().unwrap();
        path
    }

    fn append<W: std::io::Write>(builder: &mut tar::Builder<W>, name: &str, body: &[u8]) {
        let mut header = tar::Header::new_gnu();
        header.set_size(body.len() as u64);
        header.set_mode(0o644);
        header.set_cksum();
        builder.append_data(&mut header, name, body).unwrap();
    }

    fn test_key() -> SigningKey {
        SigningKey::from_bytes(&[5u8; 32])
    }

    fn public_hex(key: &SigningKey) -> String {
        hex(&key.verifying_key().to_bytes())
    }

    fn sha256_bytes(bytes: &[u8]) -> String {
        let mut hasher = Sha256::new();
        hasher.update(bytes);
        hex(&hasher.finalize())
    }

    /// 造一份签名正确的清单：摘要按文件内容算，签的是清单摘要。
    fn signed_manifest(key: &SigningKey, version: &str, entries: &[(&str, &[u8])]) -> String {
        signed_manifest_for(platform::id(), key, version, entries)
    }

    /// 同 [`signed_manifest`]，但清单声明的平台由调用方给：用来单独改这一个条件。
    fn signed_manifest_for(
        manifest_platform: &str,
        key: &SigningKey,
        version: &str,
        entries: &[(&str, &[u8])],
    ) -> String {
        let files: BTreeMap<String, String> = entries
            .iter()
            .map(|(name, body)| (name.to_string(), sha256_bytes(body)))
            .collect();
        let message = signing::manifest_string(
            signing::SLOT_CLIENT,
            manifest_platform,
            version,
            &signing::files_digest(&files),
        );
        let signature = hex(&key.sign(message.as_bytes()).to_bytes());
        let pairs = files
            .iter()
            .map(|(name, sha)| format!("{name:?}:{sha:?}"))
            .collect::<Vec<_>>()
            .join(",");
        format!(
            r#"{{"version":"{version}","slot":"client","platform":"{manifest_platform}","files":{{{pairs}}},"signature":"{signature}"}}"#
        )
    }

    fn required_entries() -> [(&'static str, &'static [u8]); 2] {
        [
            (platform::client_exe(), b"client"),
            (platform::core_name(), b"core"),
        ]
    }

    /// 造一个合法包：清单按内容算摘要、用测试密钥签名。
    fn valid_package(dir: &Path, version: &str, entries: &[(&str, &[u8])]) -> PathBuf {
        let key = test_key();
        package(dir, &signed_manifest(&key, version, entries), entries)
    }

    /// 在 root 里造一个有效槽：目录、文件、与它们一致的签名清单。
    fn write_slot(
        root: &Path,
        slot: &str,
        key: &SigningKey,
        version: &str,
        entries: &[(&str, &[u8])],
    ) -> PathBuf {
        let dir = layout::slot_dir(root, slot);
        fs::create_dir_all(&dir).unwrap();
        for (name, body) in entries {
            fs::write(dir.join(name), body).unwrap();
        }
        fs::write(
            dir.join(layout::MANIFEST),
            signed_manifest(key, version, entries),
        )
        .unwrap();
        dir
    }

    /// 测试里的「这一个写事务」：取到安装根写权，用测试公钥验清单。
    fn open(root: &Path) -> Tx {
        own_with_key(root, root, &public_hex(&test_key())).unwrap()
    }

    /// 写事务拿不到锁时的错误：`Tx` 不含 Debug，用匹配取原因。
    fn own_error(root: &Path) -> String {
        match own(root, root) {
            Ok(_) => panic!("写事务不该拿到锁"),
            Err(err) => err,
        }
    }

    /// 只读选槽：选槽本身不写盘。
    fn selected(root: &Path) -> Option<Selected> {
        State::read(root, &public_hex(&test_key())).selected()
    }

    /// 解包的暂存目录；正常结束（成功或失败）之后都不该留下它。
    fn staging(root: &Path) -> PathBuf {
        staging_dir(root)
    }

    fn set_current(root: &Path, slot: &str) {
        layout::write_current(root, slot).unwrap();
    }

    fn count_failures(root: &Path, version: &str) -> u32 {
        Failures::load(root).count(version)
    }

    /// 一个包在解包后与自己的清单不符：装得上但校验不过，正是「坏包」的形状。
    fn mismatched_package(dir: &Path, version: &str) -> PathBuf {
        let key = test_key();
        let declared = required_entries();
        let actual: [(&str, &[u8]); 2] = [
            (platform::client_exe(), b"tampered client"),
            (platform::core_name(), b"core"),
        ];
        package(dir, &signed_manifest(&key, version, &declared), &actual)
    }

    #[test]
    fn a_tampered_slot_is_refused_before_launch() {
        let root = temp_root("slot-tampered");
        let key = test_key();
        write_slot(
            &root,
            layout::SLOT_ALICE,
            &key,
            "2026.11.27-1",
            &required_entries(),
        );
        // 换了二进制却没换清单：这正是「有人动过安装根」的形态。
        fs::write(
            layout::slot_dir(&root, layout::SLOT_ALICE).join(platform::client_exe()),
            b"evil",
        )
        .unwrap();
        assert!(selected(&root).is_none(), "换掉槽里的文件就必须拒绝启动");
        let _ = fs::remove_dir_all(&root);
    }

    /// 清单之外的文件同样要被拒：签名授权的是一个文件集合，不是一份白名单。
    #[test]
    fn a_file_outside_the_manifest_is_refused() {
        let root = temp_root("slot-extra");
        let key = test_key();
        let dir = write_slot(
            &root,
            layout::SLOT_ALICE,
            &key,
            "2026.11.27-1",
            &required_entries(),
        );
        fs::write(dir.join("extra.dll"), b"planted").unwrap();
        assert!(selected(&root).is_none());
        let _ = fs::remove_dir_all(&root);
    }

    /// 清单合法但不含内核：装上去也起不来，所以选槽阶段就判它不可用。
    #[test]
    fn a_manifest_without_the_core_is_refused() {
        let root = temp_root("slot-no-core");
        let key = test_key();
        write_slot(
            &root,
            layout::SLOT_ALICE,
            &key,
            "2026.11.27-1",
            &[(platform::client_exe(), b"client")],
        );
        assert!(selected(&root).is_none());
        let _ = fs::remove_dir_all(&root);
    }

    /// 清单与槽完全一致，但签名不是这个公钥签的：文件摘要那一关会全过，
    /// 只有验签能拦住——这正是加签名的理由。
    #[test]
    fn a_manifest_signed_by_another_key_is_refused() {
        let root = temp_root("slot-other-key");
        let stranger = SigningKey::from_bytes(&[9u8; 32]);
        write_slot(
            &root,
            layout::SLOT_ALICE,
            &stranger,
            "2026.11.27-1",
            &required_entries(),
        );
        assert!(selected(&root).is_none(), "别的密钥签出来的清单不能过");
        let _ = fs::remove_dir_all(&root);
    }

    /// 清单文件本身也在集合里：它免摘要，但类型仍要是普通文件。
    #[test]
    fn a_manifest_that_is_a_directory_is_refused() {
        let root = temp_root("slot-manifest-dir");
        let dir = layout::slot_dir(&root, layout::SLOT_ALICE);
        fs::create_dir_all(dir.join(layout::MANIFEST)).unwrap();
        for (name, body) in required_entries() {
            fs::write(dir.join(name), body).unwrap();
        }
        assert!(selected(&root).is_none());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn selection_uses_a_valid_current_slot() {
        let root = temp_root("select-current");
        let key = test_key();
        write_slot(
            &root,
            layout::SLOT_ALICE,
            &key,
            "2026.11.27-1",
            &required_entries(),
        );
        set_current(&root, layout::SLOT_ALICE);
        let selected = selected(&root).expect("alice 有效");
        assert_eq!(selected.name, layout::SLOT_ALICE);
        assert_eq!(selected.version, "2026.11.27-1");
        assert_eq!(layout::read_current(&root), Some(layout::SLOT_ALICE));
        let _ = fs::remove_dir_all(&root);
    }

    /// `current` 缺失时按名字的字典序选：`bob` 优先于 `alice`；补写由写事务负责。
    #[test]
    fn selection_prefers_bob_when_current_is_missing() {
        let root = temp_root("select-bob");
        let key = test_key();
        write_slot(
            &root,
            layout::SLOT_ALICE,
            &key,
            "2026.11.27-1",
            &required_entries(),
        );
        write_slot(
            &root,
            layout::SLOT_BOB,
            &key,
            "2026.11.27-2",
            &required_entries(),
        );
        let picked = selected(&root).expect("两个槽都有效");
        assert_eq!(picked.name, layout::SLOT_BOB);
        // 只读选槽不写盘：没有事务就没有修复。
        assert_eq!(layout::read_current(&root), None);
        // `current` 原本缺失，选槽不动任何槽：另一个槽是唯一的回退材料。
        assert!(layout::slot_dir(&root, layout::SLOT_ALICE).is_dir());

        let tx = open(&root);
        let state = tx.state();
        tx.reconcile(&state).unwrap();
        assert_eq!(layout::read_current(&root), Some(layout::SLOT_BOB));
        let _ = fs::remove_dir_all(&root);
    }

    /// `current` 指向的槽无效：取另一个有效槽，修复留给写事务。
    #[test]
    fn selection_falls_back_to_the_other_slot() {
        let root = temp_root("select-fallback");
        let key = test_key();
        write_slot(
            &root,
            layout::SLOT_ALICE,
            &key,
            "2026.11.27-1",
            &required_entries(),
        );
        fs::create_dir_all(layout::slot_dir(&root, layout::SLOT_BOB)).unwrap();
        fs::write(
            layout::slot_dir(&root, layout::SLOT_BOB).join("HALF"),
            b"half",
        )
        .unwrap();
        set_current(&root, layout::SLOT_BOB);
        let picked = selected(&root).expect("alice 有效");
        assert_eq!(picked.name, layout::SLOT_ALICE);
        assert_eq!(layout::read_current(&root), Some(layout::SLOT_BOB));
        let tx = open(&root);
        let state = tx.state();
        tx.reconcile(&state).unwrap();
        assert_eq!(layout::read_current(&root), Some(layout::SLOT_ALICE));
        // 无效的槽不是「另一个有效槽」，清理不删它。
        assert!(layout::slot_dir(&root, layout::SLOT_BOB).is_dir());
        let _ = fs::remove_dir_all(&root);
    }

    /// 值非法的 `current` 与缺失同义：按字典序选，再修复。
    #[test]
    fn a_garbage_current_selects_by_name_and_is_repaired() {
        let root = temp_root("select-garbage");
        let key = test_key();
        write_slot(
            &root,
            layout::SLOT_ALICE,
            &key,
            "2026.11.27-1",
            &required_entries(),
        );
        write_slot(
            &root,
            layout::SLOT_BOB,
            &key,
            "2026.11.27-2",
            &required_entries(),
        );
        fs::write(layout::current_path(&root), "carol\n").unwrap();
        let picked = selected(&root).expect("bob 有效");
        assert_eq!(picked.name, layout::SLOT_BOB);
        // 值非法的 current 与缺失同义：只读选槽不解释它，也不改写它。
        assert_eq!(layout::read_current(&root), None);
        let tx = open(&root);
        let state = tx.state();
        tx.reconcile(&state).unwrap();
        assert_eq!(layout::read_current(&root), Some(layout::SLOT_BOB));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn no_bootable_slot_when_both_are_invalid() {
        let root = temp_root("select-none");
        assert!(selected(&root).is_none());
        assert!(
            !layout::current_path(&root).exists(),
            "没有可启动版本时不该写 current"
        );
        let _ = fs::remove_dir_all(&root);
    }

    /// 选槽不删任何槽：启动器分不清「上一次提交留下的旧槽」与「这一次刚装好、
    /// 还没确认的候选槽」，按「另一个槽有效就删」去收拾，会把失败的那次安装从盘上抹掉
    /// （真机上就是这么把候选槽删掉、然后永远重试旧版本的）。
    #[test]
    fn selection_never_removes_a_slot() {
        let root = temp_root("select-keeps");
        let key = test_key();
        write_slot(
            &root,
            layout::SLOT_ALICE,
            &key,
            "2026.11.27-1",
            &required_entries(),
        );
        write_slot(
            &root,
            layout::SLOT_BOB,
            &key,
            "2026.11.27-2",
            &required_entries(),
        );
        set_current(&root, layout::SLOT_ALICE);
        let selected = selected(&root).expect("alice 有效");
        assert_eq!(selected.name, layout::SLOT_ALICE);
        assert!(
            layout::slot_dir(&root, layout::SLOT_BOB).is_dir(),
            "选槽不能碰另一个槽"
        );
        let _ = fs::remove_dir_all(&root);
    }

    /// 清理只在确认成功之后发生：删的是已经不该再用的旧槽。
    #[test]
    fn cleanup_drops_the_old_slot_after_a_confirmed_install() {
        let root = temp_root("cleanup-after-confirm");
        let key = test_key();
        write_slot(
            &root,
            layout::SLOT_ALICE,
            &key,
            "2026.11.27-1",
            &required_entries(),
        );
        write_slot(
            &root,
            layout::SLOT_BOB,
            &key,
            "2026.11.27-2",
            &required_entries(),
        );
        set_current(&root, layout::SLOT_BOB);
        open(&root).drop_old_slot(layout::SLOT_BOB);
        assert!(!layout::slot_dir(&root, layout::SLOT_ALICE).exists());
        // 旧槽本来就不在时是无副作用的 no-op。
        open(&root).drop_old_slot(layout::SLOT_BOB);
        assert!(layout::slot_dir(&root, layout::SLOT_BOB).is_dir());
        let _ = fs::remove_dir_all(&root);
    }
    #[test]
    fn a_candidate_install_leaves_the_current_slot_alone() {
        let root = temp_root("install-candidate");
        let src = temp_root("install-candidate-src");
        let key = test_key();
        write_slot(
            &root,
            layout::SLOT_ALICE,
            &key,
            "2026.11.27-1",
            &required_entries(),
        );
        set_current(&root, layout::SLOT_ALICE);
        let pkg = valid_package(&src, "2026.11.27-2", &required_entries());

        let installed = open(&root)
            .install(&pkg, layout::SLOT_BOB, Some("2026.11.27-1"), false)
            .unwrap();

        assert_eq!(installed.name, layout::SLOT_BOB);
        assert_eq!(installed.version, "2026.11.27-2");
        assert!(layout::slot_dir(&root, layout::SLOT_BOB).is_dir());
        assert_eq!(layout::read_current(&root), Some(layout::SLOT_ALICE));
        assert!(layout::slot_dir(&root, layout::SLOT_ALICE)
            .join(platform::client_exe())
            .is_file());
        assert!(!staging(&root).exists(), "提升之后没有暂存目录");
        let _ = fs::remove_dir_all(&root);
        let _ = fs::remove_dir_all(&src);
    }

    /// 客户端提交之后，下一次启动把新槽当作当前槽；旧槽留到确认那一刻才删。
    #[test]
    fn a_committed_candidate_becomes_current_on_the_next_start() {
        let root = temp_root("commit-next-start");
        let src = temp_root("commit-next-start-src");
        let key = test_key();
        write_slot(
            &root,
            layout::SLOT_ALICE,
            &key,
            "2026.11.27-1",
            &required_entries(),
        );
        set_current(&root, layout::SLOT_ALICE);
        let pkg = valid_package(&src, "2026.11.27-2", &required_entries());
        let installed = open(&root)
            .install(&pkg, layout::SLOT_BOB, Some("2026.11.27-1"), false)
            .unwrap();
        // 这是客户端在启动成功时做的唯一一次写：父目录是 bob。
        set_current(&root, installed.name);

        let selected = selected(&root).expect("bob 有效");
        assert_eq!(selected.name, layout::SLOT_BOB);
        assert_eq!(selected.version, "2026.11.27-2");
        assert!(
            layout::slot_dir(&root, layout::SLOT_ALICE).is_dir(),
            "选槽只挑当前槽，删旧槽是确认那一步的事"
        );
        open(&root).drop_old_slot(layout::SLOT_BOB);
        assert!(!layout::slot_dir(&root, layout::SLOT_ALICE).exists());
        let _ = fs::remove_dir_all(&root);
        let _ = fs::remove_dir_all(&src);
    }

    #[test]
    fn a_first_install_goes_to_alice() {
        let root = temp_root("install-first");
        let src = temp_root("install-first-src");
        let installed = open(&root)
            .install(
                &valid_package(&src, "2026.11.27-1", &required_entries()),
                candidate(None),
                None,
                false,
            )
            .unwrap();
        assert_eq!(installed.name, layout::SLOT_ALICE);
        assert!(layout::slot_dir(&root, layout::SLOT_ALICE)
            .join(layout::MANIFEST)
            .is_file());
        assert!(!layout::current_path(&root).exists(), "启动确认之前不提交");
        let _ = fs::remove_dir_all(&root);
        let _ = fs::remove_dir_all(&src);
    }

    #[test]
    fn a_package_that_is_not_newer_is_refused_before_touching_the_candidate() {
        let root = temp_root("install-not-newer");
        let src = temp_root("install-not-newer-src");
        let key = test_key();
        write_slot(
            &root,
            layout::SLOT_ALICE,
            &key,
            "2026.11.27-2",
            &required_entries(),
        );
        let pkg = valid_package(&src, "2026.11.27-1", &required_entries());

        let err = open(&root)
            .install(&pkg, layout::SLOT_BOB, Some("2026.11.27-2"), false)
            .unwrap_err();
        assert!(err.contains("不比"), "错误里要说明为什么拒绝：{err}");
        assert!(!layout::slot_dir(&root, layout::SLOT_BOB).exists());
        assert!(layout::slot_dir(&root, layout::SLOT_ALICE).is_dir());
        let _ = fs::remove_dir_all(&root);
        let _ = fs::remove_dir_all(&src);
    }

    /// 到上限的版本在解包之前就被跳过，候选槽不动。
    #[test]
    fn a_version_that_already_failed_is_skipped_before_unpacking() {
        let root = temp_root("install-exhausted");
        let src = temp_root("install-exhausted-src");
        let key = test_key();
        write_slot(
            &root,
            layout::SLOT_ALICE,
            &key,
            "2026.11.27-1",
            &required_entries(),
        );
        let mut failures = Failures::load(&root);
        failures.record("2026.11.27-2");
        failures.record("2026.11.27-2");
        let pkg = valid_package(&src, "2026.11.27-2", &required_entries());

        let err = open(&root)
            .install(&pkg, layout::SLOT_BOB, Some("2026.11.27-1"), false)
            .unwrap_err();
        assert!(err.contains("失败"), "错误里要说明跳过原因：{err}");
        assert!(!layout::slot_dir(&root, layout::SLOT_BOB).exists());
        let _ = fs::remove_dir_all(&root);
        let _ = fs::remove_dir_all(&src);
    }

    #[test]
    fn a_package_without_a_signature_is_refused_before_touching_the_candidate() {
        let root = temp_root("install-unsigned");
        let src = temp_root("install-unsigned-src");
        let entries = required_entries();
        let manifest = format!(
            r#"{{"version":"2026.11.27-1","slot":"client","platform":"{}","files":{{"{}":"{}","{}":"{}"}}}}"#,
            platform::id(),
            entries[0].0,
            sha256_bytes(entries[0].1),
            entries[1].0,
            sha256_bytes(entries[1].1)
        );
        let pkg = package(&src, &manifest, &entries);

        assert!(
            open(&root)
                .install(&pkg, layout::SLOT_ALICE, None, true)
                .is_err(),
            "缺签名必须拒绝"
        );
        assert!(!layout::slot_dir(&root, layout::SLOT_ALICE).exists());
        let _ = fs::remove_dir_all(&root);
        let _ = fs::remove_dir_all(&src);
    }

    /// 交接给的摘要不符：拒绝发生在清空候选槽之前，用户给的包不删。
    #[test]
    fn a_manual_install_with_a_mismatched_digest_is_refused() {
        let root = temp_root("install-manual-digest");
        let src = temp_root("install-manual-digest-src");
        let pkg = valid_package(&src, "2026.11.27-1", &required_entries());

        let err = run(
            &root,
            &root,
            Source::File(pkg.clone()),
            Some("0".repeat(64)),
            None,
            true,
        )
        .unwrap_err();

        assert!(err.contains("摘要"), "拒绝原因要指向摘要：{err}");
        assert!(!layout::slot_dir(&root, layout::SLOT_ALICE).exists());
        assert!(pkg.is_file(), "用户给的包不能被删");
        let _ = fs::remove_dir_all(&root);
        let _ = fs::remove_dir_all(&src);
    }

    /// 清单是别的平台的：签名完全正确，只有 slot/platform 这一项不合本机。
    #[test]
    fn a_package_for_another_platform_is_refused_before_touching_the_candidate() {
        let root = temp_root("install-other-platform");
        let src = temp_root("install-other-platform-src");
        let key = test_key();
        let entries = required_entries();
        let other = if platform::id() == "linux/amd64" {
            "windows/amd64"
        } else {
            "linux/amd64"
        };
        let manifest = signed_manifest_for(other, &key, "2026.11.27-1", &entries);
        let pkg = package(&src, &manifest, &entries);

        assert!(open(&root)
            .install(&pkg, layout::SLOT_ALICE, None, true)
            .is_err());
        assert!(!layout::slot_dir(&root, layout::SLOT_ALICE).exists());
        let _ = fs::remove_dir_all(&root);
        let _ = fs::remove_dir_all(&src);
    }

    /// 坏包：解包出来与清单不符。丢弃候选槽、不记失败次数。
    #[test]
    fn a_bad_package_is_discarded_without_counting_a_failure() {
        let root = temp_root("install-bad-discard");
        let src = temp_root("install-bad-discard-src");
        let key = test_key();
        write_slot(
            &root,
            layout::SLOT_ALICE,
            &key,
            "2026.11.27-1",
            &required_entries(),
        );
        let pkg = mismatched_package(&src, "2026.11.27-2");
        assert!(open(&root)
            .install(&pkg, layout::SLOT_BOB, Some("2026.11.27-1"), false)
            .is_err());
        assert!(!layout::slot_dir(&root, layout::SLOT_BOB).exists());
        assert_eq!(count_failures(&root, "2026.11.27-2"), 0);
        let _ = fs::remove_dir_all(&root);
        let _ = fs::remove_dir_all(&src);
    }

    /// 解包出来的每一项都要可执行：少了可执行位，拉起就是 EACCES，而清单与文件集合
    /// 全都是"对"的，排查时最容易看错方向。
    #[cfg(unix)]
    #[test]
    fn unpacked_files_are_executable() {
        use std::os::unix::fs::PermissionsExt;
        let root = temp_root("unpack-mode");
        let src = temp_root("unpack-mode-src");
        let pkg = valid_package(&src, "2026.11.27-1", &required_entries());
        open(&root)
            .install(&pkg, layout::SLOT_ALICE, None, true)
            .unwrap();
        let exe = layout::slot_dir(&root, layout::SLOT_ALICE).join(platform::client_exe());
        let mode = fs::metadata(&exe).unwrap().permissions().mode();
        assert_ne!(mode & 0o111, 0, "解包出来的客户端必须可执行");
        let _ = fs::remove_dir_all(&root);
        let _ = fs::remove_dir_all(&src);
    }

    /// 坏包：解包出来与清单不符。丢弃候选槽、删掉待装包、不记失败次数。
    #[cfg(unix)]
    #[test]
    fn a_bad_package_is_discarded_and_the_pending_package_deleted() {
        let root = temp_root("install-bad-package");
        let src = temp_root("install-bad-package-src");
        let key = test_key();
        write_slot(
            &root,
            layout::SLOT_ALICE,
            &key,
            "2026.11.27-1",
            &required_entries(),
        );
        set_current(&root, layout::SLOT_ALICE);
        let pkg = mismatched_package(&src, "2026.11.27-2");
        let pending = root.join(UPDATE_FILE);
        fs::copy(&pkg, &pending).unwrap();

        let tx = open(&root);
        let state = tx.state();
        let err = tx.apply_pending(&state).unwrap_err();
        assert!(!err.is_empty(), "坏包要说明原因");
        assert!(
            !layout::slot_dir(&root, layout::SLOT_BOB).exists(),
            "坏包不能留下半包"
        );
        assert!(!pending.exists(), "消耗它的安装事务要删掉待装包");
        assert_eq!(
            count_failures(&root, "2026.11.27-2"),
            0,
            "候选槽没有有效清单时不按版本计次"
        );
        assert_eq!(layout::read_current(&root), Some(layout::SLOT_ALICE));
        let _ = fs::remove_dir_all(&root);
        let _ = fs::remove_dir_all(&src);
    }

    /// 安装根只读时，普通启动照样能选槽：写权拿不到不等于启动失败。
    #[cfg(unix)]
    #[test]
    fn a_read_only_install_root_still_selects_a_slot() {
        use std::os::unix::fs::PermissionsExt;
        let root = temp_root("readonly-root");
        let data = temp_root("readonly-data");
        let key = test_key();
        write_slot(
            &root,
            layout::SLOT_ALICE,
            &key,
            "2026.11.27-1",
            &required_entries(),
        );
        // bin/current 落在 bin/ 里：只锁安装根本身拦不住写入，要连 bin/ 一起锁。
        for dir in [&root, &root.join(layout::BIN)] {
            fs::set_permissions(dir, fs::Permissions::from_mode(0o555)).unwrap();
        }
        assert!(matches!(
            try_own_with_key(&root, &data, &public_hex(&test_key())),
            Err(OwnError::ReadOnly(_))
        ));
        // 没有锁文件时没有可占的对象：只读启动不需要写权。
        assert!(read_guard(&root).unwrap().is_none());
        let state = State::read(&root, &public_hex(&test_key()));
        let picked = state.selected().expect("alice 有效");
        assert_eq!(picked.name, layout::SLOT_ALICE);
        assert_eq!(layout::read_current(&root), None, "写不进去就保持原样");
        for dir in [&root, &root.join(layout::BIN)] {
            fs::set_permissions(dir, fs::Permissions::from_mode(0o755)).unwrap();
        }
        let _ = fs::remove_dir_all(&root);
        let _ = fs::remove_dir_all(&data);
    }

    /// 写事务要真实锁：安装根不可写就终止写路径，并给出能照做的提示。
    #[cfg(unix)]
    #[test]
    fn a_write_transaction_asks_for_admin_when_the_root_is_read_only() {
        use std::os::unix::fs::PermissionsExt;
        let root = temp_root("readonly-install");
        fs::set_permissions(&root, fs::Permissions::from_mode(0o555)).unwrap();
        let err = own_error(&root);
        assert!(err.contains("管理员"), "提示要能照做：{err}");
        fs::set_permissions(&root, fs::Permissions::from_mode(0o755)).unwrap();
        let _ = fs::remove_dir_all(&root);
    }

    /// 只读占锁与写事务互斥：普通启动进行中，写路径拿不到锁。
    #[test]
    fn a_write_transaction_is_refused_while_a_read_only_launch_holds_the_lock() {
        let root = temp_root("read-guard");
        let key = test_key();
        write_slot(
            &root,
            layout::SLOT_ALICE,
            &key,
            "2026.11.27-1",
            &required_entries(),
        );
        set_current(&root, layout::SLOT_ALICE);
        // 先让锁文件存在，只读句柄才有一个可占的对象。
        drop(open(&root));
        let guard = read_guard(&root).unwrap().expect("锁文件存在");
        let err = own_error(&root);
        assert!(err.contains("正被另一个启动器"), "{err}");
        drop(guard);
        assert!(own(&root, &root).is_ok(), "只读句柄让位后写事务必须能继续");
        let _ = fs::remove_dir_all(&root);
    }

    /// 启动确认失败：候选槽保留、current 不动、按版本记一次失败。
    #[test]
    fn a_boot_failure_keeps_the_candidate_and_counts_by_version() {
        let root = temp_root("boot-failure");
        let src = temp_root("boot-failure-src");
        let key = test_key();
        write_slot(
            &root,
            layout::SLOT_ALICE,
            &key,
            "2026.11.27-1",
            &required_entries(),
        );
        set_current(&root, layout::SLOT_ALICE);
        let owner = open(&root);
        let installed = owner
            .install(
                &valid_package(&src, "2026.11.27-2", &required_entries()),
                layout::SLOT_BOB,
                Some("2026.11.27-1"),
                false,
            )
            .unwrap();

        let failure = owner.candidate_failed(&installed, "没确认".to_string(), Ok(()));

        assert!(matches!(failure, BootFailure::Confirm(_)), "{failure:?}");
        assert!(
            layout::slot_dir(&root, layout::SLOT_BOB).is_dir(),
            "失败路径不删候选槽"
        );
        assert_eq!(layout::read_current(&root), Some(layout::SLOT_ALICE));
        assert_eq!(count_failures(&root, "2026.11.27-2"), 1);
        let _ = fs::remove_dir_all(&root);
        let _ = fs::remove_dir_all(&src);
    }

    /// 停不掉候选槽时不计数：它可能还活着，「起不来」还没被证明；结局必须是
    /// 「停止未确认」，调用方据此不回退。
    #[test]
    fn a_candidate_that_cannot_be_stopped_is_not_counted() {
        let root = temp_root("boot-stop-failed");
        let installed = Selected {
            name: layout::SLOT_BOB,
            version: "2026.11.27-2".to_string(),
        };
        let failure = open(&root).candidate_failed(
            &installed,
            "没确认".to_string(),
            Err("still running".to_string()),
        );
        assert!(matches!(failure, BootFailure::NotStopped(_)), "{failure:?}");
        assert_eq!(count_failures(&root, "2026.11.27-2"), 0);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn wait_current_confirms_when_current_becomes_the_slot() {
        let root = temp_root("wait-current");
        fs::create_dir_all(root.join(layout::BIN)).unwrap();
        let mut polls = 0;
        let outcome = wait_current(
            &root,
            layout::SLOT_BOB,
            Instant::now() + Duration::from_secs(5),
            || {
                polls += 1;
                if polls == 2 {
                    set_current(&root, layout::SLOT_BOB);
                }
                Ok(None)
            },
        );
        assert!(outcome.is_ok());
        assert_eq!(polls, 2);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn wait_current_fails_when_the_client_exits() {
        let root = temp_root("wait-exit");
        let outcome = wait_current(
            &root,
            layout::SLOT_ALICE,
            Instant::now() + Duration::from_secs(5),
            || Ok(Some(3)),
        );
        assert!(outcome.is_err());
        assert!(outcome.unwrap_err().contains('3'));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn wait_current_fails_at_the_deadline() {
        let root = temp_root("wait-deadline");
        let outcome = wait_current(
            &root,
            layout::SLOT_ALICE,
            Instant::now() - Duration::from_secs(1),
            || Ok(None),
        );
        assert!(outcome.is_err());
        let _ = fs::remove_dir_all(&root);
    }

    /// 安装失败不能删用户给的文件：--file 收的是用户自己的包。
    #[test]
    fn a_failed_manual_install_keeps_the_package_the_user_gave() {
        let root = temp_root("keep-package");
        let src = temp_root("keep-package-src");
        let pkg = package(
            &src,
            r#"{"version":"2099.01.01-1","files":{"mesh-client.exe":"00"}}"#,
            &[("mesh-client.exe", b"not the bytes the manifest claims")],
        );

        assert!(
            run(&root, &root, Source::File(pkg.clone()), None, None, true).is_err(),
            "坏包应当安装失败"
        );
        assert!(pkg.is_file(), "用户给的包被删掉了: {}", pkg.display());
        let _ = fs::remove_dir_all(&root);
        let _ = fs::remove_dir_all(&src);
    }

    /// 安装根只有一个写者。
    #[test]
    fn a_second_launcher_cannot_touch_the_install_root() {
        let root = temp_root("ownership");
        let src = temp_root("ownership-src");
        let first = open(&root);
        assert!(
            own(&root, &root).is_err(),
            "安装根已经有一个写者，第二个必须失败"
        );
        let err = run(
            &root,
            &root,
            Source::File(package(
                &src,
                r#"{"version":"2099.01.01-1","files":{}}"#,
                &[],
            )),
            None,
            None,
            true,
        )
        .unwrap_err();
        assert!(err.contains("正被另一个启动器"), "{err}");
        // 写路径在拿到锁之前终止：一个字节都没写。
        assert!(!layout::slot_dir(&root, layout::SLOT_ALICE).exists());
        assert!(!staging(&root).exists());
        drop(first);
        assert!(own(&root, &root).is_ok(), "第一个写者退出后应当能让位");
        let _ = fs::remove_dir_all(&root);
        let _ = fs::remove_dir_all(&src);
    }

    /// 条目数超限的包在动候选槽之前就被拒绝。
    #[test]
    fn a_package_with_too_many_entries_is_refused() {
        let root = temp_root("budget-entries");
        let src = temp_root("budget-entries-src");
        let dest = temp_root("budget-entries-dest");
        let key = test_key();
        // 1025 个条目：多一个就超限。
        let names: Vec<String> = (0..1025).map(|i| format!("f{i}")).collect();
        let entries: Vec<(&str, &[u8])> = names
            .iter()
            .map(|name| (name.as_str(), b"x".as_slice()))
            .collect();
        let manifest = signed_manifest(&key, "2026.11.27-6", &required_entries());
        let pkg = package(&src, &manifest, &entries);

        assert!(
            unpack_package(&pkg, &dest, Budget::package()).is_err(),
            "条目数超限必须拒绝"
        );
        assert!(open(&root)
            .install(&pkg, layout::SLOT_ALICE, None, true)
            .is_err());
        assert!(!layout::slot_dir(&root, layout::SLOT_ALICE).exists());
        assert!(!staging(&root).exists(), "失败之后不留暂存目录");
        let _ = fs::remove_dir_all(&root);
        let _ = fs::remove_dir_all(&src);
        let _ = fs::remove_dir_all(&dest);
    }

    /// F7：清单字节数有上限。
    #[test]
    fn a_package_with_an_oversized_manifest_is_refused() {
        let root = temp_root("budget-manifest");
        let src = temp_root("budget-manifest-src");
        let key = test_key();
        let mut manifest = signed_manifest(&key, "2026.11.27-7", &required_entries());
        manifest.push_str(&" ".repeat(70 * 1024));
        let pkg = package(&src, &manifest, &required_entries());

        assert!(open(&root)
            .install(&pkg, layout::SLOT_ALICE, None, true)
            .is_err());
        assert!(!layout::slot_dir(&root, layout::SLOT_ALICE).exists());
        assert!(!staging(&root).exists(), "失败之后不留暂存目录");
        let _ = fs::remove_dir_all(&root);
        let _ = fs::remove_dir_all(&src);
    }

    /// 声明的解压后总量超限：同一遍解包里直接拒绝。
    #[test]
    fn a_package_that_declares_too_much_is_refused() {
        let src = temp_root("budget-declared-src");
        let dest = temp_root("budget-declared-dest");
        let pkg = valid_package(&src, "2026.11.27-9", &required_entries());
        let budget = Budget {
            unpacked: 8,
            ..Budget::package()
        };
        assert!(
            unpack_package(&pkg, &dest, budget).is_err(),
            "声明的解压后总量超限必须拒绝"
        );
        let _ = fs::remove_dir_all(&src);
        let _ = fs::remove_dir_all(&dest);
    }

    /// 写出字节数同样有上限，不是只看清单上的声明。
    #[test]
    fn unpacking_stops_at_the_byte_budget() {
        let src = temp_root("budget-unpack-src");
        let dest = temp_root("budget-unpack-dest");
        let pkg = valid_package(&src, "2026.11.27-10", &required_entries());
        let budget = Budget {
            unpacked: 8,
            ..Budget::package()
        };
        assert!(
            unpack_package(&pkg, &dest, budget).is_err(),
            "解压输出超限必须失败"
        );
        let _ = fs::remove_dir_all(&src);
        let _ = fs::remove_dir_all(&dest);
    }

    /// 超时的包不再往下读。
    #[test]
    fn an_expired_budget_stops_the_scan() {
        let src = temp_root("budget-deadline-src");
        let dest = temp_root("budget-deadline-dest");
        let pkg = valid_package(&src, "2026.11.27-11", &required_entries());
        let budget = Budget {
            deadline: Instant::now() - Duration::from_secs(1),
            ..Budget::package()
        };
        assert!(
            unpack_package(&pkg, &dest, budget).is_err(),
            "过期的预算必须停下"
        );
        let _ = fs::remove_dir_all(&src);
        let _ = fs::remove_dir_all(&dest);
    }

    /// F7：下载先落 `.part`。超预算时半截文件不留下，正式名也不会出现。
    #[test]
    fn a_download_over_its_budget_leaves_no_part_file() {
        let dir = temp_root("download-budget");
        let tmp = part_path(&dir.join(UPDATE_FILE));
        let mut body = std::io::Cursor::new(vec![0u8; 64]);
        assert!(
            copy_bounded(&mut body, &tmp, 16, Instant::now() + Duration::from_secs(5)).is_err()
        );
        assert!(!tmp.exists(), "超预算的下载留下了半截文件");
        assert!(!dir.join(UPDATE_FILE).exists());
        let _ = fs::remove_dir_all(&dir);
    }

    /// F7：下载超时同样不留下半截文件。
    #[test]
    fn a_download_that_misses_its_deadline_leaves_no_part_file() {
        let dir = temp_root("download-deadline");
        let tmp = part_path(&dir.join(UPDATE_FILE));
        let mut body = std::io::Cursor::new(vec![0u8; 64]);
        let deadline = Instant::now() - Duration::from_secs(1);
        assert!(copy_bounded(&mut body, &tmp, 1024, deadline).is_err());
        assert!(!tmp.exists(), "超时的下载留下了半截文件");
        let _ = fs::remove_dir_all(&dir);
    }

    /// F7：包里的条目名必须是单层普通文件名。路径穿越由这一条判据挡下。
    #[test]
    fn a_package_with_a_traversing_entry_is_refused() {
        let root = temp_root("budget-traversal");
        let src = temp_root("budget-traversal-src");
        let key = test_key();
        let entries = required_entries();
        let path = src.join("pkg.tar.zst");
        {
            let file = File::create(&path).unwrap();
            let encoder = zstd::Encoder::new(file, 3).unwrap();
            let mut builder = tar::Builder::new(encoder);
            append(
                &mut builder,
                "version.json",
                signed_manifest(&key, "2026.11.27-12", &entries).as_bytes(),
            );
            // 子目录条目：tar 允许，但清单的合法域只允许单层普通文件名。
            append(&mut builder, "sub/evil", b"evil");
            let encoder = builder.into_inner().unwrap();
            encoder.finish().unwrap();
        }

        assert!(open(&root)
            .install(&path, layout::SLOT_ALICE, None, true)
            .is_err());
        assert!(!layout::slot_dir(&root, layout::SLOT_ALICE)
            .join("sub")
            .exists());
        assert!(!staging(&root).exists(), "失败之后不留暂存目录");
        let _ = fs::remove_dir_all(&root);
        let _ = fs::remove_dir_all(&src);
    }

    /// 两个槽都无效时，指向其中的 current 会被下一次安装当成自己的候选槽：
    /// 首次安装固定进 alice，那个遗留值就成了「已经提交过」的假证据。
    #[test]
    fn an_unbootable_install_drops_a_stale_current() {
        let root = temp_root("stale-current");
        fs::create_dir_all(root.join(layout::BIN)).unwrap();
        fs::write(layout::current_path(&root), "alice\n").unwrap();

        // 只读选槽不写盘：两个槽都无效就是没有可启动版本。
        assert!(selected(&root).is_none());

        let tx = open(&root);
        let state = tx.state();
        tx.reconcile(&state).unwrap();
        assert!(
            !layout::current_path(&root).exists(),
            "两个槽都无效时不能留下会与候选槽撞名的旧指针"
        );
        let _ = fs::remove_dir_all(&root);
    }

    /// 同一件事的端到端形状：清掉旧指针之后，装进 alice 不再被当成「已确认」，
    /// 安装本身也不写 current。
    #[test]
    fn a_stale_current_does_not_confirm_the_next_install() {
        let root = temp_root("stale-current-install");
        let src = temp_root("stale-current-install-src");
        fs::create_dir_all(root.join(layout::BIN)).unwrap();
        fs::write(layout::current_path(&root), "alice\n").unwrap();

        assert!(selected(&root).is_none());
        let tx = open(&root);
        let state = tx.state();
        tx.reconcile(&state).unwrap();
        let installed = tx
            .install(
                &valid_package(&src, "2026.11.27-5", &required_entries()),
                layout::SLOT_ALICE,
                None,
                true,
            )
            .unwrap();

        assert_eq!(installed.name, layout::SLOT_ALICE);
        assert_eq!(
            layout::read_current(&root),
            None,
            "安装不写 current：提交只发生在客户端启动成功之后"
        );
        let _ = fs::remove_dir_all(&root);
        let _ = fs::remove_dir_all(&src);
    }

    /// 不变量：开始试运行之前 current 不得已经等于本次候选槽。这里直接造出那个
    /// 形状（current 指着一个半包），安装必须在清空候选槽之前拒绝。
    #[test]
    fn an_install_refuses_a_candidate_that_current_already_names() {
        let root = temp_root("candidate-is-current");
        let src = temp_root("candidate-is-current-src");
        fs::create_dir_all(root.join(layout::BIN)).unwrap();
        fs::write(layout::current_path(&root), "alice\n").unwrap();

        let err = open(&root)
            .install(
                &valid_package(&src, "2026.11.27-4", &required_entries()),
                layout::SLOT_ALICE,
                None,
                true,
            )
            .unwrap_err();

        assert!(err.contains("bin/current"), "{err}");
        assert!(
            !layout::slot_dir(&root, layout::SLOT_ALICE).exists(),
            "拒绝要发生在清空候选槽之前"
        );
        let _ = fs::remove_dir_all(&root);
        let _ = fs::remove_dir_all(&src);
    }

    /// 修不好指针就不开始安装：确认判据依赖「拉起之前 current 不等于候选槽」，
    /// 修不了它还把候选槽清空，等于把这次安装交给一个无法归属的确认。
    #[test]
    fn an_install_fails_when_bin_current_cannot_be_repaired() {
        let root = temp_root("repair-fails");
        let src = temp_root("repair-fails-src");
        let key = test_key();
        write_slot(
            &root,
            layout::SLOT_ALICE,
            &key,
            "2026.11.27-1",
            &required_entries(),
        );
        // bin/current 是个目录：读不出来（当作缺失），改写必然失败。
        fs::create_dir_all(layout::current_path(&root)).unwrap();

        // 选槽用测试公钥：指针修不出来要在事务里直接失败，而不是继续装包。
        let tx = open(&root);
        let pkg = valid_package(&src, "2026.11.27-2", &required_entries());
        let err = match tx.advance(Job::Package {
            pkg: &pkg,
            force: true,
        }) {
            Ok(_) => panic!("指针修不出来时不得开始安装"),
            Err(err) => err.reason().to_string(),
        };

        assert!(err.contains("current"), "错误要指向修不出来的指针：{err}");
        assert!(
            layout::current_path(&root).is_dir(),
            "不能把指针写成别的东西"
        );
        assert!(
            layout::slot_dir(&root, layout::SLOT_ALICE)
                .join(platform::client_exe())
                .is_file(),
            "修复失败必须保留有效槽"
        );
        assert!(
            !layout::slot_dir(&root, layout::SLOT_BOB).exists(),
            "修复失败不得开始安装"
        );
        let _ = fs::remove_dir_all(&root);
        let _ = fs::remove_dir_all(&src);
    }

    /// --file 给的包在求摘要之前就按文件大小拒绝：整包求摘要本身就是一次
    /// 不受长度限制的读。
    #[test]
    fn a_package_over_the_byte_budget_is_refused_before_its_digest() {
        let root = temp_root("budget-package-bytes");
        let src = temp_root("budget-package-bytes-src");
        let pkg = src.join("big.tar.zst");
        let file = File::create(&pkg).unwrap();
        file.set_len(PACKAGE_BYTES + 1).unwrap();
        drop(file);

        let err = run(&root, &root, Source::File(pkg.clone()), None, None, false).unwrap_err();

        assert!(err.contains("超过上限"), "拒绝原因要指向大小：{err}");
        assert!(!layout::slot_dir(&root, layout::SLOT_ALICE).exists());
        assert!(pkg.is_file(), "用户给的包不能被删");
        let _ = fs::remove_dir_all(&root);
        let _ = fs::remove_dir_all(&src);
    }

    /// 窗口预算与条目、字节、时限同在一遍扫描里：同一份包，窗口降到 1 KiB 就解不开。
    #[test]
    fn the_decoder_refuses_a_frame_window_over_its_budget() {
        let src = temp_root("window-src");
        let ok = temp_root("window-ok");
        let narrow = temp_root("window-narrow");
        let pkg = valid_package(&src, "2026.11.27-8", &required_entries());

        assert!(unpack_package_with(&pkg, &ok, Budget::package(), UNPACK_WINDOW_LOG).is_ok());
        assert!(
            unpack_package_with(&pkg, &narrow, Budget::package(), 10).is_err(),
            "窗口超过预算的包必须解不开"
        );
        let _ = fs::remove_dir_all(&src);
        let _ = fs::remove_dir_all(&ok);
        let _ = fs::remove_dir_all(&narrow);
    }

    /// 进程创建失败也算这一版失败：否则同一版本会被反复拉起、反复在这里失败。
    ///
    /// 执行前要先通过安装树校验，所以需要一个真正合格的安装根（没有管理员权限的
    /// Windows 上建不出来，跳过）。
    #[test]
    fn a_candidate_that_cannot_be_started_counts_a_failure_and_keeps_current() {
        let Some(root) = trusted_root("boot-create-failed") else {
            return;
        };
        let src = temp_root("boot-create-failed-src");
        let key = test_key();
        write_slot(
            &root,
            layout::SLOT_ALICE,
            &key,
            "2026.11.27-1",
            &required_entries(),
        );
        set_current(&root, layout::SLOT_ALICE);
        let owner = open(&root);
        // 包里的 mesh-client 只是一段文本：拉起必然失败。
        let installed = owner
            .install(
                &valid_package(&src, "2026.11.27-2", &required_entries()),
                layout::SLOT_BOB,
                Some("2026.11.27-1"),
                false,
            )
            .unwrap();

        let failure = match owner.boot_candidate(&installed) {
            Ok(_) => panic!("候选槽起不来时不该返回成功"),
            Err(failure) => failure,
        };

        assert!(matches!(failure, BootFailure::Create(_)), "{failure:?}");
        assert_eq!(count_failures(&root, "2026.11.27-2"), 1);
        assert_eq!(layout::read_current(&root), Some(layout::SLOT_ALICE));
        assert!(layout::slot_dir(&root, layout::SLOT_BOB).is_dir());
        let _ = fs::remove_dir_all(&root);
        let _ = fs::remove_dir_all(&src);
    }

    /// 交接把摘要写成 `<root>/update.tar.zst.sha256`：对得上就装，读完连摘要一起删。
    #[cfg(unix)]
    #[test]
    fn a_pending_package_with_a_matching_digest_is_installed_and_clears_it() {
        let root = temp_root("pending-digest");
        let src = temp_root("pending-digest-src");
        let key = test_key();
        write_slot(
            &root,
            layout::SLOT_ALICE,
            &key,
            "2026.11.27-1",
            &required_entries(),
        );
        set_current(&root, layout::SLOT_ALICE);
        let pending = root.join(UPDATE_FILE);
        fs::copy(
            valid_package(&src, "2026.11.27-2", &required_entries()),
            &pending,
        )
        .unwrap();
        let digest = root.join(layout::UPDATE_DIGEST);
        fs::write(&digest, format!("{}\n", sha256_file(&pending).unwrap())).unwrap();

        let tx = open(&root);
        let state = tx.state();
        let installed = tx.apply_pending(&state).unwrap().expect("摘要相符就该装");

        assert_eq!(installed.name, layout::SLOT_BOB);
        assert_eq!(installed.version, "2026.11.27-2");
        assert!(!pending.exists());
        assert!(!digest.exists(), "摘要与包同生命周期");
        let _ = fs::remove_dir_all(&root);
        let _ = fs::remove_dir_all(&src);
    }

    /// 自动交接缺摘要记录：不接受「只靠包内清单」的安装。包与候选槽都不动。
    #[cfg(unix)]
    #[test]
    fn a_pending_package_without_a_digest_is_discarded() {
        let root = temp_root("pending-no-digest");
        let src = temp_root("pending-no-digest-src");
        let key = test_key();
        write_slot(
            &root,
            layout::SLOT_ALICE,
            &key,
            "2026.11.27-1",
            &required_entries(),
        );
        set_current(&root, layout::SLOT_ALICE);
        let pending = root.join(UPDATE_FILE);
        fs::copy(
            valid_package(&src, "2026.11.27-2", &required_entries()),
            &pending,
        )
        .unwrap();

        let tx = open(&root);
        let state = tx.state();
        let err = tx.apply_pending(&state).unwrap_err();
        assert!(err.contains("摘要"), "没有摘要记录的自动交接装不上：{err}");

        assert!(
            !layout::slot_dir(&root, layout::SLOT_BOB).exists(),
            "拒绝要发生在动候选槽之前"
        );
        assert!(!pending.exists(), "包不能再被下一次安装捡走");
        assert_eq!(layout::read_current(&root), Some(layout::SLOT_ALICE));
        let _ = fs::remove_dir_all(&root);
        let _ = fs::remove_dir_all(&src);
    }

    /// 摘要不符：盘上的字节已经不是客户端验过的那一份，包与摘要一起丢，候选槽不动。
    #[cfg(unix)]
    #[test]
    fn a_pending_package_with_a_mismatched_digest_is_discarded_before_the_candidate() {
        let root = temp_root("pending-digest-mismatch");
        let src = temp_root("pending-digest-mismatch-src");
        let key = test_key();
        write_slot(
            &root,
            layout::SLOT_ALICE,
            &key,
            "2026.11.27-1",
            &required_entries(),
        );
        set_current(&root, layout::SLOT_ALICE);
        let pending = root.join(UPDATE_FILE);
        fs::copy(
            valid_package(&src, "2026.11.27-2", &required_entries()),
            &pending,
        )
        .unwrap();
        // 与包一起走过交接的摘要对不上：包换过，或者摘要不是这一份的。
        let digest = root.join(layout::UPDATE_DIGEST);
        fs::write(&digest, format!("{}\n", "0".repeat(64))).unwrap();

        let tx = open(&root);
        let state = tx.state();
        let err = tx.apply_pending(&state).unwrap_err();
        assert!(err.contains("摘要不符"), "摘要不符的包装不上：{err}");

        assert!(
            !layout::slot_dir(&root, layout::SLOT_BOB).exists(),
            "拒绝要发生在动候选槽之前"
        );
        assert!(!pending.exists(), "包不能被下一次安装捡走");
        assert!(!digest.exists(), "摘要跟着包一起丢");
        assert_eq!(layout::read_current(&root), Some(layout::SLOT_ALICE));
        let _ = fs::remove_dir_all(&root);
        let _ = fs::remove_dir_all(&src);
    }

    /// 客户端起来了却没提交 current：确认失败、候选槽保留、按版本计次。
    /// 用测试二进制本身当客户端：它不认识 --root，起来就退出。
    ///
    /// 拉起之前要通过安装树校验：Windows 上需要一个 `%ProgramFiles%` 下的根，
    /// 没有管理员权限时跳过。
    #[test]
    fn a_candidate_that_exits_without_confirming_is_counted_and_keeps_current() {
        let Some(root) = trusted_root("boot-exit-failed") else {
            return;
        };
        let src = temp_root("boot-exit-failed-src");
        let key = test_key();
        write_slot(
            &root,
            layout::SLOT_ALICE,
            &key,
            "2026.11.27-1",
            &required_entries(),
        );
        set_current(&root, layout::SLOT_ALICE);
        let exits_at_once = fs::read(std::env::current_exe().unwrap()).unwrap();
        let entries: [(&str, &[u8]); 2] = [
            (platform::client_exe(), exits_at_once.as_slice()),
            (platform::core_name(), b"core"),
        ];
        let owner = open(&root);
        let installed = owner
            .install(
                &valid_package(&src, "2026.11.27-3", &entries),
                layout::SLOT_BOB,
                Some("2026.11.27-1"),
                false,
            )
            .unwrap();

        let failure = match owner.boot_candidate(&installed) {
            Ok(_) => panic!("候选槽起不来时不该返回成功"),
            Err(failure) => failure,
        };

        assert!(matches!(failure, BootFailure::Confirm(_)), "{failure:?}");
        assert_eq!(count_failures(&root, "2026.11.27-3"), 1);
        assert_eq!(layout::read_current(&root), Some(layout::SLOT_ALICE));
        assert!(layout::slot_dir(&root, layout::SLOT_BOB).is_dir());
        let _ = fs::remove_dir_all(&root);
        let _ = fs::remove_dir_all(&src);
    }

    /// 预检失败（不比当前新）不修改已有候选槽：解包只发生在暂存目录里。
    #[test]
    fn a_preflight_failure_keeps_an_existing_candidate() {
        let root = temp_root("preflight-keeps-candidate");
        let src = temp_root("preflight-keeps-candidate-src");
        let key = test_key();
        write_slot(
            &root,
            layout::SLOT_ALICE,
            &key,
            "2026.11.27-2",
            &required_entries(),
        );
        write_slot(
            &root,
            layout::SLOT_BOB,
            &key,
            "2026.11.27-1",
            &required_entries(),
        );
        set_current(&root, layout::SLOT_ALICE);
        let bob = layout::slot_dir(&root, layout::SLOT_BOB);
        let manifest_before = fs::read(bob.join(layout::MANIFEST)).unwrap();
        let client_before = fs::read(bob.join(platform::client_exe())).unwrap();

        let pkg = valid_package(&src, "2026.11.27-1", &required_entries());
        let err = open(&root)
            .install(&pkg, layout::SLOT_BOB, Some("2026.11.27-2"), false)
            .unwrap_err();

        assert!(err.contains("不比"), "错误要说明为什么拒绝：{err}");
        assert_eq!(
            fs::read(bob.join(layout::MANIFEST)).unwrap(),
            manifest_before
        );
        assert_eq!(
            fs::read(bob.join(platform::client_exe())).unwrap(),
            client_before
        );
        assert!(!staging(&root).exists(), "失败之后不留暂存目录");
        let _ = fs::remove_dir_all(&root);
        let _ = fs::remove_dir_all(&src);
    }

    /// 条目类型在唯一的一遍扫描里就判：符号链接不能落盘。
    #[test]
    fn a_package_with_a_non_file_entry_is_refused() {
        let root = temp_root("budget-entry-type");
        let src = temp_root("budget-entry-type-src");
        let key = test_key();
        let entries = required_entries();
        let path = src.join("pkg.tar.zst");
        {
            let file = File::create(&path).unwrap();
            let encoder = zstd::Encoder::new(file, 3).unwrap();
            let mut builder = tar::Builder::new(encoder);
            append(
                &mut builder,
                "version.json",
                signed_manifest(&key, "2026.11.27-13", &entries).as_bytes(),
            );
            let mut header = tar::Header::new_gnu();
            header.set_entry_type(tar::EntryType::Symlink);
            header.set_size(0);
            header.set_mode(0o777);
            header.set_link_name("elsewhere").unwrap();
            header.set_cksum();
            builder
                .append_data(&mut header, platform::client_exe(), std::io::empty())
                .unwrap();
            append(&mut builder, platform::core_name(), b"core");
            let encoder = builder.into_inner().unwrap();
            encoder.finish().unwrap();
        }

        let err = open(&root)
            .install(&path, layout::SLOT_ALICE, None, true)
            .unwrap_err();
        assert!(err.contains("不是普通文件"), "{err}");
        assert!(!layout::slot_dir(&root, layout::SLOT_ALICE).exists());
        assert!(!staging(&root).exists(), "失败之后不留暂存目录");
        let _ = fs::remove_dir_all(&root);
        let _ = fs::remove_dir_all(&src);
    }

    /// 待装包在求摘要之前先过字节闸：摘要故意对不上，报的必须是大小。
    #[cfg(unix)]
    #[test]
    fn a_pending_package_over_the_byte_budget_is_refused_before_its_digest() {
        let root = temp_root("pending-too-big");
        let key = test_key();
        write_slot(
            &root,
            layout::SLOT_ALICE,
            &key,
            "2026.11.27-1",
            &required_entries(),
        );
        set_current(&root, layout::SLOT_ALICE);
        let pending = root.join(UPDATE_FILE);
        let file = File::create(&pending).unwrap();
        file.set_len(PACKAGE_BYTES + 1).unwrap();
        drop(file);
        let digest = root.join(layout::UPDATE_DIGEST);
        fs::write(&digest, format!("{}\n", "0".repeat(64))).unwrap();

        let tx = open(&root);
        let state = tx.state();
        let err = tx.apply_pending(&state).unwrap_err();

        assert!(err.contains("超过上限"), "字节闸要在求摘要之前：{err}");
        assert!(!pending.exists(), "超限的待装包不能再留给下一轮");
        assert!(!digest.exists(), "摘要与包同生命周期");
        assert!(!layout::slot_dir(&root, layout::SLOT_BOB).exists());
        assert!(!staging(&root).exists());
        let _ = fs::remove_dir_all(&root);
    }

    /// 普通启动不需要写权：current 修不了只记一行，选槽与拉起照常。
    ///
    /// 拉起之前要通过安装树校验：Windows 上需要一个 `%ProgramFiles%` 下的根，
    /// 没有管理员权限时跳过。
    #[test]
    fn a_failed_repair_does_not_block_a_normal_launch() {
        let Some(root) = trusted_root("launch-repair") else {
            return;
        };
        let key = test_key();
        write_slot(
            &root,
            layout::SLOT_ALICE,
            &key,
            "2026.11.27-1",
            &required_entries(),
        );
        // bin/current 是个目录：读不出来（当作缺失），改写必然失败。
        fs::create_dir_all(layout::current_path(&root)).unwrap();

        let err = match launch_with_key(&root, &root, &public_hex(&test_key())) {
            Ok(_) => panic!("槽里的客户端不是可执行文件，拉起必须失败"),
            Err(err) => err,
        };

        // 错误来自拉起而不是选槽/修复：普通启动没有因为指针修不了而停下。
        assert!(err.contains("启动客户端失败"), "{err}");
        assert!(layout::current_path(&root).is_dir(), "不写坏的指针");
        assert!(layout::slot_dir(&root, layout::SLOT_ALICE)
            .join(platform::client_exe())
            .is_file());
        let _ = fs::remove_dir_all(&root);
    }

    /// 执行前的安装树校验失败：拒绝拉起客户端，不再只记一行日志继续。
    ///
    /// 判据由注入的 `trust` 提供：这里只验证「失败即拒绝」这条行为，不碰真实 DACL。
    #[test]
    fn an_untrusted_install_tree_refuses_to_launch() {
        let root = temp_root("trust-refused");
        let key = test_key();
        write_slot(
            &root,
            layout::SLOT_ALICE,
            &key,
            "2026.11.27-1",
            &required_entries(),
        );
        let err = match start_with(
            &root,
            &root,
            layout::SLOT_ALICE,
            &public_hex(&key),
            |root, slot| {
                Err(std::io::Error::other(format!(
                    "{} 可被普通用户改写（槽 {}）",
                    root.display(),
                    slot.display()
                )))
            },
        ) {
            Ok(_) => panic!("安装树不可信时不得拉起客户端"),
            Err(err) => err,
        };
        assert!(err.contains("执行前校验"), "{err}");
        assert!(err.contains("可被普通用户改写"), "原因要原样带出来：{err}");
        let _ = fs::remove_dir_all(&root);
    }

    /// 安装树校验通过才拉起：用测试二进制本身当客户端，拉起即成功。
    #[test]
    fn a_trusted_install_tree_launches_the_client() {
        let root = temp_root("trust-allowed");
        let key = test_key();
        let client = fs::read(std::env::current_exe().unwrap()).unwrap();
        let entries: [(&str, &[u8]); 2] = [
            (platform::client_exe(), client.as_slice()),
            (platform::core_name(), b"core"),
        ];
        write_slot(&root, layout::SLOT_ALICE, &key, "2026.11.27-1", &entries);
        // 测试把当前测试二进制当作客户端；Unix 上还要补可执行位，否则拉起是 EACCES。
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let exe = layout::slot_dir(&root, layout::SLOT_ALICE).join(platform::client_exe());
            fs::set_permissions(&exe, fs::Permissions::from_mode(0o755)).unwrap();
        }
        let mut launched = start_with(
            &root,
            &root,
            layout::SLOT_ALICE,
            &public_hex(&key),
            |_, _| Ok(()),
        )
        .unwrap_or_else(|err| panic!("安装树合格时应当拉起：{err}"));
        // 等到子进程真的退出再清理：它的当前目录是安装根，在 Windows 上会挡住删除。
        launched.stop().expect("拉起之后要能停掉");
        let _ = fs::remove_dir_all(&root);
    }

    /// 只读普通启动（安装根不可写）仍然要求安装树校验通过：改不动 DACL 不等于
    /// 可以跳过校验。
    #[cfg(unix)]
    #[test]
    fn a_read_only_launch_still_requires_a_trusted_install_tree() {
        use std::os::unix::fs::PermissionsExt;
        let parent = temp_root("readonly-trust-parent");
        let root = parent.join("mesh");
        let key = test_key();
        write_slot(
            &root,
            layout::SLOT_ALICE,
            &key,
            "2026.11.27-1",
            &required_entries(),
        );
        // 安装根不可写 → 只读普通启动；祖先目录组可写 → 收紧也修不好这一条。
        for dir in [&root, &root.join(layout::BIN)] {
            fs::set_permissions(dir, fs::Permissions::from_mode(0o555)).unwrap();
        }
        fs::set_permissions(&parent, fs::Permissions::from_mode(0o775)).unwrap();

        let err = match launch_with_key(&root, &root, &public_hex(&key)) {
            Ok(_) => panic!("安装树不合格时不得拉起"),
            Err(err) => err,
        };
        assert!(err.contains("执行前校验"), "{err}");

        for dir in [&root, &root.join(layout::BIN)] {
            fs::set_permissions(dir, fs::Permissions::from_mode(0o755)).unwrap();
        }
        fs::set_permissions(&parent, fs::Permissions::from_mode(0o755)).unwrap();
        let _ = fs::remove_dir_all(&parent);
    }

    /// 候选试启动同样不能绕过安装树校验：祖先链可写这一条收紧修不好，拒绝拉起。
    #[cfg(unix)]
    #[test]
    fn a_candidate_with_an_untrusted_install_tree_is_not_started() {
        use std::os::unix::fs::PermissionsExt;
        let parent = temp_root("candidate-trust-parent");
        let root = parent.join("mesh");
        let src = temp_root("candidate-trust-src");
        let key = test_key();
        write_slot(
            &root,
            layout::SLOT_ALICE,
            &key,
            "2026.11.27-1",
            &required_entries(),
        );
        set_current(&root, layout::SLOT_ALICE);
        let owner = open(&root);
        let installed = owner
            .install(
                &valid_package(&src, "2026.11.27-2", &required_entries()),
                layout::SLOT_BOB,
                Some("2026.11.27-1"),
                false,
            )
            .unwrap();
        fs::set_permissions(&parent, fs::Permissions::from_mode(0o775)).unwrap();

        let failure = match owner.boot_candidate(&installed) {
            Ok(_) => panic!("安装树不合格时不得拉起候选槽"),
            Err(failure) => failure,
        };
        assert!(matches!(failure, BootFailure::Create(_)), "{failure:?}");
        assert!(
            failure.reason().contains("执行前校验"),
            "拒绝原因要指向执行前校验：{}",
            failure.reason()
        );

        fs::set_permissions(&parent, fs::Permissions::from_mode(0o755)).unwrap();
        let _ = fs::remove_dir_all(&parent);
        let _ = fs::remove_dir_all(&src);
    }

    /// 候选启动失败按进程事实分类：只有「停止未确认」不允许恢复旧槽。
    #[test]
    fn a_candidate_failure_is_classified_by_the_process_fact() {
        fn recoverable(failure: BootFailure) -> bool {
            matches!(RunFailure::from_boot(failure), RunFailure::Recoverable(_))
        }
        assert!(
            recoverable(BootFailure::Create("没创建".to_string())),
            "进程没创建：没有候选实例，可以恢复"
        );
        assert!(
            recoverable(BootFailure::Confirm("没确认".to_string())),
            "确认失败但候选已停止：可以恢复"
        );
        assert!(
            !recoverable(BootFailure::NotStopped("停不下来".to_string())),
            "停止未确认：禁止恢复"
        );
    }

    /// 停止未确认：事务出口直接报错，不做恢复。
    ///
    /// 旧槽里的客户端不是可执行文件：代码若误入恢复，错误会拼上「重新启动当前版本
    /// 也失败」，这条断言就会失败。
    #[cfg(windows)]
    #[test]
    fn a_candidate_that_may_still_run_is_not_recovered() {
        let root = temp_root("no-recover-not-stopped");
        let key = test_key();
        write_slot(
            &root,
            layout::SLOT_ALICE,
            &key,
            "2026.11.27-1",
            &required_entries(),
        );
        set_current(&root, layout::SLOT_ALICE);

        let tx = open(&root);
        let reason = settle(
            &tx,
            RunFailure::NotStopped("无法确认候选已停止".to_string()),
        );

        assert_eq!(
            reason, "无法确认候选已停止",
            "停止未确认时不得进入恢复：{reason}"
        );
        let _ = fs::remove_dir_all(&root);
    }

    /// Windows 上可恢复的失败要把当前槽拉回来：拉得起来就返回原始失败原因。
    ///
    /// 恢复之前旧槽同样要通过安装树校验：需要一个合格的安装根（没有管理员权限时跳过）。
    #[cfg(windows)]
    #[test]
    fn a_recoverable_failure_restores_the_current_slot() {
        let Some(root) = trusted_root("restore-current") else {
            return;
        };
        let key = test_key();
        // 用测试二进制本身当客户端：拉起能成功，启动器拉起来就放手。
        let client = fs::read(std::env::current_exe().unwrap()).unwrap();
        let entries: [(&str, &[u8]); 2] = [
            (platform::client_exe(), client.as_slice()),
            (platform::core_name(), b"core"),
        ];
        write_slot(&root, layout::SLOT_ALICE, &key, "2026.11.27-1", &entries);
        set_current(&root, layout::SLOT_ALICE);

        let tx = open(&root);
        let reason = settle(&tx, RunFailure::Recoverable("安装失败".to_string()));

        assert_eq!(reason, "安装失败", "旧槽拉得起来就返回原始原因");
        assert_eq!(layout::read_current(&root), Some(layout::SLOT_ALICE));
        assert!(layout::slot_dir(&root, layout::SLOT_ALICE).is_dir());
        let _ = fs::remove_dir_all(&root);
    }

    /// 包在安装事务之前就不可用（缺失）：没有候选进程，属于可恢复的失败。
    ///
    /// 只验证分类：不需要真正拉起客户端，任何机器上都能跑。
    #[test]
    fn an_unusable_package_is_a_recoverable_failure() {
        let root = temp_root("unusable-classified");
        let tx = open(&root);
        let failure = run_locked(
            &tx,
            Source::File(root.join("missing.tar.zst")),
            None,
            None,
            false,
        )
        .unwrap_err();
        assert!(
            matches!(failure, RunFailure::Recoverable(_)),
            "包读不出来没有留下候选进程，属于可恢复失败"
        );
        let _ = fs::remove_dir_all(&root);
    }

    /// 同一条可恢复失败在 Windows 上要把旧槽拉回来；拉起之前旧槽也要通过安装树
    /// 校验，所以需要一个合格的安装根（没有管理员权限时跳过）。
    #[cfg(windows)]
    #[test]
    fn an_unusable_package_still_restores_the_current_slot() {
        let Some(root) = trusted_root("restore-early") else {
            return;
        };
        let key = test_key();
        let client = fs::read(std::env::current_exe().unwrap()).unwrap();
        let entries: [(&str, &[u8]); 2] = [
            (platform::client_exe(), client.as_slice()),
            (platform::core_name(), b"core"),
        ];
        write_slot(&root, layout::SLOT_ALICE, &key, "2026.11.27-1", &entries);
        set_current(&root, layout::SLOT_ALICE);

        let tx = open(&root);
        let missing = root.join("missing.tar.zst");
        let failure = run_locked(&tx, Source::File(missing), None, None, false).unwrap_err();
        assert!(
            matches!(failure, RunFailure::Recoverable(_)),
            "包缺失属于可恢复失败"
        );
        let reason = settle(&tx, failure);

        assert!(reason.contains("打开"), "失败原因要原样带出去：{reason}");
        assert!(
            !reason.contains("重新启动当前版本也失败"),
            "旧槽应当被重新拉起：{reason}"
        );
        assert_eq!(
            layout::read_current(&root),
            Some(layout::SLOT_ALICE),
            "旧槽仍然指着它"
        );
        let _ = fs::remove_dir_all(&root);
    }

    /// 选槽之后、执行之前被换掉：执行前的复核要拒绝，而不是把改过的文件拉起来。
    #[test]
    fn a_slot_changed_after_selection_is_refused_before_exec() {
        let root = temp_root("slot-swapped");
        let key = test_key();
        write_slot(
            &root,
            layout::SLOT_ALICE,
            &key,
            "2026.11.27-1",
            &required_entries(),
        );
        assert!(selected(&root).is_some(), "选槽那一刻还是好的");
        fs::write(
            layout::slot_dir(&root, layout::SLOT_ALICE).join(platform::client_exe()),
            b"evil",
        )
        .unwrap();

        // 选槽与执行是两个时刻：启动器在两者之间会按名字把槽再验一遍。
        let err = match start(&root, &root, layout::SLOT_ALICE, &public_hex(&key)) {
            Ok(_) => panic!("换掉的文件不能被执行"),
            Err(err) => err,
        };
        assert!(err.contains("执行前校验"), "{err}");
        let _ = fs::remove_dir_all(&root);
    }

    /// 把任意字节写进 tar 的 name 字段，声明大小可以单独给。
    ///
    /// `tar::Builder::append_data` 会按路径形状改写名字（Windows 上把反斜杠归一成
    /// `/`，长名字另起 GNU 扩展条目），而这里要的正是「包作者能塞进定长头的原始
    /// 字节」：绝对路径、`..`、反斜杠、空段、控制字符与非 UTF-8 都能出现。
    fn raw_package(dir: &Path, archive: &str, name: &[u8], declared: u64, body: &[u8]) -> PathBuf {
        let path = dir.join(archive);
        let file = File::create(&path).unwrap();
        let encoder = zstd::Encoder::new(file, 3).unwrap();
        let mut builder = tar::Builder::new(encoder);
        let mut header = tar::Header::new_gnu();
        let name = &name[..name.len().min(100)];
        header.as_old_mut().name[..name.len()].copy_from_slice(name);
        header.set_entry_type(tar::EntryType::Regular);
        header.set_mode(0o644);
        header.set_size(declared);
        header.set_cksum();
        builder.append(&header, body).unwrap();
        let encoder = builder.into_inner().unwrap();
        encoder.finish().unwrap();
        path
    }

    /// 目录里的单层名字。解包只允许在 dest 下写单层普通文件。
    fn entries_in(dir: &Path) -> Vec<String> {
        fs::read_dir(dir)
            .map(|entries| {
                entries
                    .filter_map(|entry| entry.ok())
                    .map(|entry| entry.file_name().to_string_lossy().into_owned())
                    .collect()
            })
            .unwrap_or_default()
    }

    fn bytes_in(dir: &Path) -> u64 {
        entries_in(dir)
            .iter()
            .map(|name| {
                fs::metadata(dir.join(name))
                    .map(|meta| meta.len())
                    .unwrap_or(0)
            })
            .sum()
    }

    // 包是外部字节：条目名由包作者决定，可以是绝对路径、`..`、反斜杠、空段、
    // 控制字符甚至非 UTF-8。头里的声明大小同样可以是任意 u64。属性测试要求这些
    // 输入只能被拒绝，且解包不在 dest 之外留下任何东西。
    proptest! {
        #![proptest_config(ProptestConfig::with_cases(64))]

        #[test]
        fn arbitrary_entry_names_never_escape_the_staging_dir(
            name in prop_oneof![
                proptest::arbitrary::any::<String>(),
                proptest::collection::vec(proptest::arbitrary::any::<u8>(), 0..=100)
                    .prop_map(|raw| String::from_utf8_lossy(&raw).into_owned()),
                proptest::sample::select(vec![
                    "/etc/passwd".to_string(),
                    "../../sentinel".to_string(),
                    "..\\..\\sentinel".to_string(),
                    "a/../../b".to_string(),
                    "a\\b".to_string(),
                    "".to_string(),
                    ".".to_string(),
                    "..".to_string(),
                    "C:\\Windows\\system32\\evil.dll".to_string(),
                    "a".repeat(300),
                    "version.json".to_string(),
                ]),
            ],
            body in proptest::collection::vec(proptest::arbitrary::any::<u8>(), 0..=64),
        ) {
            let root = temp_root("prop-entry-name");
            let dest = root.join("dest");
            fs::create_dir_all(&dest).unwrap();
            // 放在 dest 之外的哨兵：`../` 一类的名字若被当成路径拼上去就会覆盖它。
            let sentinel = root.join("sentinel");
            fs::write(&sentinel, b"safe").unwrap();
            let pkg = raw_package(&root, "pkg.tar.zst", name.as_bytes(), body.len() as u64, &body);

            let result = unpack_package_with(&pkg, &dest, Budget::package(), UNPACK_WINDOW_LOG);

            prop_assert!(result.is_err(), "没有合法清单的包不该解成功");
            prop_assert_eq!(
                fs::read(&sentinel).unwrap(),
                b"safe".to_vec(),
                "条目名越界覆盖了 dest 之外的文件"
            );
            for entry in entries_in(&dest) {
                prop_assert!(
                    manifest::is_plain_file_name(&entry),
                    "dest 里出现非普通文件名 {:?}",
                    entry
                );
            }
            let _ = fs::remove_dir_all(&root);
        }

        #[test]
        fn arbitrary_declared_sizes_stay_within_the_byte_budget(
            declared in proptest::arbitrary::any::<u64>(),
            body in proptest::collection::vec(proptest::arbitrary::any::<u8>(), 0..=64),
        ) {
            let root = temp_root("prop-declared-size");
            let dest = root.join("dest");
            fs::create_dir_all(&dest).unwrap();
            let limit = 64 << 10;
            // 名字是合法的，所以走到声明字节这一关。
            let pkg = raw_package(&root, "pkg.tar.zst", b"evil.dll", declared, &body);

            let result = unpack_package_with(
                &pkg,
                &dest,
                Budget {
                    unpacked: limit,
                    ..Budget::package()
                },
                UNPACK_WINDOW_LOG,
            );

            prop_assert!(result.is_err(), "没有清单的包不该解成功");
            let written = bytes_in(&dest);
            prop_assert!(
                written <= limit,
                "写出 {written} 字节，超过预算 {limit}"
            );
            let _ = fs::remove_dir_all(&root);
        }
    }

    /// 同名条目出现两次：第二次就拒绝，不让后一个覆盖前一个写下的文件。
    #[test]
    fn a_duplicate_entry_name_is_refused() {
        let root = temp_root("duplicate-name");
        let src = temp_root("duplicate-name-src");
        let dest = root.join("dest");
        fs::create_dir_all(&dest).unwrap();
        let entries = required_entries();
        let key = test_key();
        let path = src.join("pkg.tar.zst");
        {
            let file = File::create(&path).unwrap();
            let encoder = zstd::Encoder::new(file, 3).unwrap();
            let mut builder = tar::Builder::new(encoder);
            append(
                &mut builder,
                "version.json",
                signed_manifest(&key, "2026.11.27-24", &entries).as_bytes(),
            );
            append(&mut builder, "dup.dll", b"first");
            append(&mut builder, "dup.dll", b"second");
            let encoder = builder.into_inner().unwrap();
            encoder.finish().unwrap();
        }

        let err =
            unpack_package_with(&path, &dest, Budget::package(), UNPACK_WINDOW_LOG).unwrap_err();

        assert!(err.contains("出现两次"), "{err}");
        let _ = fs::remove_dir_all(&root);
        let _ = fs::remove_dir_all(&src);
    }

    /// 超长条目名：tar 用 GNU LongLink 扩展条目带原名，落盘判据仍是单层普通
    /// 文件名（上限 128 字节）。
    #[test]
    fn a_package_with_an_overlong_entry_name_is_refused() {
        let root = temp_root("overlong-name");
        let src = temp_root("overlong-name-src");
        let dest = root.join("dest");
        fs::create_dir_all(&dest).unwrap();
        let key = test_key();
        let entries = required_entries();
        let path = src.join("pkg.tar.zst");
        {
            let file = File::create(&path).unwrap();
            let encoder = zstd::Encoder::new(file, 3).unwrap();
            let mut builder = tar::Builder::new(encoder);
            append(
                &mut builder,
                "version.json",
                signed_manifest(&key, "2026.11.27-25", &entries).as_bytes(),
            );
            append(&mut builder, &"a".repeat(300), b"long");
            let encoder = builder.into_inner().unwrap();
            encoder.finish().unwrap();
        }

        let err =
            unpack_package_with(&path, &dest, Budget::package(), UNPACK_WINDOW_LOG).unwrap_err();

        assert!(err.contains("不是普通文件名"), "{err}");
        let _ = fs::remove_dir_all(&root);
        let _ = fs::remove_dir_all(&src);
    }
}
