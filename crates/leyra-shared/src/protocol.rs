//! WebSocket sync protocol (port of packages/shared/src/protocol.ts). Partial: to do.

/// Lowercase/uppercase hex uuid, the same pattern as the TS `isUuid`.
pub fn is_uuid(value: &str) -> bool {
    let b = value.as_bytes();
    b.len() == 36
        && b.iter().enumerate().all(|(i, c)| match i {
            8 | 13 | 18 | 23 => *c == b'-',
            _ => c.is_ascii_hexdigit(),
        })
}
