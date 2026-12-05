//! Host 与同源检查：挡借用户浏览器驱动副作用接口的跨站请求。
//!
//! 两类检查各管一件事：
//!
//! - Host/同源挡浏览器：Host 必须是回环地址（挡 DNS rebinding），Sec-Fetch-Site 或
//!   Origin 必须表明请求来自本服务自己的页面（挡跨站）。浏览器一定带这两者之一。
//! - Bearer 令牌是 `/api` 的身份：本地 HTTP 不是安全边界，同机任何进程都能连
//!   127.0.0.1，也发得出同源请求，所以读写 `/api` 必须带令牌。令牌只在客户端进程
//!   内存与数据根日志里，能读到它的人本来就能改这个安装。

/// 只接受 127.0.0.1、localhost 与 [::1]（可带端口）。
///
/// 与 Go 一致地按最后一个冒号截断：浏览器访问本面板一定带端口，没端口的主机名
/// 本来就到不了这里。
pub(crate) fn loopback_host(host: &str) -> bool {
    let name = match host.rfind(':') {
        Some(index) => &host[..index],
        None => host,
    };
    matches!(name, "127.0.0.1" | "localhost" | "[::1]")
}

/// 判断请求是否来自本服务自己的页面。
///
/// Sec-Fetch-Site 是主判据；缺了再比 Origin；两个都没有说明不是浏览器（curl、
/// 脚本、托盘打开的新标签页），放行。
pub(crate) fn same_origin(host: &str, headers: &[(String, String)]) -> bool {
    if let Some(site) = header_value(headers, "sec-fetch-site") {
        if !site.is_empty() {
            return site == "same-origin" || site == "none";
        }
    }
    let Some(origin) = header_value(headers, "origin") else {
        return true;
    };
    // Go 的 strings.TrimSuffix(origin, "/")：只去掉一个结尾斜杠。
    let origin = origin.strip_suffix('/').unwrap_or(origin);
    origin == format!("http://{host}")
}

/// 面板令牌校验：`Authorization: Bearer <token>`。
///
/// 这是面板唯一的身份判据。Host 与同源挡的是浏览器发起的跨站请求，挡不住同机
/// 另一个用户进程——它连得上回环、也没有 Origin。令牌只在客户端进程内存里与数据根
/// 的日志里，能读到它的人本来就能改这个安装。
pub(crate) fn bearer_allowed(headers: &[(String, String)], expected: &str) -> bool {
    let Some(value) = header_value(headers, "authorization") else {
        return false;
    };
    let Some(token) = value
        .strip_prefix("Bearer ")
        .or_else(|| value.strip_prefix("bearer "))
    else {
        return false;
    };
    constant_time_eq(token.trim().as_bytes(), expected.as_bytes())
}

/// 逐字节比较，长度不同直接失败。令牌不涉及用户可猜的值，这里只是不给计时差留口子。
fn constant_time_eq(left: &[u8], right: &[u8]) -> bool {
    if left.len() != right.len() {
        return false;
    }
    let mut diff = 0u8;
    for (a, b) in left.iter().zip(right.iter()) {
        diff |= a ^ b;
    }
    diff == 0
}

/// 取一个请求头（名字大小写不敏感）。
pub(crate) fn header_value<'a>(headers: &'a [(String, String)], name: &str) -> Option<&'a str> {
    headers
        .iter()
        .find(|(field, _)| field.eq_ignore_ascii_case(name))
        .map(|(_, value)| value.as_str())
}
