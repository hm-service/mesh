package app

import "sync"

// CredentialDelivery 是一张交付给设备的凭据：首次下发与重发共用这一种结果。
// 私钥只以封给设备公钥的信封（Sealed）出现，生命周期层不再保留明文副本。
type CredentialDelivery struct {
	ID     string
	Sealed string
	Expiry int64
}

// pendingSeal 是一张签好了、还没被设备确认的凭据密文。它让「上一次没送达」
// 的那张可以原样重发；重发只有一次，取走即删。
type pendingSeal struct {
	sealed string
	expiry int64
}

// sealCache 保存可重发的密文：键是凭据 id，值是密文与到期时间。一张密文被
// 取走、确认、撤销、删除或换钥匙之后即失去交付资格，由生命周期层在这里删掉。
// 它只在内存里，进程退出即丢失，那时退回重新签发。
type sealCache struct {
	mu      sync.Mutex
	entries map[string]pendingSeal
}

// remember 记下一张刚落的凭据密文。
func (c *sealCache) remember(id, sealed string, expiry int64) {
	if sealed == "" {
		return
	}
	c.mu.Lock()
	defer c.mu.Unlock()
	if c.entries == nil {
		c.entries = make(map[string]pendingSeal)
	}
	c.entries[id] = pendingSeal{sealed: sealed, expiry: expiry}
}

// take 原子取走一张密文：取到即删，所以每张最多被重发一次。已过期与不存在
// 一样，都是「没有可重发的」。
func (c *sealCache) take(id string, now int64) (string, bool) {
	c.mu.Lock()
	defer c.mu.Unlock()
	entry, ok := c.entries[id]
	if !ok || entry.expiry <= now {
		delete(c.entries, id)
		return "", false
	}
	delete(c.entries, id)
	return entry.sealed, true
}

// forget 释放一张凭据的密文：它已被确认、撤销或删除，不再可能交付。
func (c *sealCache) forget(id string) {
	c.mu.Lock()
	defer c.mu.Unlock()
	delete(c.entries, id)
}
