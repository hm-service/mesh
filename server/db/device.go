package db

import (
	"database/sql"
	"errors"
	"fmt"
	"time"
)

var (
	// ErrNotFound reports a missing device row.
	ErrNotFound = errors.New("device not found")
	// ErrLimit reports that the device slots are exhausted.
	ErrLimit = errors.New("device limit reached")
	// ErrIdentityChanged reports a slot that no longer holds the identity a
	// request was authenticated as: a rebind happened in between.
	ErrIdentityChanged = errors.New("device identity changed")
	// ErrPubkeyTaken reports a key another slot already claims.
	ErrPubkeyTaken = errors.New("public key already used by another slot")
)

// Device is one row of the device table. The field names follow the wire
// contract of contract/server.md.
type Device struct {
	PublicID       string
	Name           string
	Hostname       string
	Pubkey         string
	ConfigTOML     string
	ConfigHash     string
	CreatedAt      int64
	LastSeenAt     int64
	LastIP         string
	LastConfigHash string
	LastAppVersion string
	LastPlatform   string
	// Runtime 是最近一次心跳带上来的运行时观测（JSON 原文）。空串表示从没上报过。
	Runtime  string
	GroupID  int64
	Position int64
	// AutoUpdate 是设备级自动更新覆盖：nil 跟随发布包，true 强制自动，false
	// 强制手动（contract/admin-api.md）。
	AutoUpdate *bool
}

const deviceColumns = "public_id, name, hostname, pubkey, config_toml, config_hash, " +
	"created_at, last_seen_at, last_ip, last_config_hash, last_app_version, " +
	"last_platform, runtime, group_id, position, auto_update"

const insertDevice = "INSERT INTO device (" + deviceColumns + ") VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?)"

type rowScanner interface {
	Scan(dest ...any) error
}

func scanDevice(row rowScanner) (Device, error) {
	var d Device
	err := row.Scan(&d.PublicID, &d.Name, &d.Hostname, &d.Pubkey,
		&d.ConfigTOML, &d.ConfigHash, &d.CreatedAt, &d.LastSeenAt,
		&d.LastIP, &d.LastConfigHash, &d.LastAppVersion, &d.LastPlatform, &d.Runtime,
		&d.GroupID, &d.Position, &d.AutoUpdate)
	return d, err
}

func nowUnix() int64 {
	return time.Now().Unix()
}

// List returns every device in creation order.
func (d *DB) List() ([]Device, error) {
	rows, err := d.conn.Query("SELECT " + deviceColumns + " FROM device ORDER BY id")
	if err != nil {
		return nil, fmt.Errorf("list devices: %w", err)
	}
	defer func() { _ = rows.Close() }()
	out := make([]Device, 0, 8)
	for rows.Next() {
		device, err := scanDevice(rows)
		if err != nil {
			return nil, fmt.Errorf("scan device: %w", err)
		}
		out = append(out, device)
	}
	if err := rows.Err(); err != nil {
		return nil, fmt.Errorf("iterate devices: %w", err)
	}
	return out, nil
}

// Get returns the device with public id.
func (d *DB) Get(publicID string) (Device, error) {
	device, err := scanDevice(d.conn.QueryRow("SELECT "+deviceColumns+" FROM device WHERE public_id = ?", publicID))
	if errors.Is(err, sql.ErrNoRows) {
		return Device{}, ErrNotFound
	}
	if err != nil {
		return Device{}, fmt.Errorf("get device: %w", err)
	}
	return device, nil
}

// GetByPubkey returns the slot whose key is pubkey. That key is the slot's
// identity: a signed request carries no other handle. An empty key matches
// nothing.
func (d *DB) GetByPubkey(pubkey string) (Device, error) {
	if pubkey == "" {
		return Device{}, ErrNotFound
	}
	device, err := scanDevice(d.conn.QueryRow("SELECT "+deviceColumns+" FROM device WHERE pubkey = ?", pubkey))
	if errors.Is(err, sql.ErrNoRows) {
		return Device{}, ErrNotFound
	}
	if err != nil {
		return Device{}, fmt.Errorf("get device by pubkey: %w", err)
	}
	return device, nil
}

