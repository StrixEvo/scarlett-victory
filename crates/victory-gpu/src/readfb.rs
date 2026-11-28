//! Round 5 (2026-11-27; `VICTORY_READ_FEEDBACK=1`, off by default): the
//! card notes which view-heap slots texture reads use
//! (`victory_shader::emit::SLOT_READS`). One buffer in the host's own
//! memory (`Host::shared_buffer`), so the processor reads it with no copy:
//! dword 0 is the frame number, written here at each present; dword
//! `1 + slot` the frame in which a shader last read a texture through that
//! slot. Diagnostics only: nothing acts on it yet.

use std::sync::OnceLock;

use victory_shader::emit::{READ_SLOTS, read_feedback};
use windows::Win32::Graphics::Direct3D12::ID3D12Resource;

struct Buffer {
    _buffer: ID3D12Resource,
    data: *mut u32,
    gpu: u64,
}

// SAFETY: the mapping lives as long as the process; the dwords are read and
// written as plain words (the card writes them too: torn reads of a word do
// not happen, stale ones do and are fine here).
unsafe impl Send for Buffer {}
unsafe impl Sync for Buffer {}

static BUFFER: OnceLock<Option<Buffer>> = OnceLock::new();

fn buffer() -> Option<&'static Buffer> {
    if !read_feedback() {
        return None;
    }
    BUFFER
        .get_or_init(|| {
            let host = crate::host::host()?;
            let bytes = u64::from(READ_SLOTS) * 4;
            let (buffer, data) = host.shared_buffer(bytes)?;
            crate::host::name(&buffer, || "texture read notes (VICTORY_READ_FEEDBACK)".to_owned());
            // SAFETY: a fresh mapping of that many bytes.
            unsafe { std::ptr::write_bytes(data, 0, bytes as usize) };
            // SAFETY: a live buffer.
            let gpu = unsafe { buffer.GetGPUVirtualAddress() };
            tracing::info!(mb = bytes >> 20, "texture read notes: the card notes the view slots texture reads use");
            Some(Buffer { _buffer: buffer, data: data.cast(), gpu })
        })
        .as_ref()
}

/// The GPU address to bind at `u<SLOT_READS>`.
pub(crate) fn gpu_address() -> Option<u64> {
    buffer().map(|b| b.gpu)
}

/// The frame draws note now (mode 2 takes it from the user data).
static FRAME: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

pub(crate) fn frame() -> u32 {
    FRAME.load(std::sync::atomic::Ordering::Relaxed)
}

/// A frame was presented: draws from now on note `frame`.
pub(crate) fn presented(frame: u64) {
    FRAME.store(frame as u32, std::sync::atomic::Ordering::Relaxed);
    if let Some(b) = buffer() {
        // SAFETY: dword 0 of the mapping.
        unsafe { b.data.write_volatile(frame as u32) };
    }
}

/// The frame shaders note now, and the frame each slot was last read in
/// (0: never) for slots `0..count`.
pub(crate) fn stamps(count: u32) -> Option<(u32, Vec<u32>)> {
    let b = buffer()?;
    let n = count.min(READ_SLOTS - 2) as usize;
    // SAFETY: inside the mapping.
    let now = unsafe { b.data.read_volatile() };
    let mut out = Vec::with_capacity(n);
    for i in 0..n {
        // SAFETY: inside the mapping (dword 1 + i).
        out.push(unsafe { b.data.add(1 + i).read_volatile() });
    }
    Some((now, out))
}

/// The frame shaders note now and the frame slot `index` was last read in
/// (0: never), one slot (diagnostics).
#[cfg(feature = "diagnostics")]
pub(crate) fn stamp(index: u32) -> Option<(u32, u32)> {
    let b = buffer()?;
    if index >= READ_SLOTS - 2 {
        return None;
    }
    // SAFETY: inside the mapping (dword 0 and dword 1 + index).
    unsafe { Some((b.data.read_volatile(), b.data.add(1 + index as usize).read_volatile())) }
}

/// The slots of `0..count` the card read in the last `within` frames
/// (round 7, `VICTORY_REQUEUE_READ`).
pub(crate) fn read_lately(count: u32, within: u32) -> Vec<u32> {
    let Some(b) = buffer() else {
        return Vec::new();
    };
    let n = count.min(READ_SLOTS - 2);
    // SAFETY: dword 0 of the mapping.
    let now = unsafe { b.data.read_volatile() };
    let mut out = Vec::new();
    for i in 0..n {
        // SAFETY: inside the mapping (dword 1 + i).
        let s = unsafe { b.data.add(1 + i as usize).read_volatile() };
        if s != 0 && now.saturating_sub(s) < within {
            out.push(i);
        }
    }
    out
}
