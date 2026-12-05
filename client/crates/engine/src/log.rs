//! 客户端唯一的行式日志：core 的输出与客户端事件写进同一个文件，面板读进程内存里的最近一段。
//!
//! 对应 Go 的 `internal/logbook`。三条与审计相关的约束：
//!
//! - **高低水位裁剪（4MB / 2MB，只保留完整行）**：日志是无限增长的，而面板只读尾部
//!   200 行；裁剪必须按字节且不能切在半行上。Windows 上目标文件还开着就替换不了，
//!   所以顺序是 close → rename → reopen。
//! - **相邻重复行合并**：内核在打洞重试的窗口里会连着刷同一条 WARN，一屏几十行全是它。
//!   合并不丢信息：时间取最后一次，次数记在 [`Line::count`]。
//! - **面板不读文件**：日志页每隔几秒轮询一次，去读盘会把它变成磁盘 IO，而面板要的只是
//!   最近几百行。写入时顺手放一份进进程内的环形队列（[`RING_LINES`] 行），面板从它取；
//!   文件是排障与审计的持久落点，队列随进程重启清空。队列容量就是面板的读取窗口：
//!   `logs` 最多读 [`TAIL_LINES`] 行，再多的行没有任何生产读取路径能看到。

use crate::clock;
use serde::Serialize;
use std::collections::VecDeque;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

/// 超过这个大小就把文件收缩到 [`LOW_WATERMARK`]。
const HIGH_WATERMARK: u64 = 4 << 20;
/// 收缩之后保留的尾部字节数。
const LOW_WATERMARK: u64 = HIGH_WATERMARK / 2;
/// 面板一次要的行数（Go 的 `logTailLines`），也是内存队列的容量。
const TAIL_LINES: usize = 200;
/// 进程内环形队列的容量：与生产读取窗口一致，不额外保留读不到的行。
const RING_LINES: usize = TAIL_LINES;

/// 一行日志。`count` 只在合并相邻重复行之后有意义（0 表示没有合并过）。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Line {
    pub time: String,
    pub source: String,
    pub text: String,
    #[serde(skip_serializing_if = "is_zero")]
    pub count: u32,
}

fn is_zero(value: &u32) -> bool {
    *value == 0
}

/// 追加式日志文件，可并发写入（core 的两个输出泵 + 引擎线程）。
///
/// 同一把锁保护「文件追加 + 裁剪 + 内存队列」。写入顺序是先内存后磁盘：磁盘写失败
/// （或日志文件从一开始就打不开）时这一行仍在内存队列里，面板照样能看到；能看到的
/// 行因此可能比文件里多，但不会比文件里少。
pub struct Log {
    path: PathBuf,
    inner: Mutex<Inner>,
}

struct Inner {
    file: Option<File>,
    size: u64,
    /// 最近的 [`RING_LINES`] 行，旧到新。
    ring: VecDeque<Line>,
}

impl Inner {
    /// 放进环形队列；满了丢最旧的一行。
    fn push(&mut self, line: Line) {
        if self.ring.len() == RING_LINES {
            self.ring.pop_front();
        }
        self.ring.push_back(line);
    }
}

impl Log {
    /// 打开（或创建）日志文件，所在目录不存在时一并创建。
    pub fn open(path: &Path) -> io::Result<Log> {
        if let Some(dir) = path.parent() {
            fs::create_dir_all(dir)?;
        }
        let log = Log::new(path);
        log.reopen(&mut log.lock())?;
        Ok(log)
    }

    /// 日志文件打不开时用的句柄：写盘丢弃，内存队列照常保留（面板因此仍能看日志），
    /// 引擎照常跑（Go 的 logErr 也是这样）。
    pub fn unavailable(path: &Path) -> Log {
        Log::new(path)
    }

    fn new(path: &Path) -> Log {
        Log {
            path: path.to_path_buf(),
            inner: Mutex::new(Inner {
                file: None,
                size: 0,
                ring: VecDeque::new(),
            }),
        }
    }