// Create inserts dev, refusing once max slots are in use. The check and the
// insert share one transaction, so two requests cannot both take the last slot.
func (d *DB) Create(dev Device, max int) error {
	tx, err := d.conn.Begin()
	if err != nil {
		return fmt.Errorf("begin create device: %w", err)
	}
	defer func() { _ = tx.Rollback() }()
	var n int
	if err := tx.QueryRow("SELECT COUNT(*) FROM device").Scan(&n); err != nil {
		return fmt.Errorf("count devices: %w", err)
	}
	if n >= max {
		return ErrLimit
	}
	if err := checkPubkeyFree(tx, dev.PublicID, dev.Pubkey); err != nil {
		return err
	}
	// 新设备排在未分组末尾；既有行的 position 都是 0，仍保持创建顺序。
	if err := tx.QueryRow("SELECT COALESCE(MAX(position), -1) + 1 FROM device WHERE group_id = 0").Scan(&dev.Position); err != nil {
		return fmt.Errorf("next device position: %w", err)
	}
	if _, err := tx.Exec(insertDevice, deviceArgs(dev)...); err != nil {
		return fmt.Errorf("insert device: %w", err)
	}
	if err := tx.Commit(); err != nil {
		return fmt.Errorf("commit create device: %w", err)
	}
	return nil
}

func deviceArgs(dev Device) []any {
	return []any{
		dev.PublicID, dev.Name, dev.Hostname, dev.Pubkey,
		dev.ConfigTOML, dev.ConfigHash, dev.CreatedAt,
		dev.LastSeenAt, dev.LastIP, dev.LastConfigHash, dev.LastAppVersion, dev.LastPlatform,
		dev.Runtime, dev.GroupID, dev.Position, dev.AutoUpdate,
	}
}

// AutoUpdateChoice 是一次设备级自动更新写入。Set 为 false 表示这次不写这一列；
// 否则 Value 为新值，nil 表示恢复跟随发布包。
type AutoUpdateChoice struct {
	Set   bool
	Value *bool
}

// DeviceConfig 是管理端配置编辑拥有的列：名称、配置正文、摘要与设备级自动更新
// 覆盖。身份、观测值、创建时间、分组与布局都不在这条写入的范围内。
type DeviceConfig struct {
	Name       string
	ConfigTOML string
	ConfigHash string
	AutoUpdate AutoUpdateChoice
}

// UpdateConfig 写入 cfg 并返回提交后的快照。行不存在时返回 ErrNotFound。
func (d *DB) UpdateConfig(publicID string, cfg DeviceConfig) (Device, error) {
	tx, err := d.conn.Begin()
	if err != nil {
		return Device{}, fmt.Errorf("begin update device config: %w", err)
	}
	defer func() { _ = tx.Rollback() }()
	statement := "UPDATE device SET name = ?, config_toml = ?, config_hash = ?"
	args := []any{cfg.Name, cfg.ConfigTOML, cfg.ConfigHash}
	if cfg.AutoUpdate.Set {
		statement += ", auto_update = ?"
		args = append(args, cfg.AutoUpdate.Value)
	}
	args = append(args, publicID)
	if _, err := tx.Exec(statement+" WHERE public_id = ?", args...); err != nil {
		return Device{}, fmt.Errorf("update device config: %w", err)
	}
	device, err := scanDevice(tx.QueryRow("SELECT "+deviceColumns+" FROM device WHERE public_id = ?", publicID))
	if errors.Is(err, sql.ErrNoRows) {
		return Device{}, ErrNotFound
	}
	if err != nil {
		return Device{}, fmt.Errorf("update device config: %w", err)
	}
	if err := tx.Commit(); err != nil {
		return Device{}, fmt.Errorf("commit update device config: %w", err)
	}
	return device, nil
}

// Rebind 把槽位的身份换成 pubkey，并清空上一个身份留下的观测值；名称、配置、
// 创建时间、分组与布局不在它的写入范围内。返回提交后的快照。行不存在时返回
// ErrNotFound；pubkey 已被别的槽位占用时返回 ErrPubkeyTaken。
func (d *DB) Rebind(publicID, pubkey string) (Device, error) {
	tx, err := d.conn.Begin()
	if err != nil {
		return Device{}, fmt.Errorf("begin rebind device: %w", err)
	}
	defer func() { _ = tx.Rollback() }()
	if err := checkPubkeyFree(tx, publicID, pubkey); err != nil {
		return Device{}, err
	}
	if _, err := tx.Exec("UPDATE device SET pubkey = ?, hostname = '', last_seen_at = 0, "+
		"last_ip = '', last_config_hash = '', last_app_version = '', last_platform = '', "+
		"runtime = '' WHERE public_id = ?", pubkey, publicID); err != nil {
		return Device{}, fmt.Errorf("rebind device: %w", err)
	}
	device, err := scanDevice(tx.QueryRow("SELECT "+deviceColumns+" FROM device WHERE public_id = ?", publicID))
	if errors.Is(err, sql.ErrNoRows) {
		return Device{}, ErrNotFound
	}
	if err != nil {
		return Device{}, fmt.Errorf("rebind device: %w", err)
	}
	if err := tx.Commit(); err != nil {
		return Device{}, fmt.Errorf("commit rebind device: %w", err)
	}
	return device, nil
}

