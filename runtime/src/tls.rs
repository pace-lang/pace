use alloc::boxed::Box;
use alloc::format;
use alloc::string::{String, ToString};
use alloc::sync::Arc;
use alloc::vec;
use alloc::vec::Vec;
use core::ffi::{c_char, c_int, c_void};
use core::ptr;
use core::sync::atomic::{AtomicPtr, Ordering};

use ring::digest;
use rustls::client::UnbufferedClientConnection;
use rustls::time_provider::TimeProvider;
use rustls::unbuffered::{
    ConnectionState, EncodeError, EncryptError, InsufficientSizeError, UnbufferedStatus,
};
use rustls::{ClientConfig, RootCertStore};
use rustls_pki_types::{ServerName, UnixTime};

use crate::PaceString;

#[repr(C)]
pub struct PaceResult {
    pub is_ok: c_int,
    pub value: *mut c_void,
    pub error: *mut c_void,
}

unsafe extern "C" {
    fn pace_string_new(c_str: *const c_char) -> *mut PaceString;
    fn pace_string_from_len(ptr: *const c_char, len: usize) -> *mut PaceString;
    fn pace_net_tcp_connect(host: *mut PaceString, port: i64, timeout_ms: i64) -> PaceResult;
    fn pace_net_tcp_set_nodelay(fd: i64, enabled: i64) -> PaceResult;
    fn pace_net_wait_fd(fd: i64, write_ready: c_int, timeout_ms: i64) -> c_int;
    fn pace_net_close(fd: i64);
    fn pace_time_monotonic_ms() -> i64;
    fn pace_time_now_ms() -> i64;
    fn pace_sock_read_raw(fd: i64, buf: *mut u8, len: usize, out_wouldblock: *mut c_int) -> i64;
    fn pace_sock_write_raw(fd: i64, buf: *const u8, len: usize, out_wouldblock: *mut c_int) -> i64;
    fn pace_bytes_from_raw(data: *const u8, len: usize) -> *mut c_void;
    fn pace_bytes_len(bytes: *const c_void) -> i64;
    fn pace_bytes_data(bytes: *const c_void) -> *const u8;
}

fn pace_str_err(msg: &str) -> PaceResult {
    let mut bytes = Vec::with_capacity(msg.len() + 1);
    bytes.extend_from_slice(msg.as_bytes());
    bytes.push(0);
    let s = unsafe { pace_string_new(bytes.as_ptr() as *const c_char) };
    PaceResult {
        is_ok: 0,
        value: ptr::null_mut(),
        error: s as *mut c_void,
    }
}

