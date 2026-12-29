#![no_std]
#![allow(clippy::not_unsafe_ptr_arg_deref)]
#![cfg_attr(feature = "system-alloc", allow(unused_crate_dependencies))]

extern crate alloc;

mod compress;
mod crypto;
mod tls;

use alloc::alloc::{Layout, dealloc, handle_alloc_error};
use core::ffi::{c_char, c_double, c_int, c_longlong, c_void};
use core::sync::atomic::{AtomicUsize, Ordering};
#[cfg(not(feature = "system-alloc"))]
use mimalloc::MiMalloc;

#[cfg(not(feature = "system-alloc"))]
#[global_allocator]
static GLOBAL: MiMalloc = MiMalloc;

#[cfg(feature = "system-alloc")]
struct SystemAlloc;

#[cfg(feature = "system-alloc")]
unsafe impl core::alloc::GlobalAlloc for SystemAlloc {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let align = layout.align().max(core::mem::size_of::<*mut c_void>());
        let size = layout.size().max(1);
        #[cfg(unix)]
        {
            unsafe extern "C" {
                fn posix_memalign(memptr: *mut *mut c_void, alignment: usize, size: usize)
                -> c_int;
            }
            let mut ptr: *mut c_void = core::ptr::null_mut();
            let rc = unsafe { posix_memalign(&mut ptr, align, size) };
            if rc == 0 {
                ptr as *mut u8
            } else {
                core::ptr::null_mut()
            }
        }
        #[cfg(windows)]
        {
            unsafe extern "C" {
                fn _aligned_malloc(size: usize, alignment: usize) -> *mut c_void;
            }
            unsafe { _aligned_malloc(size, align) as *mut u8 }
        }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, _layout: Layout) {
        if ptr.is_null() {
            return;
        }
        #[cfg(unix)]
        {
            unsafe extern "C" {
                fn free(ptr: *mut c_void);
            }
            unsafe { free(ptr as *mut c_void) };
        }
        #[cfg(windows)]
        {
            unsafe extern "C" {
                fn _aligned_free(memblock: *mut c_void);
            }
            unsafe { _aligned_free(ptr as *mut c_void) };
        }
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        let align = layout.align().max(core::mem::size_of::<*mut c_void>());
        let size = new_size.max(1);
        #[cfg(unix)]
        {
            if align <= core::mem::size_of::<usize>() * 2 {
                unsafe extern "C" {
                    fn realloc(ptr: *mut c_void, size: usize) -> *mut c_void;
                }
                unsafe { realloc(ptr as *mut c_void, size) as *mut u8 }
            } else {
                let new_layout = match Layout::from_size_align(size, align) {
                    Ok(l) => l,
                    Err(_) => return core::ptr::null_mut(),
                };
                let new_ptr = unsafe { self.alloc(new_layout) };
                if !new_ptr.is_null() && !ptr.is_null() {
                    let copy_len = layout.size().min(new_size);
                    unsafe {
                        core::ptr::copy_nonoverlapping(ptr, new_ptr, copy_len);
                        self.dealloc(ptr, layout);
                    }
                }
                new_ptr
            }
        }
        #[cfg(windows)]
        {
            unsafe extern "C" {
                fn _aligned_realloc(
                    memblock: *mut c_void,
                    size: usize,
                    alignment: usize,
                ) -> *mut c_void;
            }
            unsafe { _aligned_realloc(ptr as *mut c_void, size, align) as *mut u8 }
        }
    }
}

#[cfg(feature = "system-alloc")]
#[global_allocator]
static GLOBAL: SystemAlloc = SystemAlloc;

unsafe extern "C" {
    fn pace_rt_printf(format: *const c_char, ...) -> c_int;
    fn pace_rt_eprintf(format: *const c_char, ...) -> c_int;
    fn strlen(s: *const c_char) -> usize;
    fn abort() -> !;
    fn memcpy(dest: *mut c_void, src: *const c_void, n: usize) -> *mut c_void;
    fn memcmp(s1: *const c_void, s2: *const c_void, n: usize) -> c_int;
}

