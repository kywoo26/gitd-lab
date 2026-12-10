#[cfg(not(test))]
mod imp {
    use core::ffi::{CStr, c_char, c_int, c_void};
    use core::ptr;

    use crate::{agent, sys};

    #[repr(C)]
    struct LinkMap {
        addr: usize,
        name: *const c_char,
        ld: *const c_void,
        next: *const LinkMap,
        prev: *const LinkMap,
    }

    extern "C" fn on_phdr(info: *mut libc::dl_phdr_info, _size: usize, data: *mut c_void) -> c_int {
        if !agent::is_alive() {
            return 1;
        }
        if info.is_null() {
            return 0;
        }
        // SAFETY: data points to self_fbase: usize passed from send_initial_images.
        let self_fbase = unsafe { *data.cast::<usize>() };
        // SAFETY: dl_iterate_phdr passes a valid initialized dl_phdr_info pointer.
        let (addr, name_ptr) = unsafe { ((*info).dlpi_addr, (*info).dlpi_name) };
        if self_fbase != 0 && usize::try_from(addr).unwrap_or(0) == self_fbase {
            return 0;
        }
        if name_ptr.is_null() {
            return 0;
        }
        // SAFETY: dlpi_name is a valid NUL-terminated string when non-null.
        let name = unsafe { CStr::from_ptr(name_ptr) };
        if name.to_bytes().is_empty() {
            return 0;
        }
        // SAFETY: name_ptr is NUL-terminated; non-file objects such as linux-vdso return None.
        let Some(st) = (unsafe { sys::statx_path(libc::AT_FDCWD, name_ptr, 0) }) else {
            return 0;
        };
        if st.is_reg {
            agent::send_image(st.id, name.to_bytes());
        }
        0
    }

    pub(crate) fn send_initial_images(self_symbol: *const c_void) {
        // SAFETY: All-zero initialization is valid for libc::Dl_info.
        let mut dl_info: libc::Dl_info = unsafe { core::mem::zeroed() };
        // SAFETY: self_symbol is a code address inside libspawn_tax.so and dl_info is stack-allocated.
        let mut self_fbase = if unsafe { libc::dladdr(self_symbol, &raw mut dl_info) } != 0 {
            dl_info.dli_fbase.addr()
        } else {
            0
        };
        // SAFETY: on_phdr is valid and self_fbase outlives the synchronous dl_iterate_phdr traversal.
        unsafe { libc::dl_iterate_phdr(Some(on_phdr), (&raw mut self_fbase).cast::<c_void>()) };
    }

    /// Reports a dynamically loaded shared object to the inspection agent.
    ///
    /// # Safety
    /// `handle` must be a non-null handle returned by `dlopen`, and `filename` must be non-null.
    pub(crate) unsafe fn on_dlopen(handle: *mut c_void, filename: *const c_char) {
        let mut map: *const LinkMap = ptr::null();
        // SAFETY: handle is a valid dlopen handle and RTLD_DI_LINKMAP writes a *const LinkMap.
        let rc = unsafe {
            libc::dlinfo(
                handle,
                libc::RTLD_DI_LINKMAP,
                (&raw mut map).cast::<c_void>(),
            )
        };
        let path_ptr = if rc == 0 && !map.is_null() {
            // SAFETY: dlinfo succeeded with RTLD_DI_LINKMAP so map points to a valid glibc link_map.
            let name = unsafe { (*map).name };
            // SAFETY: When non-null, name is a NUL-terminated path string.
            if !name.is_null() && unsafe { *name } != 0 {
                name
            } else {
                filename
            }
        } else {
            filename
        };
        if path_ptr.is_null() {
            return;
        }
        // SAFETY: path_ptr is either l_name or caller's non-null NUL-terminated filename.
        let path = unsafe { CStr::from_ptr(path_ptr) };
        if path.to_bytes().is_empty() {
            return;
        }
        // SAFETY: path_ptr is NUL-terminated.
        if let Some(st) = unsafe { sys::statx_path(libc::AT_FDCWD, path_ptr, 0) }
            && st.is_reg
        {
            agent::send_image(st.id, path.to_bytes());
        }
    }
}

#[cfg(not(test))]
pub(crate) use imp::{on_dlopen, send_initial_images};
