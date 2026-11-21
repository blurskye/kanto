//! Platform entropy for a deliberately NEW composer submission. The retained
//! reference is reused only for reads, never generated during reconciliation.
use kanto_contracts::runs::submissions::ComposerSubmissionReference;

pub(crate) fn new_reference(runtime_id: &str) -> Result<ComposerSubmissionReference, String> {
    let reference = ComposerSubmissionReference {
        runtime_id: runtime_id.to_owned(),
        nonce: nonce()?,
    };
    if !reference.is_valid() {
        return Err("Connect to the machine before sending.".into());
    }
    Ok(reference)
}
#[cfg(target_arch = "wasm32")]
fn nonce() -> Result<String, String> {
    let unavailable = || "Couldn't send: this device's identity isn't available.".to_owned();
    let crypto = web_sys::window()
        .ok_or_else(unavailable)?
        .crypto()
        .map_err(|_| unavailable())?;
    let mut bytes = [0_u8; 32];
    crypto
        .get_random_values_with_u8_array(&mut bytes)
        .map_err(|_| unavailable())?;
    Ok(bytes.iter().map(|byte| format!("{byte:02x}")).collect())
}
#[cfg(not(target_arch = "wasm32"))]
fn nonce() -> Result<String, String> {
    kanto_platform::request_identity::opaque_request_id()
        .map_err(|_| "Couldn't send: this device's identity isn't available.".into())
}