#[cfg(not(test))]
#[panic_handler]
fn panic(_info: &core::panic::PanicInfo) -> ! {
    unsafe {
        pace_rt_eprintf(c"Rust panic!\n".as_ptr());
        abort();
    }
}

#[cfg(not(test))]
#[unsafe(no_mangle)]
pub extern "C" fn rust_eh_personality() {}

#[repr(C)]
pub struct ArcHeader {
    pub ref_count: AtomicUsize,
    pub weak_count: AtomicUsize,
    pub size: usize,
    pub deinit: Option<unsafe extern "C" fn(*mut c_void)>,
}

unsafe extern "C" {
    fn pace_panic_try_longjmp(msg: *const c_char);
}

#[unsafe(no_mangle)]
pub extern "C" fn pace_panic(msg: *const c_char) -> ! {
    unsafe {
        pace_panic_try_longjmp(msg);
        pace_rt_eprintf(c"Fatal error: %s\n".as_ptr(), msg);
        abort();
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn pace_panic_str(msg: *mut PaceString) -> ! {
    unsafe {
        let msg_ptr = if msg.is_null() || (*msg).data.is_null() {
            c"panic".as_ptr()
        } else {
            (*msg).data
        };
        pace_panic_try_longjmp(msg_ptr);
        if msg.is_null() || (*msg).data.is_null() {
            pace_rt_eprintf(c"Fatal error: panic\n".as_ptr());
        } else {
            pace_rt_eprintf(
                c"Fatal error: %.*s\n".as_ptr(),
                (*msg).length as c_int,
                (*msg).data,
            );
        }
        abort();
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn pace_assert(cond: c_int, msg: *mut PaceString) {
    if cond == 0 {
        unsafe {
            if msg.is_null() {
                pace_rt_eprintf(c"Assertion failed\n".as_ptr());
            } else {
                pace_rt_eprintf(
                    c"Assertion failed: %.*s\n".as_ptr(),
                    (*msg).length as c_int,
                    (*msg).data,
                );
            }
            abort();
        }
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn pace_alloc(
    size: usize,
    deinit: Option<unsafe extern "C" fn(*mut c_void)>,
) -> *mut c_void {
    let header_size = core::mem::size_of::<ArcHeader>();
    let total_size = header_size.checked_add(size).unwrap_or_else(|| {
        pace_panic(c"Allocation size overflow".as_ptr());
    });

    let layout = Layout::from_size_align(total_size, core::mem::align_of::<ArcHeader>())
        .unwrap_or_else(|_| {
            pace_panic(c"Invalid allocation layout".as_ptr());
        });

    unsafe {
        let ptr = alloc::alloc::alloc(layout);
        if ptr.is_null() {
            handle_alloc_error(layout);
        }

        let header = ptr as *mut ArcHeader;
        core::ptr::write(
            header,
            ArcHeader {
                ref_count: AtomicUsize::new(1),
                weak_count: AtomicUsize::new(1),
                size,
                deinit,
            },
        );

        let payload = ptr.add(header_size);
        if size > 0 {
            core::ptr::write_bytes(payload, 0, size);
        }
        payload as *mut c_void
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn pace_retain(obj: *mut c_void) {
    if obj.is_null() {
        return;
    }

    unsafe {
        let header_ptr = (obj as *mut u8).sub(core::mem::size_of::<ArcHeader>()) as *mut ArcHeader;
        if (*header_ptr).ref_count.load(Ordering::Relaxed) == usize::MAX {
            return;
        }
        (*header_ptr).ref_count.fetch_add(1, Ordering::Relaxed);
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn pace_release(obj: *mut c_void) {
    if obj.is_null() {
        return;
    }

    unsafe {
        let header_ptr = (obj as *mut u8).sub(core::mem::size_of::<ArcHeader>()) as *mut ArcHeader;
        if (*header_ptr).ref_count.load(Ordering::Relaxed) == usize::MAX {
            return;
        }
        if (*header_ptr).ref_count.fetch_sub(1, Ordering::Release) != 1 {
            return;
        }
    }
    pace_release_slow(obj);
}

#[unsafe(no_mangle)]
pub extern "C" fn pace_release_slow(obj: *mut c_void) {
    if obj.is_null() {
        return;
    }
    unsafe {
        let header_ptr = (obj as *mut u8).sub(core::mem::size_of::<ArcHeader>()) as *mut ArcHeader;
        core::sync::atomic::fence(Ordering::Acquire);

        if let Some(deinit) = (*header_ptr).deinit {
            deinit(obj);
        }

        if (*header_ptr).weak_count.fetch_sub(1, Ordering::AcqRel) == 1 {
            let total_size = core::mem::size_of::<ArcHeader>() + (*header_ptr).size;
            let layout =
                Layout::from_size_align(total_size, core::mem::align_of::<ArcHeader>()).unwrap();
            dealloc(header_ptr as *mut u8, layout);
        }
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn pace_weak_retain(obj: *mut c_void) {
    if obj.is_null() {
        return;
    }
    unsafe {
        let header_ptr = (obj as *mut u8).sub(core::mem::size_of::<ArcHeader>()) as *mut ArcHeader;
        if (*header_ptr).ref_count.load(Ordering::Relaxed) == usize::MAX {
            return;
        }
        (*header_ptr).weak_count.fetch_add(1, Ordering::Relaxed);
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn pace_weak_downgrade(obj: *mut c_void) -> *mut c_void {
    pace_weak_retain(obj);
    obj
}

#[unsafe(no_mangle)]
pub extern "C" fn pace_weak_release(obj: *mut c_void) {
    if obj.is_null() {
        return;
    }
    unsafe {
        let header_ptr = (obj as *mut u8).sub(core::mem::size_of::<ArcHeader>()) as *mut ArcHeader;
        if (*header_ptr).ref_count.load(Ordering::Relaxed) == usize::MAX {
            return;
        }
        if (*header_ptr).weak_count.fetch_sub(1, Ordering::AcqRel) == 1 {
            let total_size = core::mem::size_of::<ArcHeader>() + (*header_ptr).size;
            let layout =
                Layout::from_size_align(total_size, core::mem::align_of::<ArcHeader>()).unwrap();
            dealloc(header_ptr as *mut u8, layout);
        }
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn pace_weak_upgrade(obj: *mut c_void) -> *mut c_void {
    if obj.is_null() {
        return core::ptr::null_mut();
    }
    unsafe {
        let header_ptr = (obj as *mut u8).sub(core::mem::size_of::<ArcHeader>()) as *mut ArcHeader;
        let mut c = (*header_ptr).ref_count.load(Ordering::Relaxed);
        loop {
            if c == 0 {
                return core::ptr::null_mut();
            }
            if c == usize::MAX {
                return obj;
            }
            match (*header_ptr).ref_count.compare_exchange_weak(
                c,
                c + 1,
                Ordering::Acquire,
                Ordering::Relaxed,
            ) {
                Ok(_) => return obj,
                Err(actual) => c = actual,
            }
        }
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn pace_print_int_raw(val: c_longlong) {
    unsafe {
        pace_rt_printf(c"%lld".as_ptr(), val);
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn pace_print_int(val: c_longlong) {
    unsafe {
        pace_rt_printf(c"%lld\n".as_ptr(), val);
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn pace_print_float_raw(val: c_double) {
    unsafe {
        pace_rt_printf(c"%f".as_ptr(), val);
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn pace_print_float(val: c_double) {
    unsafe {
        pace_rt_printf(c"%f\n".as_ptr(), val);
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn pace_print_bool_raw(val: c_int) {
    if val != 0 {
        unsafe {
            pace_rt_printf(c"true".as_ptr());
        }
    } else {
        unsafe {
            pace_rt_printf(c"false".as_ptr());
        }
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn pace_print_bool(val: c_int) {
    if val != 0 {
        unsafe {
            pace_rt_printf(c"true\n".as_ptr());
        }
    } else {
        unsafe {
            pace_rt_printf(c"false\n".as_ptr());
        }
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn pace_println() {
    unsafe {
        pace_rt_printf(c"\n".as_ptr());
    }
}

#[repr(C)]
pub struct PaceString {
    pub data: *mut c_char,
    pub length: usize,
}

#[repr(C)]
struct StaticPaceString {
    header: ArcHeader,
    string: PaceString,
}

unsafe impl Sync for StaticPaceString {}

static EMPTY_STR_BYTES: [u8; 1] = [0];
static EMPTY_PACE_STRING: StaticPaceString = StaticPaceString {
    header: ArcHeader {
        ref_count: AtomicUsize::new(usize::MAX),
        weak_count: AtomicUsize::new(1),
        size: 0,
        deinit: None,
    },
    string: PaceString {
        data: EMPTY_STR_BYTES.as_ptr() as *mut c_char,
        length: 0,
    },
};

const fn make_ascii_bytes() -> [[u8; 2]; 128] {
    let mut table = [[0u8; 2]; 128];
    let mut i = 0;
    while i < 128 {
        table[i][0] = i as u8;
        table[i][1] = 0;
        i += 1;
    }
    table
}

static ASCII_STR_BYTES: [[u8; 2]; 128] = make_ascii_bytes();

const fn make_ascii_strings() -> [StaticPaceString; 128] {
    #[allow(clippy::declare_interior_mutable_const)]
    const INIT: StaticPaceString = StaticPaceString {
        header: ArcHeader {
            ref_count: AtomicUsize::new(usize::MAX),
            weak_count: AtomicUsize::new(1),
            size: 0,
            deinit: None,
        },
        string: PaceString {
            data: core::ptr::null_mut(),
            length: 1,
        },
    };
    let mut table = [INIT; 128];
    let mut i = 0;
    while i < 128 {
        table[i].string.data = ASCII_STR_BYTES[i].as_ptr() as *mut c_char;
        i += 1;
    }
    table
}

static ASCII_PACE_STRINGS: [StaticPaceString; 128] = make_ascii_strings();

fn pace_alloc_uninit(
    size: usize,
    deinit: Option<unsafe extern "C" fn(*mut c_void)>,
) -> *mut c_void {
    let header_size = core::mem::size_of::<ArcHeader>();
    let total_size = header_size.checked_add(size).unwrap_or_else(|| {
        pace_panic(c"Allocation size overflow".as_ptr());
    });

    let layout = Layout::from_size_align(total_size, core::mem::align_of::<ArcHeader>())
        .unwrap_or_else(|_| {
            pace_panic(c"Invalid allocation layout".as_ptr());
        });

    unsafe {
        let ptr = alloc::alloc::alloc(layout);
        if ptr.is_null() {
            handle_alloc_error(layout);
        }

        let header = ptr as *mut ArcHeader;
        core::ptr::write(
            header,
            ArcHeader {
                ref_count: AtomicUsize::new(1),
                weak_count: AtomicUsize::new(1),
                size,
                deinit,
            },
        );

        ptr.add(header_size) as *mut c_void
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn pace_string_alloc(len: usize) -> *mut PaceString {
    unsafe {
        let total = core::mem::size_of::<PaceString>() + len + 1;
        let obj_ptr = pace_alloc_uninit(total, None) as *mut PaceString;
        let data_ptr = (obj_ptr as *mut u8).add(core::mem::size_of::<PaceString>()) as *mut c_char;
        *data_ptr.add(len) = 0;
        (*obj_ptr).data = data_ptr;
        (*obj_ptr).length = len;
        obj_ptr
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn pace_string_from_len(ptr: *const c_char, len: usize) -> *mut PaceString {
    if len == 0 {
        return core::ptr::addr_of!(EMPTY_PACE_STRING.string) as *mut PaceString;
    }
    if len == 1 && !ptr.is_null() {
        let b = unsafe { *(ptr as *const u8) };
        if b < 128 {
            return core::ptr::addr_of!(ASCII_PACE_STRINGS[b as usize].string) as *mut PaceString;
        }
    }
    unsafe {
        let obj_ptr = pace_string_alloc(len);
        if !ptr.is_null() {
            memcpy((*obj_ptr).data as *mut c_void, ptr as *const c_void, len);
        }
        obj_ptr
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn pace_string_new(c_str: *const c_char) -> *mut PaceString {
    if c_str.is_null() {
        return pace_string_from_len(core::ptr::null(), 0);
    }
    unsafe {
        let len = strlen(c_str);
        pace_string_from_len(c_str, len)
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn pace_print_string_raw(val: *mut PaceString) {
    if val.is_null() {
        unsafe {
            pace_rt_printf(c"null".as_ptr());
        }
        return;
    }
    unsafe {
        pace_rt_printf(c"%.*s".as_ptr(), (*val).length as c_int, (*val).data);
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn pace_print_string(val: *mut PaceString) {
    if val.is_null() {
        unsafe {
            pace_rt_printf(c"null\n".as_ptr());
        }
        return;
    }
    unsafe {
        pace_rt_printf(c"%.*s\n".as_ptr(), (*val).length as c_int, (*val).data);
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn pace_string_equals(a: *const PaceString, b: *const PaceString) -> c_int {
    if a == b {
        return 1;
    }
    if a.is_null() || b.is_null() {
        return 0;
    }
    unsafe {
        if (*a).length != (*b).length {
            return 0;
        }
        if (*a).length == 0 {
            return 1;
        }
        if (*a).data.is_null() || (*b).data.is_null() {
            return if (*a).data == (*b).data { 1 } else { 0 };
        }
        let res = memcmp(
            (*a).data as *const c_void,
            (*b).data as *const c_void,
            (*a).length,
        );
        if res == 0 { 1 } else { 0 }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::sync::atomic::AtomicUsize;

    static ARC_DEINIT_COUNT: AtomicUsize = AtomicUsize::new(0);
    static WEAK_DEINIT_COUNT: AtomicUsize = AtomicUsize::new(0);

    extern "C" fn test_arc_deinit(_ptr: *mut c_void) {
        ARC_DEINIT_COUNT.fetch_add(1, Ordering::SeqCst);
    }

    extern "C" fn test_weak_deinit(_ptr: *mut c_void) {
        WEAK_DEINIT_COUNT.fetch_add(1, Ordering::SeqCst);
    }

    #[test]
    fn test_arc_alloc_retain_release_and_deinit() {
        let before = ARC_DEINIT_COUNT.load(Ordering::SeqCst);
        let obj = pace_alloc(16, Some(test_arc_deinit));
        assert!(!obj.is_null());
        pace_retain(obj);
        pace_release(obj);
        assert_eq!(ARC_DEINIT_COUNT.load(Ordering::SeqCst), before);
        pace_release(obj);
        assert_eq!(ARC_DEINIT_COUNT.load(Ordering::SeqCst), before + 1);
    }

    #[test]
    fn test_string_new_and_binary_safe_equals() {
        let s1 = pace_string_new(c"hello".as_ptr());
        let s2 = pace_string_from_len(c"hello".as_ptr(), 5);
        assert_eq!(pace_string_equals(s1, s2), 1);

        let b1 = pace_string_from_len(b"a\0b".as_ptr() as *const c_char, 3);
        let b2 = pace_string_from_len(b"a\0c".as_ptr() as *const c_char, 3);
        assert_eq!(pace_string_equals(b1, b2), 0);

        pace_release(s1 as *mut c_void);
        pace_release(s2 as *mut c_void);
        pace_release(b1 as *mut c_void);
        pace_release(b2 as *mut c_void);
    }

    #[test]
    fn test_weak_retain_upgrade_and_release() {
        let before = WEAK_DEINIT_COUNT.load(Ordering::SeqCst);
        let obj = pace_alloc(16, Some(test_weak_deinit));
        let w = pace_weak_downgrade(obj);
        assert_eq!(w, obj);

        let up1 = pace_weak_upgrade(w);
        assert_eq!(up1, obj);
        pace_release(up1);
        assert_eq!(WEAK_DEINIT_COUNT.load(Ordering::SeqCst), before);

        // Drop last strong ref -> deinit runs, weak upgrade now returns null
        pace_release(obj);
        assert_eq!(WEAK_DEINIT_COUNT.load(Ordering::SeqCst), before + 1);
        assert!(pace_weak_upgrade(w).is_null());

        pace_weak_release(w);
    }
}