fn pace_ok_ptr(val: *mut c_void) -> PaceResult {
    PaceResult {
        is_ok: 1,
        value: val,
        error: ptr::null_mut(),
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn pace_ws_accept_key(key: *mut PaceString) -> *mut PaceString {
    const GUID: &[u8] = b"258EAFA5-E914-47DA-95CA-C5AB0DC85B11";
    const B64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

    let key_bytes: &[u8] = if !key.is_null() {
        unsafe {
            let k = &*key;
            if k.data.is_null() || k.length == 0 {
                &[]
            } else {
                core::slice::from_raw_parts(k.data as *const u8, k.length)
            }
        }
    } else {
        &[]
    };

    let mut ctx = digest::Context::new(&digest::SHA1_FOR_LEGACY_USE_ONLY);
    ctx.update(key_bytes);
    ctx.update(GUID);
    let digest = ctx.finish();
    let digest = digest.as_ref();

    let mut out = [0u8; 32];
    let mut oi = 0usize;
    let mut i = 0usize;
    while i < 20 {
        let b0 = digest[i] as u32;
        let b1 = if i + 1 < 20 { digest[i + 1] as u32 } else { 0 };
        let b2 = if i + 2 < 20 { digest[i + 2] as u32 } else { 0 };
        let triple = (b0 << 16) | (b1 << 8) | b2;
        out[oi] = B64[((triple >> 18) & 0x3F) as usize];
        out[oi + 1] = B64[((triple >> 12) & 0x3F) as usize];
        out[oi + 2] = if i + 1 < 20 {
            B64[((triple >> 6) & 0x3F) as usize]
        } else {
            b'='
        };
        out[oi + 3] = if i + 2 < 20 {
            B64[(triple & 0x3F) as usize]
        } else {
            b'='
        };
        oi += 4;
        i += 3;
    }

    unsafe { pace_string_from_len(out.as_ptr() as *const c_char, oi) }
}

struct PaceTlsConn {
    fd: i64,
    conn: UnbufferedClientConnection,
    incoming: Vec<u8>,
    incoming_used: usize,
    outgoing: Vec<u8>,
    decrypted: Vec<u8>,
    decrypted_used: usize,
    closed: bool,
}

static DEFAULT_TLS_CONFIG: AtomicPtr<Arc<ClientConfig>> = AtomicPtr::new(ptr::null_mut());

#[derive(Debug)]
struct PaceTimeProvider;

impl TimeProvider for PaceTimeProvider {
    fn current_time(&self) -> Option<UnixTime> {
        let ms = unsafe { pace_time_now_ms() };
        if ms >= 0 {
            Some(UnixTime::since_unix_epoch(
                core::time::Duration::from_millis(ms as u64),
            ))
        } else {
            None
        }
    }
}

#[allow(deprecated)]
fn build_client_config() -> Result<Arc<ClientConfig>, String> {
    let cached = DEFAULT_TLS_CONFIG.load(Ordering::Acquire);
    if !cached.is_null() {
        return Ok(unsafe { (&*cached).clone() });
    }
    let mut root_store = RootCertStore::empty();
    root_store.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let cfg = ClientConfig::builder_with_details(provider, Arc::new(PaceTimeProvider))
        .with_safe_default_protocol_versions()
        .map_err(|e| format!("TLS protocol version error: {}", e))?
        .with_root_certificates(root_store)
        .with_no_client_auth();
    let boxed = Box::into_raw(Box::new(Arc::new(cfg)));
    match DEFAULT_TLS_CONFIG.compare_exchange(
        ptr::null_mut(),
        boxed,
        Ordering::AcqRel,
        Ordering::Acquire,
    ) {
        Ok(_) => Ok(unsafe { (&*boxed).clone() }),
        Err(existing) => {
            unsafe { drop(Box::from_raw(boxed)) };
            Ok(unsafe { (&*existing).clone() })
        }
    }
}

fn write_all_nonblocking(fd: i64, mut data: &[u8], deadline_ms: Option<i64>) -> Result<(), String> {
    while !data.is_empty() {
        let mut wouldblock: c_int = 0;
        let n = unsafe { pace_sock_write_raw(fd, data.as_ptr(), data.len(), &mut wouldblock) };
        if n > 0 {
            data = &data[n as usize..];
            continue;
        }
        if wouldblock != 0 {
            let rem = match deadline_ms {
                Some(dl) => {
                    let r = dl - unsafe { pace_time_monotonic_ms() };
                    if r <= 0 {
                        return Err("TLS write timed out".to_string());
                    }
                    r
                }
                None => 10_000,
            };
            let ready = unsafe { pace_net_wait_fd(fd, 1, rem) };
            if ready == 0 {
                return Err("TLS write timed out".to_string());
            }
            if ready < 0 {
                return Err("TLS write poll failed".to_string());
            }
            continue;
        }
        return Err("TLS socket write failed".to_string());
    }
    Ok(())
}

fn read_more_tls(
    fd: i64,
    incoming: &mut Vec<u8>,
    incoming_used: &mut usize,
    deadline_ms: Option<i64>,
) -> Result<bool, String> {
    if *incoming_used > 0 {
        incoming.copy_within(*incoming_used.., 0);
        let new_len = incoming.len() - *incoming_used;
        incoming.truncate(new_len);
        *incoming_used = 0;
    }

    let mut tmp = [0u8; 4096];
    loop {
        let mut wouldblock: c_int = 0;
        let n = unsafe { pace_sock_read_raw(fd, tmp.as_mut_ptr(), tmp.len(), &mut wouldblock) };
        if n > 0 {
            incoming.extend_from_slice(&tmp[..n as usize]);
            return Ok(true);
        }
        if n == 0 {
            return Ok(false);
        }
        if wouldblock != 0 {
            let rem = match deadline_ms {
                Some(dl) => {
                    let r = dl - unsafe { pace_time_monotonic_ms() };
                    if r <= 0 {
                        return Err("TLS recv timed out".to_string());
                    }
                    r
                }
                None => -1,
            };
            let ready = unsafe { pace_net_wait_fd(fd, 0, rem) };
            if ready == 0 {
                return Err("TLS recv timed out".to_string());
            }
            if ready < 0 {
                return Err("TLS recv poll failed".to_string());
            }
            continue;
        }
        return Err("TLS socket read failed".to_string());
    }
}

fn compact_incoming(incoming: &mut Vec<u8>, incoming_used: &mut usize, discard: usize) {
    if discard == 0 {
        return;
    }
    let avail = incoming.len().saturating_sub(*incoming_used);
    let step = discard.min(avail);
    *incoming_used += step;
    if *incoming_used == incoming.len() {
        incoming.clear();
        *incoming_used = 0;
    }
}

fn drive_until_traffic_or_write(
    tls: &mut PaceTlsConn,
    deadline_ms: Option<i64>,
    want_read: bool,
) -> Result<bool, String> {
    loop {
        let slice = &mut tls.incoming[tls.incoming_used..];
        let UnbufferedStatus { discard, state } = tls.conn.process_tls_records(slice);
        let state = state.map_err(|e| format!("TLS error: {}", e))?;

        enum Action {
            Continue,
            DoneReady,
            Closed,
            NeedRead,
            WriteAndContinue(usize),
            GrowOutgoing(usize),
        }

        let action = match state {
            ConnectionState::ReadTraffic(mut rt) => {
                while let Some(res) = rt.next_record() {
                    let app = res.map_err(|e| format!("TLS record error: {}", e))?;
                    tls.decrypted.extend_from_slice(app.payload);
                }
                Action::DoneReady
            }
            ConnectionState::EncodeTlsData(mut enc) => match enc.encode(&mut tls.outgoing) {
                Ok(n) => Action::WriteAndContinue(n),
                Err(EncodeError::InsufficientSize(InsufficientSizeError { required_size })) => {
                    Action::GrowOutgoing(required_size)
                }
                Err(e) => return Err(format!("TLS encode error: {}", e)),
            },
            ConnectionState::TransmitTlsData(tx) => {
                tx.done();
                if want_read && tls.decrypted_used < tls.decrypted.len() {
                    Action::DoneReady
                } else {
                    Action::Continue
                }
            }
            ConnectionState::BlockedHandshake => Action::NeedRead,
            ConnectionState::WriteTraffic(_) => {
                if want_read {
                    if tls.decrypted_used < tls.decrypted.len() {
                        Action::DoneReady
                    } else {
                        Action::NeedRead
                    }
                } else {
                    Action::DoneReady
                }
            }
            ConnectionState::Closed => Action::Closed,
            _ => Action::NeedRead,
        };

        compact_incoming(&mut tls.incoming, &mut tls.incoming_used, discard);

        match action {
            Action::Continue => {}
            Action::DoneReady => return Ok(true),
            Action::Closed => {
                tls.closed = true;
                return Ok(false);
            }
            Action::GrowOutgoing(req) => {
                tls.outgoing.resize(req.max(4096), 0);
            }
            Action::WriteAndContinue(n) => {
                write_all_nonblocking(tls.fd, &tls.outgoing[..n], deadline_ms)?;
            }
            Action::NeedRead => {
                if discard > 0 && tls.incoming_used < tls.incoming.len() {
                    continue;
                }
                if !read_more_tls(
                    tls.fd,
                    &mut tls.incoming,
                    &mut tls.incoming_used,
                    deadline_ms,
                )? {
                    if tls.decrypted_used >= tls.decrypted.len() {
                        tls.closed = true;
                        return Ok(false);
                    }
                    return Ok(true);
                }
            }
        }
    }
}

fn tls_handshake_on_fd(
    fd: i64,
    host: *mut PaceString,
    timeout_ms: i64,
) -> Result<*mut c_void, String> {
    if host.is_null() {
        return Err("Invalid TLS host".to_string());
    }
    let host_str = unsafe {
        let h = &*host;
        if h.data.is_null() || h.length == 0 {
            return Err("Invalid TLS host".to_string());
        }
        let bytes = core::slice::from_raw_parts(h.data as *const u8, h.length);
        match core::str::from_utf8(bytes) {
            Ok(s) => s.to_string(),
            Err(_) => return Err("Invalid UTF-8 in TLS host".to_string()),
        }
    };

    let deadline_ms = if timeout_ms >= 0 {
        Some(unsafe { pace_time_monotonic_ms() } + timeout_ms)
    } else {
        None
    };

    let _ = unsafe { pace_net_tcp_set_nodelay(fd, 1) };

    let server_name =
        ServerName::try_from(host_str).map_err(|_| "Invalid TLS server name".to_string())?;

    let config = build_client_config()?;

    let conn = UnbufferedClientConnection::new(config, server_name)
        .map_err(|e| format!("TLS init failed: {}", e))?;

    let mut tls = Box::new(PaceTlsConn {
        fd,
        conn,
        incoming: Vec::with_capacity(4096),
        incoming_used: 0,
        outgoing: vec![0u8; 4096],
        decrypted: Vec::new(),
        decrypted_used: 0,
        closed: false,
    });

    match drive_until_traffic_or_write(&mut tls, deadline_ms, false) {
        Ok(true) => Ok(Box::into_raw(tls) as *mut c_void),
        Ok(false) => Err("TLS handshake failed: connection closed by peer".to_string()),
        Err(e) => {
            if e.contains("timed out") {
                Err("TLS handshake timed out".to_string())
            } else {
                Err(format!("TLS connect failed: {}", e))
            }
        }
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn pace_tls_connect(
    host: *mut PaceString,
    port: i64,
    timeout_ms: i64,
) -> PaceResult {
    if host.is_null() || port <= 0 || port > 65535 {
        return pace_str_err("Invalid TLS host or port");
    }

    let tcp_res = unsafe { pace_net_tcp_connect(host, port, timeout_ms) };
    if tcp_res.is_ok == 0 {
        return tcp_res;
    }
    let fd = tcp_res.value as usize as i64;

    match tls_handshake_on_fd(fd, host, timeout_ms) {
        Ok(ptr) => pace_ok_ptr(ptr),
        Err(msg) => {
            unsafe { pace_net_close(fd) };
            pace_str_err(&msg)
        }
    }
}

/// Upgrades an existing connected TCP socket `fd` to TLS in place (StartTLS).
///
/// On error, `fd` is NOT closed so the caller's `TcpStream` retains ownership
/// and can close it cleanly without double-closing.
#[unsafe(no_mangle)]
pub extern "C" fn pace_tls_upgrade(fd: i64, host: *mut PaceString, timeout_ms: i64) -> PaceResult {
    if fd < 0 {
        return pace_str_err("Invalid socket fd for TLS upgrade");
    }
    match tls_handshake_on_fd(fd, host, timeout_ms) {
        Ok(ptr) => pace_ok_ptr(ptr),
        Err(msg) => pace_str_err(&msg),
    }
}

fn tls_send_slice(tls: &mut PaceTlsConn, payload: &[u8]) -> PaceResult {
    if payload.is_empty() {
        return pace_ok_ptr(ptr::null_mut());
    }

    let deadline_ms = Some(unsafe { pace_time_monotonic_ms() } + 10_000);
    let mut offset = 0usize;
    while offset < payload.len() {
        let chunk_end = (offset + 16384).min(payload.len());
        let chunk = &payload[offset..chunk_end];

        let slice = &mut tls.incoming[tls.incoming_used..];
        let UnbufferedStatus { discard, state } = tls.conn.process_tls_records(slice);
        let state = match state {
            Ok(s) => s,
            Err(e) => {
                compact_incoming(&mut tls.incoming, &mut tls.incoming_used, discard);
                return pace_str_err(&format!("TLS send failed: {}", e));
            }
        };

        let mut enc_len = None;
        let mut grow_to = None;
        match state {
            ConnectionState::WriteTraffic(mut wt) => match wt.encrypt(chunk, &mut tls.outgoing) {
                Ok(n) => {
                    enc_len = Some(n);
                }
                Err(EncryptError::InsufficientSize(InsufficientSizeError { required_size })) => {
                    grow_to = Some(required_size);
                }
                Err(e) => {
                    compact_incoming(&mut tls.incoming, &mut tls.incoming_used, discard);
                    return pace_str_err(&format!("TLS encrypt failed: {}", e));
                }
            },
            ConnectionState::Closed => {
                compact_incoming(&mut tls.incoming, &mut tls.incoming_used, discard);
                return pace_str_err("TLS stream closed");
            }
            _ => {
                compact_incoming(&mut tls.incoming, &mut tls.incoming_used, discard);
                if let Err(e) = drive_until_traffic_or_write(tls, deadline_ms, false) {
                    return pace_str_err(&e);
                }
                continue;
            }
        }
        compact_incoming(&mut tls.incoming, &mut tls.incoming_used, discard);

        if let Some(req) = grow_to {
            tls.outgoing.resize(req.max(4096), 0);
            continue;
        }
        if let Some(n) = enc_len {
            if let Err(e) = write_all_nonblocking(tls.fd, &tls.outgoing[..n], deadline_ms) {
                return pace_str_err(&e);
            }
            offset = chunk_end;
        }
    }

    pace_ok_ptr(offset as *mut c_void)
}

#[unsafe(no_mangle)]
pub extern "C" fn pace_tls_send(handle: i64, data: *mut PaceString) -> PaceResult {
    if handle == 0 || data.is_null() {
        return pace_str_err("Invalid TLS stream or data");
    }
    let tls = unsafe { &mut *(handle as usize as *mut PaceTlsConn) };
    let payload: &[u8] = unsafe {
        let d = &*data;
        if d.data.is_null() || d.length == 0 {
            &[]
        } else {
            core::slice::from_raw_parts(d.data as *const u8, d.length)
        }
    };
    tls_send_slice(tls, payload)
}

#[unsafe(no_mangle)]
pub extern "C" fn pace_tls_send_bytes(handle: i64, bytes: *const c_void) -> PaceResult {
    if handle == 0 {
        return pace_str_err("Invalid TLS stream");
    }
    if bytes.is_null() {
        return pace_ok_ptr(ptr::null_mut());
    }
    let tls = unsafe { &mut *(handle as usize as *mut PaceTlsConn) };
    let len = unsafe { pace_bytes_len(bytes) };
    let data = unsafe { pace_bytes_data(bytes) };
    if len <= 0 || data.is_null() {
        return pace_ok_ptr(ptr::null_mut());
    }
    let payload = unsafe { core::slice::from_raw_parts(data, len as usize) };
    tls_send_slice(tls, payload)
}

fn tls_recv_slice(handle: i64, max_bytes: i64, timeout_ms: i64, as_bytes: bool) -> PaceResult {
    if handle == 0 {
        return pace_str_err("Invalid TLS stream");
    }
    let tls = unsafe { &mut *(handle as usize as *mut PaceTlsConn) };
    let cap = if max_bytes <= 0 {
        4096
    } else {
        max_bytes as usize
    };

    if tls.decrypted_used >= tls.decrypted.len() && !tls.closed {
        let deadline_ms = if timeout_ms >= 0 {
            Some(unsafe { pace_time_monotonic_ms() } + timeout_ms)
        } else {
            None
        };
        if let Err(e) = drive_until_traffic_or_write(tls, deadline_ms, true) {
            return pace_str_err(&e);
        }
    }

    let avail = tls.decrypted.len().saturating_sub(tls.decrypted_used);
    if avail == 0 {
        if as_bytes {
            let empty = unsafe { pace_bytes_from_raw(ptr::null(), 0) };
            return pace_ok_ptr(empty);
        }
        let empty = unsafe { pace_string_new(c"".as_ptr()) };
        return pace_ok_ptr(empty as *mut c_void);
    }

    let take = cap.min(avail);
    let ptr_start = unsafe { tls.decrypted.as_ptr().add(tls.decrypted_used) };
    let out = if as_bytes {
        unsafe { pace_bytes_from_raw(ptr_start, take) }
    } else {
        unsafe { pace_string_from_len(ptr_start as *const c_char, take) as *mut c_void }
    };
    tls.decrypted_used += take;
    if tls.decrypted_used >= tls.decrypted.len() {
        tls.decrypted.clear();
        tls.decrypted_used = 0;
    }
    pace_ok_ptr(out)
}

#[unsafe(no_mangle)]
pub extern "C" fn pace_tls_recv(handle: i64, max_bytes: i64, timeout_ms: i64) -> PaceResult {
    tls_recv_slice(handle, max_bytes, timeout_ms, false)
}

#[unsafe(no_mangle)]
pub extern "C" fn pace_tls_recv_bytes(handle: i64, max_bytes: i64, timeout_ms: i64) -> PaceResult {
    tls_recv_slice(handle, max_bytes, timeout_ms, true)
}

#[unsafe(no_mangle)]
pub extern "C" fn pace_tls_set_nodelay(handle: i64, enabled: i64) -> PaceResult {
    if handle == 0 {
        return pace_str_err("Invalid TLS stream");
    }
    let tls = unsafe { &mut *(handle as usize as *mut PaceTlsConn) };
    unsafe { pace_net_tcp_set_nodelay(tls.fd, enabled) }
}

#[unsafe(no_mangle)]
pub extern "C" fn pace_tls_close(handle: i64) {
    if handle == 0 {
        return;
    }
    let mut tls = unsafe { Box::from_raw(handle as usize as *mut PaceTlsConn) };
    if !tls.closed {
        let slice = &mut tls.incoming[tls.incoming_used..];
        let UnbufferedStatus { discard, state } = tls.conn.process_tls_records(slice);
        if let Ok(ConnectionState::WriteTraffic(mut wt)) = state
            && let Ok(n) = wt.queue_close_notify(&mut tls.outgoing)
        {
            let deadline = Some(unsafe { pace_time_monotonic_ms() } + 250);
            let _ = write_all_nonblocking(tls.fd, &tls.outgoing[..n], deadline);
        }
        compact_incoming(&mut tls.incoming, &mut tls.incoming_used, discard);
    }
    unsafe { pace_net_close(tls.fd) };
}

#[unsafe(no_mangle)]
pub extern "C" fn pace_os_random_bytes(len: i64) -> PaceResult {
    if len < 0 {
        return pace_str_err("randomBytes length must be non-negative");
    }
    let n = len as usize;
    let mut buf = vec![0u8; n];
    if n > 0 {
        use ring::rand::{SecureRandom, SystemRandom};
        let rng = SystemRandom::new();
        if rng.fill(&mut buf).is_err() {
            return pace_str_err("OS CSPRNG failed to generate random bytes");
        }
    }
    let bytes_ptr = unsafe { pace_bytes_from_raw(buf.as_ptr(), buf.len()) };
    PaceResult {
        is_ok: 1,
        value: bytes_ptr,
        error: ptr::null_mut(),
    }
}
