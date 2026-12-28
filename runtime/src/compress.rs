use alloc::vec;
use alloc::vec::Vec;
use core::ffi::{c_char, c_void};
use core::ptr;

use miniz_oxide::deflate::{compress_to_vec, compress_to_vec_zlib};
use miniz_oxide::inflate::{decompress_to_vec_with_limit, decompress_to_vec_zlib_with_limit};

use crate::PaceString;
use crate::crypto::PaceResult;

const MAX_DECOMPRESS_BYTES: usize = 64 * 1024 * 1024;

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

fn pace_ok_bytes(out: &[u8]) -> PaceResult {
    let ptr = unsafe { pace_bytes_from_raw(out.as_ptr(), out.len()) };
    PaceResult {
        is_ok: 1,
        value: ptr,
        error: ptr::null_mut(),
    }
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

fn clamp_level(level: i64) -> u8 {
    if level < 0 {
        6
    } else if level > 10 {
        10
    } else {
        level as u8
    }
}

/// IEEE 802.3 CRC-32 used by RFC 1952 gzip frames.
fn crc32_ieee(data: &[u8]) -> u32 {
    let mut crc: u32 = 0xffff_ffff;
    for &b in data {
        crc ^= b as u32;
        for _ in 0..8 {
            if crc & 1 != 0 {
                crc = (crc >> 1) ^ 0xedb8_8320;
            } else {
                crc >>= 1;
            }
        }
    }
    !crc
}

/// Parses an RFC 1952 gzip header and returns `(payload_slice, expected_crc32, expected_isize)`.
fn parse_gzip_frame(data: &[u8]) -> Result<(&[u8], u32, u32), &'static str> {
    if data.len() < 18 {
        return Err("Invalid gzip data: truncated frame");
    }
    if data[0] != 0x1f || data[1] != 0x8b || data[2] != 8 {
        return Err("Invalid gzip header magic or method");
    }
    let flg = data[3];
    let mut pos = 10;

    // FEXTRA
    if flg & 0x04 != 0 {
        if pos + 2 > data.len() {
            return Err("Invalid gzip header: truncated FEXTRA length");
        }
        let xlen = u16::from_le_bytes([data[pos], data[pos + 1]]) as usize;
        pos += 2;
        if pos + xlen > data.len() {
            return Err("Invalid gzip header: truncated FEXTRA data");
        }
        pos += xlen;
    }

    // FNAME
    if flg & 0x08 != 0 {
        while pos < data.len() && data[pos] != 0 {
            pos += 1;
        }
        if pos >= data.len() {
            return Err("Invalid gzip header: unterminated FNAME");
        }
        pos += 1;
    }

    // FCOMMENT
    if flg & 0x10 != 0 {
        while pos < data.len() && data[pos] != 0 {
            pos += 1;
        }
        if pos >= data.len() {
            return Err("Invalid gzip header: unterminated FCOMMENT");
        }
        pos += 1;
    }

    // FHCRC
    if flg & 0x02 != 0 {
        if pos + 2 > data.len() {
            return Err("Invalid gzip header: truncated FHCRC");
        }
        pos += 2;
    }

    if pos + 8 > data.len() {
        return Err("Invalid gzip data: missing trailer");
    }
    let trailer_start = data.len() - 8;
    let crc = u32::from_le_bytes([
        data[trailer_start],
        data[trailer_start + 1],
        data[trailer_start + 2],
        data[trailer_start + 3],
    ]);
    let isize = u32::from_le_bytes([
        data[trailer_start + 4],
        data[trailer_start + 5],
        data[trailer_start + 6],
        data[trailer_start + 7],
    ]);
    Ok((&data[pos..trailer_start], crc, isize))
}

#[unsafe(no_mangle)]
pub extern "C" fn pace_compress_gzip(data: *const c_void, level: i64) -> PaceResult {
    let slice = unsafe { bytes_as_slice(data) };
    let lvl = clamp_level(level);
    let payload = compress_to_vec(slice, lvl);
    let mut out = Vec::with_capacity(10 + payload.len() + 8);
    // RFC 1952 fixed gzip header (deflate, no flags, mtime=0, xfl=0, os=unknown)
    out.extend_from_slice(&[0x1f, 0x8b, 0x08, 0x00, 0, 0, 0, 0, 0x00, 0xff]);
    out.extend_from_slice(&payload);
    out.extend_from_slice(&crc32_ieee(slice).to_le_bytes());
    out.extend_from_slice(&(slice.len() as u32).to_le_bytes());
    pace_ok_bytes(&out)
}

#[unsafe(no_mangle)]
pub extern "C" fn pace_compress_gunzip(data: *const c_void) -> PaceResult {
    let slice = unsafe { bytes_as_slice(data) };
    let (payload, expected_crc, expected_isize) = match parse_gzip_frame(slice) {
        Ok(parts) => parts,
        Err(msg) => return pace_str_err(msg),
    };
    let out = match decompress_to_vec_with_limit(payload, MAX_DECOMPRESS_BYTES) {
        Ok(v) => v,
        Err(_) => return pace_str_err("gzip decompression failed or exceeded 64 MiB limit"),
    };
    if crc32_ieee(&out) != expected_crc {
        return pace_str_err("gzip CRC32 checksum mismatch");
    }
    if (out.len() as u32) != expected_isize {
        return pace_str_err("gzip uncompressed size mismatch");
    }
    pace_ok_bytes(&out)
}

#[unsafe(no_mangle)]
pub extern "C" fn pace_compress_deflate(data: *const c_void, level: i64) -> PaceResult {
    let slice = unsafe { bytes_as_slice(data) };
    let out = compress_to_vec_zlib(slice, clamp_level(level));
    pace_ok_bytes(&out)
}

#[unsafe(no_mangle)]
pub extern "C" fn pace_compress_inflate(data: *const c_void) -> PaceResult {
    let slice = unsafe { bytes_as_slice(data) };
    match decompress_to_vec_zlib_with_limit(slice, MAX_DECOMPRESS_BYTES) {
        Ok(out) => pace_ok_bytes(&out),
        Err(_) => pace_str_err("deflate decompression failed or exceeded 64 MiB limit"),
    }
}
