// SPDX-License-Identifier: MIT OR Apache-2.0

//! COM, which some of Windows' shell functions need on the thread that calls
//! them.

use std::io;
use std::marker::PhantomData;
use std::ptr;

use windows_sys::Win32::System::Com::{
    COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE, CoInitializeEx, CoUninitialize,
};

/// A single-threaded apartment of the thread that made it, left when dropped.
///
/// It can't move to another thread, so it is left on the thread that entered
/// it.
#[derive(Debug)]
pub struct Apartment {
    /// Makes the type neither `Send` nor `Sync`.
    thread_bound: PhantomData<*const ()>,
}

/// Puts this thread in a single-threaded apartment with `CoInitializeEx`,
/// with OLE1 DDE disabled, as Microsoft asks of a thread that calls
/// `ShellExecuteEx`.
///
/// # Errors
///
/// Fails if the thread already is in an apartment of another kind.
pub fn enter_apartment() -> io::Result<Apartment> {
    let model = (COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE).cast_unsigned();
    // SAFETY: the first argument is reserved and must be null; the call reads
    // no other memory of ours.
    let result = unsafe { CoInitializeEx(ptr::null(), model) };
    // `S_OK` and `S_FALSE` (already in one) both need a `CoUninitialize`;
    // failures are negative.
    if result < 0 {
        return Err(io::Error::from_raw_os_error(result));
    }
    Ok(Apartment {
        thread_bound: PhantomData,
    })
}

impl Drop for Apartment {
    fn drop(&mut self) {
        // SAFETY: balances the successful `CoInitializeEx` that made `self`,
        // on the same thread, as `Apartment` isn't `Send`.
        unsafe { CoUninitialize() };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_apartment_can_be_entered_again_once_left() {
        std::thread::spawn(|| {
            drop(enter_apartment().expect("enters"));
            let first = enter_apartment().expect("enters");
            let second = enter_apartment().expect("enters twice");
            drop((second, first));
        })
        .join()
        .expect("the thread ends");
    }
}