// Delete removes the device with public id and returns the removed row.
func (d *DB) Delete(publicID string) (Device, error) {
	tx, err := d.conn.Begin()
	if err != nil {
		return Device{}, fmt.Errorf("begin delete device: %w", err)
	}
	defer func() { _ = tx.Rollback() }()
	device, err := scanDevice(tx.QueryRow("SELECT "+deviceColumns+" FROM device WHERE public_id = ?", publicID))
	if errors.Is(err, sql.ErrNoRows) {
		return Device{}, ErrNotFound
	}
	if err != nil {
		return Device{}, fmt.Errorf("load device: %w", err)
	}
	if _, err := tx.Exec("DELETE FROM device WHERE public_id = ?", publicID); err != nil {
		return Device{}, fmt.Errorf("delete device: %w", err)
	}
	if err := tx.Commit(); err != nil {
		return Device{}, fmt.Errorf("commit delete device: %w", err)
	}
	return device, nil
}

// Observation is what one authenticated request observed about its own device.
type Observation struct {
	Hostname   string
	ConfigHash string
	AppVersion string
	Platform   string
	IP         string
	// Runtime 是这次的运行时观测（JSON 原文）；空串表示这次没报，保留旧值。
	Runtime string
}

// Observe folds one authenticated request into the device row in a single
// conditional write and returns the row that write produced: the snapshot the
// caller decides its answer from. The condition carries the key the signature was
// verified with, so a slot rebound since authentication is left untouched and
// reports ErrIdentityChanged; a deleted one reports ErrNotFound. An empty
// hostname or IP leaves the stored one alone.
func (d *DB) Observe(publicID, pubkey string, o Observation, now int64) (Device, error) {
	tx, err := d.conn.Begin()
	if err != nil {
		return Device{}, fmt.Errorf("begin observe device: %w", err)
	}
	defer func() { _ = tx.Rollback() }()
	res, err := tx.Exec("UPDATE device SET last_seen_at = ?, "+
		"hostname = COALESCE(NULLIF(?, ''), hostname), "+
		"last_ip = COALESCE(NULLIF(?, ''), last_ip), "+
		"last_config_hash = ?, last_app_version = ?, last_platform = ?, "+
		"runtime = COALESCE(NULLIF(?, ''), runtime) "+
		"WHERE public_id = ? AND pubkey = ?",
		now, o.Hostname, o.IP, o.ConfigHash, o.AppVersion, o.Platform, o.Runtime, publicID, pubkey)
	if err != nil {
		return Device{}, fmt.Errorf("observe device: %w", err)
	}
	affected, err := res.RowsAffected()
	if err != nil {
		return Device{}, fmt.Errorf("observe device: %w", err)
	}
	if affected == 0 {
		return Device{}, observeMiss(tx, publicID, pubkey)
	}
	device, err := scanDevice(tx.QueryRow("SELECT "+deviceColumns+" FROM device WHERE public_id = ?", publicID))
	if err != nil {
		return Device{}, fmt.Errorf("observe device: %w", err)
	}
	if err := tx.Commit(); err != nil {
		return Device{}, fmt.Errorf("commit observe device: %w", err)
	}
	return device, nil
}

// observeMiss explains a conditional write that matched no row: the slot is
// gone, or it now holds another key.
func observeMiss(tx *sql.Tx, publicID, pubkey string) error {
	var currentKey string
	err := tx.QueryRow("SELECT pubkey FROM device WHERE public_id = ?", publicID).Scan(&currentKey)
	if errors.Is(err, sql.ErrNoRows) {
		return ErrNotFound
	}
	if err != nil {
		return fmt.Errorf("observe device: %w", err)
	}
	if currentKey != pubkey {
		return ErrIdentityChanged
	}
	return ErrNotFound
}

// checkPubkeyFree refuses a key another slot already claims. The unique index
// backs this up; the check is here so the caller gets ErrPubkeyTaken instead of
// a constraint error to parse.
func checkPubkeyFree(tx *sql.Tx, publicID, pubkey string) error {
	var other string
	err := tx.QueryRow("SELECT public_id FROM device WHERE pubkey = ? AND public_id <> ?", pubkey, publicID).Scan(&other)
	if errors.Is(err, sql.ErrNoRows) {
		return nil
	}
	if err != nil {
		return fmt.Errorf("check pubkey: %w", err)
	}
	return ErrPubkeyTaken
}
