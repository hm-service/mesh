package logbuf

import (
	"strings"
	"testing"
)

// write 把 s 写进缓冲并返回缓冲区自身，方便串起来读。
func write(t *testing.T, b *Buffer, s string) {
	t.Helper()
	if _, err := b.Write([]byte(s)); err != nil {
		t.Fatalf("write: %v", err)
	}
}

func TestWriteSplitsRecordsOnNewlines(t *testing.T) {
	b := New(16)
	write(t, b, "one\ntwo\n")
	write(t, b, "th")
	if got := b.Tail(10); len(got) != 2 || got[0] != "one" || got[1] != "two" {
		t.Fatalf("after half line: %q", got)
	}
	write(t, b, "ree\n")
	if got := b.Tail(10); len(got) != 3 || got[2] != "three" {
		t.Fatalf("after completed line: %q", got)
	}
}

func TestWriteKeepsRecordsInOrder(t *testing.T) {
	b := New(16)
	for _, s := range []string{"a\n", "b\n", "c\n"} {
		write(t, b, s)
	}
	if got := b.Tail(3); strings.Join(got, ",") != "a,b,c" {
		t.Fatalf("Tail(3) = %q", got)
	}
}

func TestEmptyLinesAreSkipped(t *testing.T) {
	b := New(16)
	write(t, b, "\n\n\n")
	if got := b.Tail(10); len(got) != 0 {
		t.Fatalf("empty lines queued: %q", got)
	}
}

func TestOverflowKeepsNewestLines(t *testing.T) {
	b := New(3)
	for _, s := range []string{"1\n", "2\n", "3\n", "4\n", "5\n"} {
		write(t, b, s)
	}
	if got := b.Tail(10); strings.Join(got, ",") != "3,4,5" {
		t.Fatalf("Tail(10) = %q, want the last three", got)
	}
}

func TestTailClampsToStoredLines(t *testing.T) {
	b := New(16)
	write(t, b, "a\nb\n")
	if got := b.Tail(200); len(got) != 2 {
		t.Fatalf("Tail(200) = %q", got)
	}
	if got := b.Tail(0); len(got) != 0 {
		t.Fatalf("Tail(0) = %q", got)
	}
}

func TestUnterminatedTailIsDroppedAtTheLimit(t *testing.T) {
	b := New(16)
	long := strings.Repeat("x", maxPending+1)
	write(t, b, long)
	write(t, b, "\n")
	if got := b.Tail(10); len(got) != 0 {
		t.Fatalf("oversized pending line was queued: %d bytes", len(got))
	}
	write(t, b, "next\n")
	if got := b.Tail(10); len(got) != 1 || got[0] != "next" {
		t.Fatalf("buffer did not realign after an oversized line: %q", got)
	}
}

func TestNewTreatsNonPositiveLimitAsDefault(t *testing.T) {
	b := New(0)
	if len(b.lines) != 1024 {
		t.Fatalf("capacity = %d, want 1024", len(b.lines))
	}
}
