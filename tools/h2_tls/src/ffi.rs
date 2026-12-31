//! Narrow static-library C ABI. The native caller transfers an already
//! selected owned stream, never a hostname or arbitrary destination.
//! Pointers and callbacks obey the contract in h2_tls_abi.h.
use super::{failure, Client, Identity, MAX_CERT};
use std::{
    ffi::c_void,
    io::{self, Read, Write},
    panic::{catch_unwind, AssertUnwindSafe},
    ptr, slice,
};

const MAX_IO: usize = 2 * 1024 * 1024 + 16;
#[repr(C)]
#[derive(Clone, Copy)]
pub struct Callbacks {
    context: *mut c_void,
    read: Option<unsafe extern "C" fn(*mut c_void, *mut u8, usize) -> isize>,
    write: Option<unsafe extern "C" fn(*mut c_void, *const u8, usize) -> isize>,
    flush: Option<unsafe extern "C" fn(*mut c_void) -> i32>,
    current: Option<unsafe extern "C" fn(*mut c_void) -> i32>,
    close: Option<unsafe extern "C" fn(*mut c_void)>,
}
impl Callbacks {
    fn valid(self) -> bool {
        !self.context.is_null()
            && self.read.is_some()
            && self.write.is_some()
            && self.flush.is_some()
            && self.current.is_some()
            && self.close.is_some()
    }
    fn live(self) -> bool {
        self.current
            .is_some_and(|f| unsafe { f(self.context) == 1 })
    }
}
struct OwnedIo(Callbacks);
impl Drop for OwnedIo {
    fn drop(&mut self) {
        if let Some(close) = self.0.close {
            unsafe {
                close(self.0.context);
            }
        }
    }
}
impl Read for OwnedIo {
    fn read(&mut self, b: &mut [u8]) -> io::Result<usize> {
        if !self.0.live() {
            return Err(failure());
        }
        if b.is_empty() {
            return Ok(0);
        }
        let n =
            unsafe { self.0.read.ok_or_else(failure)?(self.0.context, b.as_mut_ptr(), b.len()) };
        if n < 0 || n as usize > b.len() || !self.0.live() {
            return Err(failure());
        }
        Ok(n as usize)
    }
}
impl Write for OwnedIo {
    fn write(&mut self, b: &[u8]) -> io::Result<usize> {
        if !self.0.live() {
            return Err(failure());
        }
        if b.is_empty() {
            return Ok(0);
        }
        let n = unsafe { self.0.write.ok_or_else(failure)?(self.0.context, b.as_ptr(), b.len()) };
        if n <= 0 || n as usize > b.len() || !self.0.live() {
            return Err(failure());
        }
        Ok(n as usize)
    }
    fn flush(&mut self) -> io::Result<()> {
        if !self.0.live()
            || unsafe { self.0.flush.ok_or_else(failure)?(self.0.context) } != 1
            || !self.0.live()
        {
            Err(failure())
        } else {
            Ok(())
        }
    }
}
pub struct NativeClient(Client<OwnedIo, Box<dyn Fn() -> bool>>);
fn guarded<T>(fallback: T, f: impl FnOnce() -> T) -> T {
    catch_unwind(AssertUnwindSafe(f)).unwrap_or(fallback)
}

#[no_mangle]
pub extern "C" fn h2_tls_identity_new() -> *mut Identity {
    guarded(ptr::null_mut(), || {
        Identity::new()
            .map(|id| Box::into_raw(Box::new(id)))
            .unwrap_or(ptr::null_mut())
    })
}
#[no_mangle]
pub unsafe extern "C" fn h2_tls_identity_free(identity: *mut Identity) {
    if !identity.is_null() {
        guarded((), || drop(unsafe { Box::from_raw(identity) }));
    }
}
#[no_mangle]
pub unsafe extern "C" fn h2_tls_identity_public_der(
    identity: *const Identity,
    out: *mut u8,
    capacity: usize,
) -> isize {
    guarded(-1, || {
        let Some(id) = (unsafe { identity.as_ref() }) else {
            return -1;
        };
        let der = id.public_der();
        if out.is_null() {
            return if capacity == 0 {
                der.len() as isize
            } else {
                -1
            };
        }
        if capacity < der.len() {
            return -1;
        }
        unsafe {
            ptr::copy_nonoverlapping(der.as_ptr(), out, der.len());
        }
        der.len() as isize
    })
}
#[no_mangle]
pub unsafe extern "C" fn h2_tls_identity_pin(
    identity: *const Identity,
    out: *mut u8,
    capacity: usize,
) -> i32 {
    guarded(0, || {
        let Some(id) = (unsafe { identity.as_ref() }) else {
            return 0;
        };
        if out.is_null() || capacity < 32 {
            return 0;
        }
        let pin = id.pin();
        unsafe {
            ptr::copy_nonoverlapping(pin.as_ptr(), out, pin.len());
        }
        1
    })
}

