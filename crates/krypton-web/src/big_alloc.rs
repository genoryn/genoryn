//! One reused buffer for the large allocations of WebAssembly: the 256 MiB of every
//! Argon2id key derivation (unlocking, confirming with a password, a new password, a vault
//! word). WebAssembly memory never shrinks, and after a derivation small allocations settle
//! in the freed space, so the next derivation used to grow memory by another 256 MiB.
//! Instead the first large buffer is kept, wiped when it is given back, and handed out
//! again: memory peaks at one derivation.

use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicBool, AtomicPtr, AtomicUsize, Ordering};

/// Allocations from this size on use the kept buffer: only key derivations are this
/// large (a node's answer is at most 24 MiB).
pub(crate) const LARGE: usize = 64 << 20;

pub struct Reuse;

static SLOT: AtomicPtr<u8> = AtomicPtr::new(std::ptr::null_mut());
static SLOT_SIZE: AtomicUsize = AtomicUsize::new(0);
static SLOT_ALIGN: AtomicUsize = AtomicUsize::new(0);
static IN_USE: AtomicBool = AtomicBool::new(false);

/// Bytes of the kept buffer (0 before the first large allocation).
#[cfg(test)]
fn kept() -> usize {
    SLOT_SIZE.load(Ordering::Relaxed)
}

// SAFETY: every pointer handed out comes from `System` with a layout at least as large and
// as aligned as the one asked for, and is given back to `System` with the layout it was
// taken with. WebAssembly in the extension runs on one thread; the atomics keep the slot
// consistent anyway.
unsafe impl GlobalAlloc for Reuse {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        if l.size() >= LARGE && !IN_USE.swap(true, Ordering::Acquire) {
            let p = SLOT.load(Ordering::Relaxed);
            let (size, align) = (
                SLOT_SIZE.load(Ordering::Relaxed),
                SLOT_ALIGN.load(Ordering::Relaxed),
            );
            if !p.is_null() && size >= l.size() && align >= l.align() {
                return p;
            }
            if !p.is_null() {
                // SAFETY: the kept buffer, with the layout it was taken with.
                unsafe { System.dealloc(p, Layout::from_size_align_unchecked(size, align)) };
                SLOT.store(std::ptr::null_mut(), Ordering::Relaxed);
                SLOT_SIZE.store(0, Ordering::Relaxed);
            }
            // SAFETY: `l` has a non-zero size.
            let q = unsafe { System.alloc(l) };
            if q.is_null() {
                IN_USE.store(false, Ordering::Release);
            } else {
                SLOT.store(q, Ordering::Relaxed);
                SLOT_SIZE.store(l.size(), Ordering::Relaxed);
                SLOT_ALIGN.store(l.align(), Ordering::Relaxed);
            }
            return q;
        }
        // SAFETY: as the caller asked.
        unsafe { System.alloc(l) }
    }

    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        if p == SLOT.load(Ordering::Relaxed) {
            // What a key derivation leaves there is secret: wiped before it is used again.
            // SAFETY: the kept buffer is `SLOT_SIZE` bytes long and nobody else uses it now.
            unsafe { std::ptr::write_bytes(p, 0, SLOT_SIZE.load(Ordering::Relaxed)) };
            IN_USE.store(false, Ordering::Release);
            return;
        }
        // SAFETY: taken from `System` with this layout.
        unsafe { System.dealloc(p, l) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Two derivations one after the other get the same buffer, wiped in between; a small
    /// allocation never takes it.
    #[test]
    fn the_large_buffer_is_reused_and_wiped() {
        let l = Layout::from_size_align(LARGE + 4096, 64).unwrap();
        let small = Layout::from_size_align(1024, 8).unwrap();
        // SAFETY: each pointer is given back once, with the layout it was taken with.
        unsafe {
            let a = Reuse.alloc(l);
            assert!(!a.is_null());
            a.write_bytes(0xAB, l.size());
            Reuse.dealloc(a, l);
            assert_eq!(kept(), l.size());
            assert!((0..l.size()).step_by(4093).all(|i| *a.add(i) == 0), "wiped");
            let s = Reuse.alloc(small);
            assert_ne!(s, a);
            let b = Reuse.alloc(l);
            assert_eq!(a, b, "the same buffer again");
            // While it is out, another large allocation gets memory of its own.
            let c = Reuse.alloc(l);
            assert!(!c.is_null() && c != b);
            Reuse.dealloc(c, l);
            Reuse.dealloc(b, l);
            Reuse.dealloc(s, small);
            assert_eq!(kept(), l.size());
        }
    }
}
