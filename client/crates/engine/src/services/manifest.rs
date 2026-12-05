//! 下发清单的接收侧边界校验（contract/server.md「服务清单」）。
//!
//! 清单随普通心跳响应进入本机，客户端是唯一执行探测的一方：形状、条数、字段长度、
//! 地址形式都先按契约过一遍。整份不合约就丢弃整份（旧清单保持不变），单条不合约就
//! 丢掉该条；两种都留下可审计的原因，由调用方写进日志。
//!
//! 这里只做静态语法判断，不做 DNS：地址能不能解析要留到探测时按单目标时限判断。

use mesh_remote::{Service, ServiceGroup, Services};
use std::collections::BTreeSet;
use std::net::Ipv4Addr;

/// 条目总数上限（含全部分组）。
const MAX_SERVICES: usize = 100;
/// 分组数上限。
const MAX_GROUPS: usize = 100;
/// 清单规范序列化后的字节上限。
const MAX_MANIFEST_BYTES: usize = 64 * 1024;
/// 分组名（去首尾空白后）的字符数上限。
const MAX_CATEGORY_CHARS: usize = 32;
/// 条目 id 的字节数上限。
const MAX_ID_BYTES: usize = 32;
/// 条目名的字符数上限。
const MAX_NAME_CHARS: usize = 64;
/// http 地址的字符数上限。
const MAX_HTTP_ADDRESS_CHARS: usize = 512;

/// 通过校验、可以应用的清单，以及被丢掉的条目说明。
#[derive(Debug)]
pub(crate) struct Sanitized {
    pub(crate) services: Services,
    /// 每条是一句可审计的丢弃原因；调用方负责写日志。
    pub(crate) dropped: Vec<String>,
}

/// 按契约校验一份下发的清单。
///
/// `Err` 表示整份不能采用（旧清单保持不动）；`Ok` 里是被认可的清单与逐条丢弃记录。
pub(crate) fn sanitize(services: Services) -> Result<Sanitized, String> {
    check_shape(&services)?;
    check_categories(&services)?;
    check_ids(&services)?;
    let mut dropped = Vec::new();
    let groups: Vec<ServiceGroup> = services
        .groups
        .into_iter()
        .filter_map(|group| {
            let category = group.category;
            let mut kept = Vec::with_capacity(group.services.len());
            for service in group.services {
                match check_entry(&service) {
                    Ok(()) => kept.push(service),
                    Err(reason) => dropped.push(format!(
                        "服务清单条目已丢弃（id={}，address={}）：{reason}",
                        service.id, service.address
                    )),
                }
            }
            if kept.is_empty() {
                dropped.push(format!(
                    "服务清单分组已丢弃（category={category}）：没有可用条目"
                ));
                return None;
            }
            Some(ServiceGroup {
                category,
                services: kept,
            })
        })
        .collect();
    Ok(Sanitized {
        services: Services {
            hash: services.hash,
            groups,
        },
        dropped,
    })
}

/// 整份清单的范围检查：条数、字节数、空清单一致性。
fn check_shape(services: &Services) -> Result<(), String> {
    if services.groups.len() > MAX_GROUPS {
        return Err(format!(
            "服务清单已丢弃：分组数 {} 超过上限 {MAX_GROUPS}",
            services.groups.len()
        ));
    }
    let total: usize = services
        .groups
        .iter()
        .map(|group| group.services.len())
        .sum();
    if total > MAX_SERVICES {
        return Err(format!(
            "服务清单已丢弃：条目数 {total} 超过上限 {MAX_SERVICES}"
        ));
    }
    let encoded = serialized_len(services);
    if encoded > MAX_MANIFEST_BYTES {
        return Err(format!(
            "服务清单已丢弃：序列化后 {encoded} 字节，超过上限 {MAX_MANIFEST_BYTES}"
        ));
    }
    // 空清单在契约里只有一个形状：hash 为空且没有分组。hash 为空却带条目时无法
    // 判断它属于哪一份清单，按整份无效处理。
    if services.hash.is_empty() && !services.groups.is_empty() {
        return Err("服务清单已丢弃：hash 为空但带有分组".to_string());
    }
    Ok(())
}

/// 规范序列化（`{"groups":[…]}`，字段按契约顺序、无格式化空白）的字节数。
///
/// `mesh_remote` 的清单类型只反序列化，不实现 `Serialize`；这里按同一份字段顺序
/// 拼出长度，只为判断 64 KiB 上限，不生成正文。
fn serialized_len(services: &Services) -> usize {
    let mut len = "{\"groups\":[".len();
    for (index, group) in services.groups.iter().enumerate() {
        if index > 0 {
            len += 1;
        }
        len += "{\"category\":".len() + json_len(&group.category);
        len += ",\"services\":[".len();
        for (index, service) in group.services.iter().enumerate() {
            if index > 0 {
                len += 1;
            }
            len += "{\"id\":".len() + json_len(&service.id);
            len += ",\"name\":".len() + json_len(&service.name);
            len += ",\"protocol\":".len() + json_len(&service.protocol);
            len += ",\"address\":".len() + json_len(&service.address);
            len += ",\"action\":".len() + json_len(&service.action);
            len += "}".len();
        }
        len += "]}".len();
    }
    len += "]}".len();
    len
}

