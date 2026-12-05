use crate::install;
use crate::launch;
use crate::log;
use mesh_install::layout;
use mesh_text::id;
use std::path::Path;

/// run 是 Linux 的常驻启动器：拉起客户端、等启动确认、守着它；客户端要更新时
/// 由它来装。
///
/// 与 Windows 的差别只有进程怎么托管：Windows 的启动器把客户端拉起来、确认启动后
/// 就退出，客户端从此独立；Linux 的启动器必须一直活着，因为它是 systemd 的
/// ExecStart，它一退 systemd 就认为服务结束。
///
/// 写安装根的动作（消费待装包、修复 current、拉起候选并确认）都在 [`install::Tx`]
/// 之内；没有待装包时不取写权，只读取只读锁——普通启动不要求安装根可写。
/// 等客户端的那整段时间放锁——客户端提交更新包与替换启动器时也要拿同一把锁，
/// 常驻启动器若一直握着，Linux 上的自动更新就永远提交不了。冲突不靠这把锁预防：
/// 客户端在跑时手工 `mesh --file` 会被 `client_running` 判据拒掉（除非带
/// `--wait-for`）。
pub fn run(root: &Path, data: &Path) -> Result<i32, String> {
    loop {
        match round(root, data)? {
            Round::Running { mut client } => match client.wait()? {
                // 客户端正常退出并留下了「请安装」信号：回到循环开头装它。
                0 if data.join(layout::UPDATE_FILE).is_file() => {
                    log::line(mesh_text::get(id::LAUNCHER_TEXT_CLIENT_LEFT_UPDATE));
                }
                code => return Ok(code),
            },
            // 新版本没确认启动：current 没动，回到循环开头按选槽判据起当前槽。
            Round::Retry => {}
        }
    }
}

/// 一轮的结局：要么客户端已经起来并确认（交给调用方守着），要么这一轮该重来。
enum Round {
    Running { client: launch::Client },
    Retry,
}

fn round(root: &Path, data: &Path) -> Result<Round, String> {
    // 没有「请安装」信号：普通启动不需要写权，只读安装根也能起来。
    if !data.join(layout::UPDATE_FILE).is_file() {
        return install::launch(root, data).map(|client| Round::Running { client });
    }
    // 待装包是唯一的安装信号：文件名固定；包旁边的摘要由 install 对着包现算比对。
    // 整轮在写事务之内：选槽、修复 current、装包、拉起并确认。
    let tx = install::own(root, data)?;
    match tx.advance(install::Job::Pending) {
        Ok(install::Outcome::Running(client)) => Ok(Round::Running { client }),
        // 新版本没确认启动、候选已确认停止：current 没动，回到循环开头按选槽判据
        // 起当前槽。当前槽也起不来时，下一轮的 launch 会把失败交出去。
        Ok(install::Outcome::Failed { failure }) => {
            log::line(failure.reason());
            Ok(Round::Retry)
        }
        // 候选进程停不下来：它可能还占着 instance.lock。回到选槽只会把当前槽再
        // 拉起来，与它抢同一份 config/ 与同一个 TUN。这里结束这一轮并报出失败。
        Ok(install::Outcome::NotStopped(failure)) => Err(failure.reason().to_string()),
        Err(err) => Err(err.reason().to_string()),
    }
}
