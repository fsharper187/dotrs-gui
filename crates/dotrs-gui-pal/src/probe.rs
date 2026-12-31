//! 非リンク監査用 `cdylib-probe` 最小ランタイムブリッジ。

/// パニックハンドラ等からプロセスを終了する最小ヘルパーです。
#[cfg(feature = "cdylib-probe")]
pub fn probe_exit(code: u32) -> ! {
    dotrs::runtime::exit_process(code)
}

/// リンク監査用 cdylib プローブが `alloc` と PAL の参照グラフを保持するためのアンカー関数です。
#[cfg(feature = "cdylib-probe")]
#[unsafe(no_mangle)]
pub extern "C" fn dotrs_gui_cdylib_probe_anchor(cap: usize) -> usize {
    let buf: alloc::vec::Vec<u8> = alloc::vec::Vec::with_capacity(cap);
    buf.capacity()
}

/// Windows cdylib リンク監査時に既定 CRT（`VCRUNTIME140.dll` 等）を引き込まない最小エントリポイントです。
#[cfg(all(target_os = "windows", feature = "cdylib-probe"))]
#[unsafe(no_mangle)]
pub extern "system" fn _DllMainCRTStartup(
    _instance: *mut core::ffi::c_void,
    _reason: u32,
    _reserved: *mut core::ffi::c_void,
) -> i32 {
    1
}

/// 単独リンクプローブ時のみ `dotrs::runtime::SystemAllocator` をグローバルアロケータとして登録します。
#[cfg(all(feature = "cdylib-probe", not(feature = "external-allocator")))]
#[global_allocator]
static PROBE_ALLOCATOR: dotrs::runtime::SystemAllocator = dotrs::runtime::SystemAllocator;

#[cfg(all(
    target_os = "windows",
    feature = "cdylib-probe",
    not(feature = "external-allocator")
))]
mod windows_crt_stubs {
    use core::ffi::c_void;

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn memcpy(
        dest: *mut c_void,
        src: *const c_void,
        n: usize,
    ) -> *mut c_void {
        unsafe {
            let d = dest as *mut u8;
            let s = src as *const u8;
            let mut i = 0usize;
            while i < n {
                *d.add(i) = *s.add(i);
                i = i.wrapping_add(1);
            }
            dest
        }
    }

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn memset(s: *mut c_void, c: i32, n: usize) -> *mut c_void {
        unsafe {
            let p = s as *mut u8;
            let mut i = 0usize;
            while i < n {
                *p.add(i) = c as u8;
                i = i.wrapping_add(1);
            }
            s
        }
    }

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn memcmp(s1: *const c_void, s2: *const c_void, n: usize) -> i32 {
        unsafe {
            let p1 = s1 as *const u8;
            let p2 = s2 as *const u8;
            let mut i = 0usize;
            while i < n {
                let a = *p1.add(i);
                let b = *p2.add(i);
                if a != b {
                    return (a as i32).saturating_sub(b as i32);
                }
                i = i.wrapping_add(1);
            }
            0
        }
    }

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn memmove(
        dest: *mut c_void,
        src: *const c_void,
        n: usize,
    ) -> *mut c_void {
        unsafe {
            let d = dest as *mut u8;
            let s = src as *const u8;
            if (d as usize) < (s as usize) {
                let mut i = 0usize;
                while i < n {
                    *d.add(i) = *s.add(i);
                    i = i.wrapping_add(1);
                }
            } else if (d as usize) > (s as usize) {
                let mut i = n;
                while i > 0 {
                    i = i.wrapping_sub(1);
                    *d.add(i) = *s.add(i);
                }
            }
            dest
        }
    }

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn strlen(s: *const core::ffi::c_char) -> usize {
        unsafe {
            let mut len = 0usize;
            while *s.add(len) != 0 {
                len = len.wrapping_add(1);
            }
            len
        }
    }

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn wcslen(s: *const u16) -> usize {
        let mut len = 0usize;
        while unsafe { core::ptr::read_volatile(s.add(len)) } != 0 {
            len = len.wrapping_add(1);
        }
        len
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn __CxxFrameHandler3() -> i32 {
        0
    }

    #[unsafe(no_mangle)]
    pub static _fltused: i32 = 0;
}

#[cfg(all(
    target_os = "linux",
    feature = "cdylib-probe",
    not(feature = "external-allocator")
))]
mod linux_eh_stubs {
    #[unsafe(no_mangle)]
    pub extern "C" fn rust_eh_personality() {}

    #[unsafe(no_mangle)]
    pub extern "C" fn _Unwind_Resume() -> ! {
        dotrs::runtime::exit_process(101)
    }
}