/// 一个 JSON 字符串（含引号与转义）的字节数。
fn json_len(value: &str) -> usize {
    serde_json::to_string(value)
        .map(|encoded| encoded.len())
        .unwrap_or(value.len() + 2)
}
/// 分组名（去首尾空白后 1–32 字符）在清单内唯一。
fn check_categories(services: &Services) -> Result<(), String> {
    let mut seen = BTreeSet::new();
    for group in &services.groups {
        let category = group.category.trim();
        let chars = category.chars().count();
        if chars == 0 || chars > MAX_CATEGORY_CHARS {
            return Err(format!(
                "服务清单已丢弃：分组名 {category:?} 长度为 {chars} 字符，不在 1–{MAX_CATEGORY_CHARS} 内"
            ));
        }
        if !seen.insert(category.to_string()) {
            return Err(format!("服务清单已丢弃：分组名 {category:?} 重复"));
        }
        if group.services.is_empty() {
            return Err(format!("服务清单已丢弃：分组 {category:?} 没有条目"));
        }
    }
    Ok(())
}

/// 条目 id 跨分组唯一。结果按 id 归档，重复 id 会让两条服务共享一份结果。
fn check_ids(services: &Services) -> Result<(), String> {
    let mut seen = BTreeSet::new();
    for group in &services.groups {
        for service in &group.services {
            if !seen.insert(service.id.as_str()) {
                return Err(format!(
                    "服务清单已丢弃：条目 id {:?} 跨分组重复",
                    service.id
                ));
            }
        }
    }
    Ok(())
}

/// 单条目的字段检查；不合约时返回原因，由调用方丢掉这一条。
fn check_entry(service: &Service) -> Result<(), String> {
    let id = service.id.as_bytes();
    if !(1..=MAX_ID_BYTES).contains(&id.len())
        || !id
            .iter()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || *byte == b'-')
    {
        return Err(format!("id 必须是 1–{MAX_ID_BYTES} 字节的 [a-z0-9-]"));
    }
    let name_chars = service.name.chars().count();
    if !(1..=MAX_NAME_CHARS).contains(&name_chars) {
        return Err(format!(
            "name 为 {name_chars} 字符，不在 1–{MAX_NAME_CHARS} 内"
        ));
    }
    match service.protocol.as_str() {
        "tcp" | "a2s" | "quake3" => check_host_port(&service.address)?,
        "http" => check_http(&service.address)?,
        other => return Err(format!("protocol {other:?} 不在 tcp/a2s/quake3/http 内")),
    }
    match service.action.as_str() {
        "copy" | "open" => Ok(()),
        other => Err(format!("action {other:?} 不在 copy/open 内")),
    }
}

/// `host:port`：主机是 IPv4 或域名，端口 1–65535。
fn check_host_port(address: &str) -> Result<(), String> {
    let (host, port) = address
        .rsplit_once(':')
        .ok_or_else(|| format!("address {address:?} 不是 host:port"))?;
    if host.parse::<Ipv4Addr>().is_err() && !is_domain(host) {
        return Err(format!("address {address:?} 的主机不是 IPv4 或域名"));
    }
    match port.parse::<u16>() {
        Ok(1..=65535) => Ok(()),
        _ => Err(format!("address {address:?} 的端口不在 1–65535 内")),
    }
}

/// 域名按标签检查：每段 1–63 字节，字母、数字或连字符，首尾不是连字符。
fn is_domain(host: &str) -> bool {
    host.len() <= 253
        && host.split('.').all(|label| {
            !label.is_empty()
                && label.len() <= 63
                && label
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
                && !label.starts_with('-')
                && !label.ends_with('-')
        })
}