    /// 追加一行。`source` 标记来源（`app` / `core`）。
    pub fn add(&self, source: &str, message: &str) {
        // 一条日志必须占一行：core 的多行错误展开成单行，换行替换成空格。
        let message = message.replace('\n', " ");
        // 密钥类字段在这里统一打码：app 与 core 的行、写盘与面板读出来的都是同一份。
        let message = crate::redact::line(&message);
        let time = clock::hms();
        let mut inner = self.lock();
        // 先落内存再落盘：文件写失败时面板仍能看到这一行，引擎也不受影响。
        inner.push(Line {
            time: time.clone(),
            source: source.to_string(),
            text: message.clone(),
            count: 0,
        });
        if inner.size >= HIGH_WATERMARK {
            self.rotate(&mut inner);
        }
        let Some(file) = inner.file.as_mut() else {
            return;
        };
        let record = format!("{time} [{source}] {message}\n");
        if file.write_all(record.as_bytes()).is_ok() {
            inner.size += record.len() as u64;
        }
    }

    /// 面板日志：最近 `n` 行（`n` 越界时用默认 200），相邻重复行已合并。
    pub fn logs(&self, n: usize) -> Vec<Line> {
        let n = if n == 0 || n > TAIL_LINES {
            TAIL_LINES
        } else {
            n
        };
        collapse(self.tail(n))
    }

    /// 队列里最近 `n` 行的副本，旧到新。
    fn tail(&self, n: usize) -> Vec<Line> {
        let inner = self.lock();
        let skip = inner.ring.len().saturating_sub(n);
        inner.ring.iter().skip(skip).cloned().collect()
    }

