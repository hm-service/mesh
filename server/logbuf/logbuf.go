// Package logbuf 在内存里保留最近若干行日志，供管理面板读取。
//
// 它接在 slog 的输出后面：Write 只收集字节流，见到换行才切出一行入队，
// 因此不依赖「一次 Write 恰好一条记录」这个实现细节。stdout 仍是日志的
// 唯一落点，这里只是进程内的一小段副本，重启即清空。
package logbuf

import (
	"bytes"
	"sync"
)

// maxPending 是「还没见到换行」的尾部上限：上游若一直不换行（或写了一条
// 超长记录），丢掉这一截、等下一个换行重新对齐，避免缓冲无界增长。
const maxPending = 64 << 10

// Buffer 是固定容量的行缓冲：写满之后覆盖最旧的一行。
type Buffer struct {
	mu      sync.Mutex
	lines   [][]byte // 环形数组，长度即容量
	start   int      // 最旧一行的下标
	count   int      // 已存行数
	pending []byte   // 还没凑出一行的字节
}

// New 建一个最多保留 limit 行的缓冲；limit 非正时按 1024 行算。
func New(limit int) *Buffer {
	if limit <= 0 {
		limit = 1024
	}
	return &Buffer{lines: make([][]byte, limit)}
}

// Write 把 p 收进缓冲：以换行结尾的完整行入队，剩下的留在 pending。
// 返回 len(p)：它不会失败，写 stdout 的那一路也不该被它拖垮。
func (b *Buffer) Write(p []byte) (int, error) {
	b.mu.Lock()
	defer b.mu.Unlock()

	b.pending = append(b.pending, p...)
	for {
		i := bytes.IndexByte(b.pending, '\n')
		if i < 0 {
			break
		}
		b.push(b.pending[:i])
		b.pending = b.pending[i+1:]
	}
	if len(b.pending) > maxPending {
		b.pending = b.pending[:0]
	}
	return len(p), nil
}

// Tail 返回最近 n 行，按从旧到新排列；不足 n 行时返回现有的全部。
func (b *Buffer) Tail(n int) []string {
	b.mu.Lock()
	defer b.mu.Unlock()

	if n <= 0 || b.count == 0 {
		return []string{}
	}
	if n > b.count {
		n = b.count
	}
	out := make([]string, n)
	first := b.count - n
	for k := range out {
		out[k] = string(b.lines[(b.start+first+k)%len(b.lines)])
	}
	return out
}

// push 追加一行；满员时覆盖最旧的一行。空行不入队。
func (b *Buffer) push(line []byte) {
	if len(line) == 0 {
		return
	}
	slot := (b.start + b.count) % len(b.lines)
	// 复用槽位的底层数组；这里必须拷贝，调用方随后会继续复用 pending。
	b.lines[slot] = append(b.lines[slot][:0], line...)
	if b.count < len(b.lines) {
		b.count++
	} else {
		b.start = (b.start + 1) % len(b.lines)
	}
}