/// `http://` / `https://` URL，长度至多 512 字符，主机非空。
fn check_http(address: &str) -> Result<(), String> {
    let chars = address.chars().count();
    if chars > MAX_HTTP_ADDRESS_CHARS {
        return Err(format!(
            "http 地址为 {chars} 字符，超过上限 {MAX_HTTP_ADDRESS_CHARS}"
        ));
    }
    let url = url::Url::parse(address)
        .map_err(|err| format!("address {address:?} 不是合法 URL（{err}）"))?;
    if !matches!(url.scheme(), "http" | "https") {
        return Err(format!(
            "address {address:?} 的 scheme {:?} 不是 http/https",
            url.scheme()
        ));
    }
    if url.host_str().is_none_or(str::is_empty) {
        return Err(format!("address {address:?} 没有主机"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn service(id: &str, protocol: &str, address: &str) -> Service {
        Service {
            id: id.into(),
            name: "名字".into(),
            protocol: protocol.into(),
            address: address.into(),
            action: "copy".into(),
        }
    }

    fn group(category: &str, services: Vec<Service>) -> ServiceGroup {
        ServiceGroup {
            category: category.into(),
            services,
        }
    }

    fn manifest(groups: Vec<ServiceGroup>) -> Services {
        Services {
            hash: "0123456789abcdef".into(),
            groups,
        }
    }

    #[test]
    fn a_contract_conforming_manifest_is_kept_as_is() {
        let sanitized = sanitize(manifest(vec![
            group(
                "游戏",
                vec![
                    service("csgo", "a2s", "10.0.0.9:27015"),
                    service("game", "tcp", "game.internal:8080"),
                    service("q3", "quake3", "127.0.0.1:27960"),
                ],
            ),
            group(
                "网页",
                vec![service("site", "http", "https://example.com/status")],
            ),
        ]))
        .expect("合规清单应被采纳");
        assert!(sanitized.dropped.is_empty());
        assert_eq!(sanitized.services.groups.len(), 2);
        assert_eq!(sanitized.services.groups[0].services.len(), 3);
        assert_eq!(sanitized.services.hash, "0123456789abcdef");
    }

    #[test]
    fn too_many_entries_discards_the_whole_manifest() {
        let services: Vec<Service> = (0..101)
            .map(|index| service(&format!("s{index}"), "tcp", "10.0.0.1:1"))
            .collect();
        let err = sanitize(manifest(vec![group("游戏", services)])).unwrap_err();
        assert!(err.contains("条目数"), "err = {err}");
    }

    #[test]
    fn too_many_groups_discards_the_whole_manifest() {
        let groups: Vec<ServiceGroup> = (0..101)
            .map(|index| {
                group(
                    &format!("组{index}"),
                    vec![service(&format!("s{index}"), "tcp", "10.0.0.1:1")],
                )
            })
            .collect();
        let err = sanitize(manifest(groups)).unwrap_err();
        assert!(err.contains("分组数"), "err = {err}");
    }

    #[test]
    fn a_manifest_larger_than_64_kib_is_discarded() {
        // 100 个分组各 1 条：分类 31 字符、名字 64 字符、http 地址 512 字符。
        let address = format!("http://10.0.0.1/{}", "a".repeat(496));
        assert_eq!(address.chars().count(), 512);
        let groups: Vec<ServiceGroup> = (0..100)
            .map(|index| {
                let mut service = self::service(&format!("s{index}"), "http", &address);
                service.name = "n".repeat(64);
                group(&format!("组{index:02}x{}", "x".repeat(28)), vec![service])
            })
            .collect();
        let err = sanitize(manifest(groups)).unwrap_err();
        assert!(err.contains("序列化后"), "err = {err}");
    }

    #[test]
    fn duplicate_categories_and_ids_discard_the_whole_manifest() {
        let duplicate_category = sanitize(manifest(vec![
            group("游戏", vec![service("a", "tcp", "10.0.0.1:1")]),
            group(" 游戏 ", vec![service("b", "tcp", "10.0.0.1:2")]),
        ]))
        .unwrap_err();
        assert!(duplicate_category.contains("重复"), "{duplicate_category}");

        let duplicate_id = sanitize(manifest(vec![
            group("一", vec![service("same", "tcp", "10.0.0.1:1")]),
            group("二", vec![service("same", "tcp", "10.0.0.1:2")]),
        ]))
        .unwrap_err();
        assert!(duplicate_id.contains("重复"), "{duplicate_id}");
    }

    #[test]
    fn bad_entries_are_dropped_and_good_ones_kept() {
        let mut bad_action = service("bad-action", "tcp", "10.0.0.1:3");
        bad_action.action = "delete".into();
        let sanitized = sanitize(manifest(vec![group(
            "游戏",
            vec![
                service("ok", "tcp", "10.0.0.1:1"),
                service("bad-protocol", "icmp", "10.0.0.1:2"),
                bad_action,
                service("no-port", "tcp", "10.0.0.1"),
                service("zero-port", "tcp", "10.0.0.1:0"),
                service("bad-http", "http", "ftp://10.0.0.1/"),
                service("Bad-Id", "tcp", "10.0.0.1:4"),
            ],
        )]))
        .expect("单条不合约不该拖垮整份清单");
        assert_eq!(sanitized.services.groups[0].services.len(), 1);
        assert_eq!(sanitized.services.groups[0].services[0].id, "ok");
        assert_eq!(
            sanitized.dropped.len(),
            6,
            "dropped = {:?}",
            sanitized.dropped
        );
    }

    #[test]
    fn a_group_without_usable_entries_is_dropped() {
        let sanitized = sanitize(manifest(vec![
            group("空", vec![service("bad", "tcp", "nope")]),
            group("有", vec![service("ok", "tcp", "10.0.0.1:1")]),
        ]))
        .expect("整份清单仍可应用");
        assert_eq!(sanitized.services.groups.len(), 1);
        assert_eq!(sanitized.services.groups[0].category, "有");
        assert!(
            sanitized
                .dropped
                .iter()
                .any(|line| line.contains("分组已丢弃")),
            "dropped = {:?}",
            sanitized.dropped
        );
    }

    #[test]
    fn a_hashless_manifest_with_groups_is_discarded() {
        let mut services = manifest(vec![group(
            "游戏",
            vec![service("ok", "tcp", "10.0.0.1:1")],
        )]);
        services.hash.clear();
        let err = sanitize(services).unwrap_err();
        assert!(err.contains("hash"), "{err}");
    }
}
