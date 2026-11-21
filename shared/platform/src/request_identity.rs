//! Opaque frontend request identity, not authority. Entropy failure is a
//! pre-dispatch error, never a clock/counter fallback that can reuse an old ID.
#[cfg(unix)]
pub fn opaque_request_id() -> std::io::Result<String> {
    use std::io::Read;
    let mut bytes = [0_u8; 32];
    std::fs::File::open("/dev/urandom")?.read_exact(&mut bytes)?;
    Ok(bytes.iter().map(|byte| format!("{byte:02x}")).collect())
}
#[cfg(not(unix))]
pub fn opaque_request_id() -> std::io::Result<String> {
    Err(std::io::Error::new(
        std::io::ErrorKind::Unsupported,
        "Secure native request identity is unavailable on this platform.",
    ))
}