/// A non-null identity is consumed regardless of success. With a complete
/// valid callback table the I/O ownership is transferred even on failure.
#[no_mangle]
pub unsafe extern "C" fn h2_tls_client_open(
    identity: *mut Identity,
    peer_der: *const u8,
    der_len: usize,
    peer_pin: *const u8,
    pin_len: usize,
    callbacks: Callbacks,
) -> *mut NativeClient {
    guarded(ptr::null_mut(), || {
        let id = if identity.is_null() {
            None
        } else {
            Some(unsafe { *Box::from_raw(identity) })
        };
        if !callbacks.valid() {
            return ptr::null_mut();
        }
        let io = OwnedIo(callbacks);
        let Some(id) = id else {
            return ptr::null_mut();
        };
        if peer_der.is_null()
            || der_len == 0
            || der_len > MAX_CERT
            || peer_pin.is_null()
            || pin_len != 32
        {
            return ptr::null_mut();
        }
        let der = unsafe { slice::from_raw_parts(peer_der, der_len) };
        let pin: [u8; 32] = unsafe { slice::from_raw_parts(peer_pin, 32) }
            .try_into()
            .expect("exact length");
        let live: Box<dyn Fn() -> bool> = Box::new(move || callbacks.live());
        Client::open(id, der, pin, io, live)
            .map(|c| Box::into_raw(Box::new(NativeClient(c))))
            .unwrap_or(ptr::null_mut())
    })
}
fn client_op<T>(
    client: *mut NativeClient,
    failure: T,
    f: impl FnOnce(&mut NativeClient) -> T,
) -> T {
    if client.is_null() {
        return failure;
    }
    match catch_unwind(AssertUnwindSafe(|| f(unsafe { &mut *client }))) {
        Ok(v) => v,
        Err(_) => {
            guarded((), || unsafe { &mut *client }.0.retire());
            failure
        }
    }
}
#[no_mangle]
pub unsafe extern "C" fn h2_tls_client_current(client: *mut NativeClient) -> i32 {
    client_op(client, 0, |c| i32::from(c.0.is_current()))
}
#[no_mangle]
pub unsafe extern "C" fn h2_tls_client_read(
    client: *mut NativeClient,
    out: *mut u8,
    len: usize,
) -> isize {
    client_op(client, -1, |c| {
        if len == 0 {
            return 0;
        }
        if out.is_null() || len > MAX_IO {
            c.0.retire();
            return -1;
        }
        c.0.read(unsafe { slice::from_raw_parts_mut(out, len) })
            .map(|n| n as isize)
            .unwrap_or(-1)
    })
}
#[no_mangle]
pub unsafe extern "C" fn h2_tls_client_write(
    client: *mut NativeClient,
    data: *const u8,
    len: usize,
) -> isize {
    client_op(client, -1, |c| {
        if len == 0 {
            return 0;
        }
        if data.is_null() || len > MAX_IO {
            c.0.retire();
            return -1;
        }
        c.0.write(unsafe { slice::from_raw_parts(data, len) })
            .map(|n| n as isize)
            .unwrap_or(-1)
    })
}
#[no_mangle]
pub unsafe extern "C" fn h2_tls_client_flush(client: *mut NativeClient) -> i32 {
    client_op(client, 0, |c| i32::from(c.0.flush().is_ok()))
}
#[no_mangle]
pub unsafe extern "C" fn h2_tls_client_free(client: *mut NativeClient) {
    if !client.is_null() {
        guarded((), || drop(unsafe { Box::from_raw(client) }));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    unsafe extern "C" fn fail_read(_: *mut c_void, _: *mut u8, _: usize) -> isize {
        -1
    }
    unsafe extern "C" fn fail_write(_: *mut c_void, _: *const u8, _: usize) -> isize {
        -1
    }
    unsafe extern "C" fn ok(_: *mut c_void) -> i32 {
        1
    }
    unsafe extern "C" fn close(ctx: *mut c_void) {
        unsafe {
            *ctx.cast::<u32>() += 1;
        }
    }
    #[test]
    fn ffi_public_only_and_failed_open_closes_exact_io() {
        unsafe {
            let id = h2_tls_identity_new();
            assert!(!id.is_null());
            let n = h2_tls_identity_public_der(id, ptr::null_mut(), 0);
            assert!(n > 0);
            let mut der = vec![0u8; n as usize];
            assert_eq!(
                h2_tls_identity_public_der(id, der.as_mut_ptr(), der.len()),
                n
            );
            let mut pin = [0u8; 32];
            assert_eq!(h2_tls_identity_pin(id, pin.as_mut_ptr(), 32), 1);
            assert_eq!(pin, super::super::public_pin(&der));
            let mut closed = 0u32;
            let cb = Callbacks {
                context: (&mut closed as *mut u32).cast(),
                read: Some(fail_read),
                write: Some(fail_write),
                flush: Some(ok),
                current: Some(ok),
                close: Some(close),
            };
            // Same local/remote pin from the same fixture is refused before I/O,
            // while transferring and closing the exact already-owned stream.
            let c = h2_tls_client_open(id, der.as_ptr(), der.len(), pin.as_ptr(), 32, cb);
            assert!(c.is_null());
            assert_eq!(closed, 1);
            assert_eq!(h2_tls_client_current(c), 0);
            h2_tls_client_free(c);
        }
    }
}
