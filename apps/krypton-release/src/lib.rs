//! Static bridge for the release Mac. Swift invokes the hybrid signer in its
//! own process, with no external executable, pipe, argument or seed file.
#[cfg(target_os = "macos")]
use krypton_crypto::sign::{HybridKey, hybrid_verify};

/// Sign an in-memory release manifest, or derive the public key for initial setup.
///
/// # Safety
/// The caller provides a 128-byte readable seed, either a null message for
/// initial setup or a readable byte slice of length len, and a non-overlapping
/// output allocation of at least capacity bytes. Returns zero on failure.
#[cfg(target_os = "macos")]
#[unsafe(no_mangle)]
pub unsafe extern "C" fn genoryn_release(
    seed: *const u8,
    message: *const u8,
    len: usize,
    out: *mut u8,
    capacity: usize,
) -> usize {
    if seed.is_null() || out.is_null() || len > 65536 {
        return 0;
    }
    std::panic::catch_unwind(|| {
        let key = HybridKey::from_seed(unsafe { &*seed.cast::<[u8; 128]>() });
        let ctx = b"genoryn-krypton/release/v1";
        let value = if message.is_null() && len == 0 {
            key.public_bytes().to_vec()
        } else {
            if message.is_null() || len == 0 {
                return 0;
            }
            let msg = unsafe { std::slice::from_raw_parts(message, len) };
            let Ok(sig) = key.sign(msg, ctx) else {
                return 0;
            };
            if !hybrid_verify(&key.public_bytes(), msg, &sig, ctx) {
                return 0;
            }
            sig.to_vec()
        };
        if value.len() > capacity {
            return 0;
        }
        unsafe { std::ptr::copy_nonoverlapping(value.as_ptr(), out, value.len()) };
        value.len()
    })
    .unwrap_or(0)
}
