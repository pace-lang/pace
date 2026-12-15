use alloc::vec;
use core::ffi::{c_char, c_int, c_void};
use core::num::NonZeroU32;
use core::ptr;

use ring::{digest, hmac, pbkdf2};

use crate::PaceString;

#[repr(C)]
pub struct PaceResult {
    pub is_ok: c_int,
    pub value: *mut c_void,
    pub error: *mut c_void,
}

unsafe extern "C" {
    fn pace_string_new(c_str: *const c_char) -> *mut PaceString;
    fn pace_bytes_from_raw(data: *const u8, len: usize) -> *mut c_void;
    fn pace_bytes_len(bytes: *const c_void) -> i64;
    fn pace_bytes_data(bytes: *const c_void) -> *const u8;
}

unsafe fn bytes_as_slice<'a>(bytes: *const c_void) -> &'a [u8] {
    if bytes.is_null() {
        return &[];
    }
    let len = unsafe { pace_bytes_len(bytes) };
    let data = unsafe { pace_bytes_data(bytes) };
    if len <= 0 || data.is_null() {
        return &[];
    }
    unsafe { core::slice::from_raw_parts(data, len as usize) }
}

fn pace_str_err(msg: &str) -> PaceResult {
    let mut buf = vec![0u8; msg.len() + 1];
    buf[..msg.len()].copy_from_slice(msg.as_bytes());
    let s = unsafe { pace_string_new(buf.as_ptr() as *const c_char) };
    PaceResult {
        is_ok: 0,
        value: ptr::null_mut(),
        error: s as *mut c_void,
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn pace_crypto_sha256(data: *const c_void) -> *mut c_void {
    let slice = unsafe { bytes_as_slice(data) };
    let d = digest::digest(&digest::SHA256, slice);
    let out = d.as_ref();
    unsafe { pace_bytes_from_raw(out.as_ptr(), out.len()) }
}

#[unsafe(no_mangle)]
pub extern "C" fn pace_crypto_hmac_sha256(key: *const c_void, data: *const c_void) -> *mut c_void {
    let key_slice = unsafe { bytes_as_slice(key) };
    let data_slice = unsafe { bytes_as_slice(data) };
    let k = hmac::Key::new(hmac::HMAC_SHA256, key_slice);
    let tag = hmac::sign(&k, data_slice);
    let out = tag.as_ref();
    unsafe { pace_bytes_from_raw(out.as_ptr(), out.len()) }
}

#[unsafe(no_mangle)]
pub extern "C" fn pace_crypto_pbkdf2_sha256(
    password: *const c_void,
    salt: *const c_void,
    iterations: i64,
    out_len: i64,
) -> PaceResult {
    if iterations < 1 || iterations > u32::MAX as i64 {
        return pace_str_err("pbkdf2Sha256 iterations must be in 1..=u32::MAX");
    }
    if out_len <= 0 || out_len > 1048576 {
        return pace_str_err("pbkdf2Sha256 outLen must be in 1..=1048576");
    }
    let pw = unsafe { bytes_as_slice(password) };
    let salt_slice = unsafe { bytes_as_slice(salt) };
    let iters = NonZeroU32::new(iterations as u32).expect("validated >= 1");
    let mut out = vec![0u8; out_len as usize];
    pbkdf2::derive(pbkdf2::PBKDF2_HMAC_SHA256, iters, salt_slice, pw, &mut out);
    let ptr = unsafe { pace_bytes_from_raw(out.as_ptr(), out.len()) };
    PaceResult {
        is_ok: 1,
        value: ptr,
        error: ptr::null_mut(),
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn pace_crypto_constant_time_eq(a: *const c_void, b: *const c_void) -> i64 {
    let sa = unsafe { bytes_as_slice(a) };
    let sb = unsafe { bytes_as_slice(b) };
    if sa.len() != sb.len() {
        return 0;
    }
    let mut diff: u8 = 0;
    for (&x, &y) in sa.iter().zip(sb.iter()) {
        diff |= x ^ y;
    }
    if core::hint::black_box(diff) == 0 {
        1
    } else {
        0
    }
}