    /// 关闭文件句柄。进程退出前调用；它不影响内存队列。
    pub fn close(&self) {
        let mut inner = self.lock();
        inner.file = None;
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Inner> {
        self.inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn reopen(&self, inner: &mut Inner) -> io::Result<()> {
        let file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.path)?;
        inner.size = file.metadata().map(|meta| meta.len()).unwrap_or(0);
        inner.file = Some(file);
        Ok(())
    }

    /// 把文件裁剪到最近的低水位长度，只保留完整行。
    ///
    /// 先写临时文件再替换：裁剪与写回之间被强制结束时，原日志仍然是完整的。
    fn rotate(&self, inner: &mut Inner) {
        let (window, has_sentinel) = match read_tail(&self.path, LOW_WATERMARK) {
            Ok(found) => found,
            Err(_) => return,
        };
        let (offset, count) = complete_records(&window, has_sentinel);
        if count == 0 {
            return;
        }
        let temp = self.path.with_extension("log.rotating");
        if fs::write(&temp, &window[offset..offset + count]).is_err() {
            let _ = fs::remove_file(&temp);
            return;
        }
        // Windows 上目标文件还开着就替换不了，先让出写句柄。
        inner.file = None;
        if fs::rename(&temp, &self.path).is_err() {
            let _ = fs::remove_file(&temp);
        }
        // 无论替换是否成功都要重新打开：失败时继续往原文件追加，不丢日志。
        let _ = self.reopen(inner);
    }
}

/// 读文件末尾约 `n` 字节；`has_sentinel` 表示窗口前面还有内容。
fn read_tail(path: &Path, n: u64) -> io::Result<(Vec<u8>, bool)> {
    let mut file = File::open(path)?;
    let size = file.metadata()?.len();
    let start = size.saturating_sub(n);
    let has_sentinel = start > 0;
    // 多读一个字节当哨兵：用它判断窗口是不是正好落在行首。
    let read_from = if has_sentinel { start - 1 } else { 0 };
    file.seek(SeekFrom::Start(read_from))?;
    let mut window = Vec::with_capacity((size - read_from) as usize);
    file.read_to_end(&mut window)?;
    Ok((window, has_sentinel))
}

/// 在窗口里找出整行区间；窗口首尾各可能截断一行，都丢掉。
fn complete_records(window: &[u8], has_sentinel: bool) -> (usize, usize) {
    let mut offset = 0usize;
    if has_sentinel {
        if window.is_empty() {
            return (0, 0);
        }
        if window[0] == b'\n' {
            // 哨兵是换行：窗口首字节就是新一行的开头。
            offset = 1;
        } else {
            match window[1..].iter().position(|byte| *byte == b'\n') {
                Some(first) => offset = first + 2,
                None => return (0, 0),
            }
        }
    }
    let last = match window.iter().rposition(|byte| *byte == b'\n') {
        Some(last) => last,
        None => return (0, 0),
    };
    if last < offset {
        return (0, 0);
    }
    (offset, last + 1 - offset)
}

/// 合并相邻的同一句话：时间取最后一次，出现次数记在 `count` 上。
fn collapse(lines: Vec<Line>) -> Vec<Line> {
    let mut out: Vec<Line> = Vec::with_capacity(lines.len());
    for line in lines {
        match out.last_mut() {
            Some(last) if last.source == line.source && last.text == line.text => {
                last.count += 1;
                last.time = line.time;
            }
            _ => {
                out.push(Line { count: 1, ..line });
            }
        }
    }
    out
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    pub(crate) fn temp_dir(tag: &str) -> PathBuf {
        static N: AtomicU64 = AtomicU64::new(0);
        let dir = std::env::temp_dir().join(format!(
            "mesh-engine-{tag}-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn add_and_panel_lines_round_trip() {
        let dir = temp_dir("log");
        let path = dir.join("client.log");
        let log = Log::open(&path).unwrap();
        log.add("app", "客户端启动");
        log.add("core", "multi\nline message");
        let lines = log.logs(10);
        assert_eq!(lines.len(), 2, "lines = {lines:?}");
        assert_eq!(lines[0].source, "app");
        assert_eq!(lines[0].text, "客户端启动");
        // 多行消息折成一行：一条日志必须占一行。
        assert_eq!(lines[1].text, "multi line message");
        assert_eq!(lines[0].time.len(), 8);
        log.close();
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn adjacent_repeats_are_collapsed() {
        let dir = temp_dir("collapse");
        let path = dir.join("client.log");
        let log = Log::open(&path).unwrap();
        for _ in 0..3 {
            log.add("core", "peer rpc transport read aborted");
        }
        log.add("app", "换个话题");
        log.add("core", "peer rpc transport read aborted");
        let lines = log.logs(10);
        assert_eq!(lines.len(), 3, "lines = {lines:?}");
        assert_eq!(lines[0].count, 3);
        assert_eq!(lines[1].count, 1);
        assert_eq!(lines[2].count, 1);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn rotation_keeps_complete_lines_only() {
        let dir = temp_dir("rotate");
        let path = dir.join("client.log");
        // 直接写一个超过高水位的文件：每行 64 字节，足够让裁剪动起来。
        let mut bulk = String::new();
        for index in 0..200_000 {
            bulk.push_str(&format!("12:00:00 [app] line {index:06}\n"));
        }
        fs::write(&path, &bulk).unwrap();
        assert!(fs::metadata(&path).unwrap().len() > HIGH_WATERMARK);
        let log = Log::open(&path).unwrap();
        log.add("app", "after rotate");
        let size = fs::metadata(&path).unwrap().len();
        // 裁剪保留的是“最近 2MB 的完整行”，再加上刚写的那一行，所以允许一点点超出。
        assert!(
            size <= LOW_WATERMARK + 4096,
            "裁剪后大小 = {size}，应回到低水位附近"
        );
        assert_eq!(log.logs(3).last().unwrap().text, "after rotate");
        // 首行必须是完整的一行（形如 "12:00:00 [app] line ..."）。
        let file = fs::read_to_string(&path).unwrap();
        let first = file.lines().next().unwrap();
        assert!(
            first.starts_with("12:00:00 [app] line "),
            "first = {first:?}"
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_file_that_cannot_be_opened_still_serves_the_ring() {
        let dir = temp_dir("missing");
        let log = Log::unavailable(&dir.join("nope.log"));
        assert!(log.logs(10).is_empty());
        // 写盘不可用不挡内存队列：面板照样能看到这几行。
        log.add("app", "只进内存");
        assert_eq!(log.logs(10)[0].text, "只进内存");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_ring_keeps_only_the_newest_lines() {
        let log = Log::unavailable(Path::new("unused.log"));
        let total = RING_LINES + 50;
        for index in 0..total {
            log.add("app", &format!("line {index:04}"));
        }
        assert_eq!(log.lock().ring.len(), RING_LINES);
        let lines = log.logs(TAIL_LINES);
        // 面板一次最多 200 行：给多了也只截到 200。
        assert_eq!(lines.len(), TAIL_LINES);
        assert_eq!(lines.last().unwrap().text, format!("line {:04}", total - 1));
        assert_eq!(
            lines.first().unwrap().text,
            format!("line {:04}", total - TAIL_LINES)
        );
        assert_eq!(log.logs(1000).len(), TAIL_LINES, "n 越界时用默认 200");
    }
}
