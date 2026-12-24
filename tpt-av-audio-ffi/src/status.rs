//! Status codes, the thread-local last-error message, and the panic guard
//! that every exported function runs inside.

use std::cell::RefCell;
use std::ffi::{c_char, CStr, CString};
use std::panic::{catch_unwind, AssertUnwindSafe};

use tpt_av_audio::utils::AudioError;

/// The result of every fallible call. `Ok` is zero. Call
/// `tpt_av_last_error_message` for the detail of any other value.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TpAvStatus {
    /// The call succeeded.
    Ok = 0,
    /// A required pointer argument was null.
    NullArgument = 1,
    /// An argument was out of range or inconsistent with the handle.
    InvalidArgument = 2,
    /// A string argument was not valid UTF-8.
    InvalidUtf8 = 3,
    /// A file could not be read or written.
    Io = 4,
    /// An audio file could not be decoded.
    Decode = 5,
    /// A configuration value was rejected (channel count, sample rate, ...).
    InvalidConfig = 6,
    /// The requested format or operation is not available in this build.
    Unsupported = 7,
    /// A track, clip, or asset id does not exist.
    NotFound = 8,
    /// An internal panic was caught at the boundary. It is reported, not
    /// propagated, because unwinding into C is undefined behaviour.
    Panic = 9,
    /// Any other failure.
    Other = 10,
}

/// A failed call: the status class plus a human-readable message.
#[derive(Debug)]
pub(crate) struct Failure {
    pub status: TpAvStatus,
    pub message: String,
}

pub(crate) type Outcome = Result<(), Failure>;

pub(crate) fn fail(status: TpAvStatus, message: impl Into<String>) -> Failure {
    Failure {
        status,
        message: message.into(),
    }
}

pub(crate) fn invalid(message: impl Into<String>) -> Failure {
    fail(TpAvStatus::InvalidArgument, message)
}

pub(crate) fn null_arg(what: &str) -> Failure {
    fail(TpAvStatus::NullArgument, format!("{what} is null"))
}

impl From<AudioError> for Failure {
    fn from(error: AudioError) -> Self {
        let status = match &error {
            AudioError::Unsupported(_) => TpAvStatus::Unsupported,
            AudioError::InvalidConfig(_) => TpAvStatus::InvalidConfig,
            AudioError::Io(_) => TpAvStatus::Io,
            AudioError::Decode(_) => TpAvStatus::Decode,
            AudioError::TrackNotFound(_)
            | AudioError::ClipNotFound(_)
            | AudioError::AssetNotFound(_)
            | AudioError::DeviceNotFound(_) => TpAvStatus::NotFound,
            AudioError::InvalidEdit(_) | AudioError::BufferTooSmall { .. } => {
                TpAvStatus::InvalidArgument
            }
            AudioError::Backend(_) => TpAvStatus::Other,
        };
        Failure {
            status,
            message: error.to_string(),
        }
    }
}

thread_local! {
    static LAST_ERROR: RefCell<Option<CString>> = const { RefCell::new(None) };
}

fn store_error(message: &str) {
    // Interior NULs cannot be represented in a C string, so replace them.
    let cstring = CString::new(message.replace('\0', " ")).unwrap_or_default();
    LAST_ERROR.with(|slot| *slot.borrow_mut() = Some(cstring));
}

/// Runs an exported function's body, converting its outcome to a status.
///
/// A successful call clears the thread's last error. Nothing on the success
/// path allocates, so the real-time render call stays allocation-free.
pub(crate) fn guard(body: impl FnOnce() -> Outcome) -> TpAvStatus {
    match catch_unwind(AssertUnwindSafe(body)) {
        Ok(Ok(())) => {
            LAST_ERROR.with(|slot| {
                slot.borrow_mut().take();
            });
            TpAvStatus::Ok
        }
        Ok(Err(failure)) => {
            store_error(&failure.message);
            failure.status
        }
        Err(_) => {
            store_error("internal panic in tpt-av-audio-ffi (details on stderr)");
            TpAvStatus::Panic
        }
    }
}

/// Returns the message for the most recent failed call on this thread, or
/// null when the last call succeeded.
///
/// The pointer stays valid until the next `tpt_av_*` call on this thread.
/// Copy the string if you need it longer.
#[no_mangle]
pub extern "C" fn tpt_av_last_error_message() -> *const c_char {
    LAST_ERROR.with(|slot| match slot.borrow().as_ref() {
        Some(message) => message.as_ptr(),
        None => std::ptr::null(),
    })
}

/// Fails with `NullArgument` when `out` is null. Call this before creating a
/// handle so a failed call never leaks one.
pub(crate) fn check_out<T>(out: *mut T, what: &str) -> Outcome {
    if out.is_null() {
        Err(null_arg(what))
    } else {
        Ok(())
    }
}

/// Reads a NUL-terminated UTF-8 string argument.
///
/// # Safety
///
/// `p` must be null or point to a NUL-terminated string that stays valid for
/// the returned borrow.
pub(crate) unsafe fn str_arg<'a>(p: *const c_char, what: &str) -> Result<&'a str, Failure> {
    if p.is_null() {
        return Err(null_arg(what));
    }
    // SAFETY: the caller guarantees a valid NUL-terminated string (see above).
    let c = unsafe { CStr::from_ptr(p) };
    c.to_str().map_err(|_| {
        fail(
            TpAvStatus::InvalidUtf8,
            format!("{what} is not valid UTF-8"),
        )
    })
}

/// Moves a value to the heap and returns the raw handle for C.
pub(crate) fn into_handle<T>(value: T) -> *mut T {
    Box::into_raw(Box::new(value))
}

/// Frees a handle created by [`into_handle`]. Null is a no-op.
///
/// # Safety
///
/// `p` must be null or a handle from [`into_handle`] that has not been freed.
pub(crate) unsafe fn free_handle<T>(p: *mut T) {
    if !p.is_null() {
        // SAFETY: `p` came from `Box::into_raw` and is freed exactly once.
        drop(unsafe { Box::from_raw(p) });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn guard_turns_a_panic_into_a_status_not_an_unwind() {
        let status = guard(|| panic!("boom"));
        assert_eq!(status, TpAvStatus::Panic);
        assert!(!tpt_av_last_error_message().is_null());
    }

    #[test]
    fn audio_errors_map_to_their_status_classes() {
        let map = |e: AudioError| Failure::from(e).status;
        assert_eq!(map(AudioError::AssetNotFound(1)), TpAvStatus::NotFound);
        assert_eq!(
            map(AudioError::InvalidEdit("x".into())),
            TpAvStatus::InvalidArgument
        );
        assert_eq!(map(AudioError::Decode("x".into())), TpAvStatus::Decode);
        assert_eq!(map(AudioError::Backend("x".into())), TpAvStatus::Other);
    }
}
