# Rust 客户端审查修复回应

对应审查：[REVIEW.md](REVIEW.md)（基线 `4394705`，2026-11-30T19:56:08+08:00）。
回应时间：2026-11-30T20:25:00+08:00。

## 逐项处置

| 编号 | 结论 | 位置 |
| --- | --- | --- |
| F1 | 已修 | `control.rs`、`run.rs`、`settings.rs` |
| F2 | 已修 | `update.rs` |
| F3 | 部分修 | `install.rs`、`update.rs`、`docs/contract/updates.md` |
| F4 | 已修 | `update.rs` |
| F5 | 已修 | `install.rs` |
| F6 | 不修 | `install.rs` |
| F7 | 已修 | `layout.rs`、`launcher/main.rs`、`update.rs` |
| F8 | 部分修 | `artifact.rs`、`install.rs` |
| F9 | 已修 | `update.rs`、`run.rs` |

## F1 重置身份未作废在途请求

已修。新增 `Control::unbound`：代次加一、丢掉连接、清空档位与上次成功，`due = None`。`reload_identity` 的两条失效分支（读盘失败、读到「没有身份」）都走它，因此「删除本地配置」不必再写一条单独的失效路径——清完文件走同一次重读，在途那一代结果回来时代次已经对不上，`on_heartbeat` 入口即丢。`rebind` 同时清掉旧连接，换绑之后不会再拿旧地址去下载。

首次配置时磁盘上只剩的 `config.toml` 与 `credential.json` 现在按换代处理：`generation_changed(None)` 为真，先作废旧一代再写新身份。原先那条「人工残留交给删除配置处理」的推论不成立——没有 `client.json` 的机器上本来就没人会去删它。

验收：`unbinding_voids_in_flight_requests`、`a_heartbeat_from_before_the_reset_cannot_restore_the_identity`、`a_first_save_drops_state_left_by_an_earlier_identity`。

## F2 提交字节未绑定已验摘要

已修。`commit_launcher` 拿到安装锁之后、替换之前，按声明里的摘要重新核对暂存件；替换之后（可能跨卷复制）再核对目标文件。任一次不匹配都把工件判成内容失败、不再声称知道盘上那份是哪一版（`installed_sum` 清空、`installed_version` 置空），旧启动器原样保留。摘要读取走 `artifact` 的有界入口，不会因为暂存件被换成超大文件而变成一次没有上限的读。

验收：`a_staged_launcher_changed_before_commit_is_refused`。

## F3 安装树不受信仍执行

部分修。执行前的那道检查现在有实质内容：`start` 按名字把这一槽的清单与文件集合重新验一遍（清单签名 + 逐文件摘要），失败即拒绝执行，错误为 `launcher.error.slot_untrusted`。选槽与 exec 之间的窗口因此只剩一次 exec 的距离，而且被拒的是字节，不是权限。

未闭合的是 DACL 一侧：启动器是普通权限，改不动安装根，首次安装的目录由安装包以别的权限创建；在这里硬拦会陷入「启动器拒绝 → 客户端不启动 → 没人收紧」。这一条需要平台决策与真实安装验收（Windows 所有权、DACL、UAC 下的三种安装路径），本轮不凭静态推理改它的语义。

## F4 无效声明之后旧声明仍能推进

已修。客户端包的声明判定改成三态：`Accept` / `Ignore`（本机策略：不比当前新、这一版失败次数用完）/ `Reject`（声明本身不成立：版本号非法、地址非绝对、摘要缺失、签名不过）。`Reject` 与「服务端不再提供」走同一条撤回：声明、授权与引擎持有的工件一起作废。启动器的声明同样处理——签名不过时撤回旧声明与旧授权，而不是留着上一次的授权继续提交。

`Ignore` 保持不动是刻意的：那是我方策略拒绝，不是服务端的当前发布不成立，撤回它会让「手动重试绕过失败计数」这条路径失效。

验收：`a_rejected_declaration_withdraws_the_previous_one`、`an_older_declaration_keeps_the_current_one`。

## F5 Windows 早期失败不恢复

已修。`run` 拆成两段：`run_locked` 只交出失败原因，`run` 统一经 `recover` 收口。包缺失、超预算、摘要读不出、下载失败这些「安装事务之前」的出口因此与安装、启动确认失败走同一条恢复：确认没有别的实例在跑、且还有可信旧槽时把旧版本拉起来；首次安装没有旧槽、候选进程还没停下来，都拒绝恢复。

验收：`an_unusable_package_still_restores_the_current_slot`（Windows）。

## F6 安装锁与实例运行权交接

不修。把「普通启动」做成「等子进程取得 `instance.lock` 再放手」需要先定义等待的上界与失败语义：Windows 上走 UAC 的那一支，父进程拿到的是提权后的句柄，客户端可能在用户点确认之后很久才启动；等待超时既不能当作「没起来」（它会继续起），也不能当作成功。只读安装根那一支还分不清「客户端慢」与「根本没起」。这条协议要在真实桌面、多账户与 UAC 下验收，本轮不凭静态推理定它的超时与回退。

## F7 启动器版本与摘要来源不同

已修。`launcher.json` 记 `{version, sha256}`，两个字段由启动器同时写；客户端读记录时只在记录里的摘要等于盘上那份的摘要时才采信版本号，否则按「没有记录」放行一次。替换成功、替换失败与跨卷复制之后的事实更新都在同一处收口。

契约与模块说明同步：`docs/contract/updates.md`「启动器」与 `client/MODULES.md`。

## F8 资源上限未覆盖本地读取

部分修。`artifact` 层加了统一的摘要读取上限（先按元数据拒绝，读的过程中再按实际字节兜一次，非普通文件直接拒绝），`matches`、固定包复用比较、启动器暂存件复用比较、已安装槽验证全部经过它；槽验证另外累计总字节，超过预算即拒绝。

未做时间预算：现有入口的读取量与文件数都已有上界，再加一个时钟判据只会让「慢盘上的一次验证」随机失败，没有对应的真实故障。跨卷复制仍发生在引擎线程里（启动器只有几 MB，一次复制在毫秒级），把它挪到后台会引入「提交与授权状态不同步」的新问题。

## F9 只装启动器却回答没有可装的

已修。`apply_pending_launcher` 返回这一次是否真的换了启动器；`Cmd::ApplyUpdate` 记下这个结论，第二步再报「没有可装的」时以第一步的实际结果为准。

验收：`applying_only_a_launcher_update_reports_success`。

## 构建与测试

| 项目 | 结果 |
| --- | --- |
| `cargo fmt --all --check` | 通过 |
| `cargo clippy --workspace --all-targets -- -D warnings` | 通过，无告警 |
| `cargo test --workspace --offline --no-fail-fast` | 通过，0 失败 |
| `mesh-engine` | 155 项 |
| `mesh-launcher` | 59 项 |
| `mesh-install` | 48 项 |
| 其余 crate | 通过（计数见各包输出） |

新增用例 8 条，覆盖重置竞态、首次保存清残留、声明撤回与保留、启动器提交前复核、提交后失败恢复、执行前复核、仅启动器更新的回答、启动器记录的摘要绑定。

## 未自动验证

- 真实 Windows 安装树的 ACL/UAC 路径（F3 未闭合部分），以及跨卷替换在真实盘符上的行为。
- 真实网络下的更新、Linux systemd 交接与长时间运行。
- F6 的多实例、多数据根并发场景。