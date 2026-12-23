//! Scheduling hints for audio driver threads.
//!
//! On Windows, driver threads join MMCSS (the Multimedia Class Scheduler
//! Service) under the "Pro Audio" task. That raises their scheduling priority,
//! so playback and capture are less likely to drop out under load.
//!
//! On macOS, driver threads move to the user-interactive QoS class, which is
//! the class Core Audio's own I/O threads use.
//!
//! Linux is still a no-op. It needs rtkit (or an rlimit grant), which is not
//! implemented yet (see `todo.md`).

/// Keeps the current thread registered with the OS real-time scheduler while
/// it lives. Create it on the thread that needs the boost.
///
/// On Windows the registration is reverted when the guard drops, so drop it
/// on the same thread. On macOS the QoS class stays set until the thread exits.
pub struct RealtimeGuard {
    #[cfg(target_os = "windows")]
    handle: Option<windows::Win32::Foundation::HANDLE>,
    #[cfg(target_os = "macos")]
    granted: bool,
}

impl RealtimeGuard {
    /// Asks the OS to schedule the current thread as real-time audio work.
    ///
    /// A refused request is not an error: the stream keeps running at normal
    /// priority, and [`RealtimeGuard::is_active`] reports `false`.
    pub fn enter() -> Self {
        #[cfg(target_os = "windows")]
        {
            let mut task_index = 0u32;
            // SAFETY: the task name is a static wide string, and `task_index`
            // is a valid out-pointer for the duration of the call.
            let handle = unsafe {
                windows::Win32::System::Threading::AvSetMmThreadCharacteristicsW(
                    windows::core::w!("Pro Audio"),
                    &mut task_index,
                )
            }
            .ok();
            Self { handle }
        }
        #[cfg(target_os = "macos")]
        {
            // SAFETY: this only changes the calling thread's QoS class. It
            // takes no pointers.
            let rc = unsafe { pthread_set_qos_class_self_np(QOS_CLASS_USER_INTERACTIVE, 0) };
            Self { granted: rc == 0 }
        }
        #[cfg(not(any(target_os = "windows", target_os = "macos")))]
        {
            Self {}
        }
    }

    /// Whether the OS accepted the real-time request for this thread.
    pub fn is_active(&self) -> bool {
        #[cfg(target_os = "windows")]
        {
            self.handle.is_some()
        }
        #[cfg(target_os = "macos")]
        {
            self.granted
        }
        #[cfg(not(any(target_os = "windows", target_os = "macos")))]
        {
            false
        }
    }
}

#[cfg(target_os = "windows")]
impl Drop for RealtimeGuard {
    fn drop(&mut self) {
        if let Some(handle) = self.handle.take() {
            // SAFETY: the handle came from AvSetMmThreadCharacteristicsW and is
            // reverted once, on the thread that set it.
            let _ = unsafe {
                windows::Win32::System::Threading::AvRevertMmThreadCharacteristics(handle)
            };
        }
    }
}

/// `QOS_CLASS_USER_INTERACTIVE` from `<sys/qos.h>`.
#[cfg(target_os = "macos")]
const QOS_CLASS_USER_INTERACTIVE: u32 = 0x21;

#[cfg(target_os = "macos")]
extern "C" {
    fn pthread_set_qos_class_self_np(qos_class: u32, relative_priority: i32) -> i32;
}

/// Whether this platform has a real-time boost implemented at all (test helper).
#[cfg(test)]
pub(crate) const fn boost_implemented() -> bool {
    cfg!(any(target_os = "windows", target_os = "macos"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn enter_and_drop_on_one_thread() {
        let guard = RealtimeGuard::enter();
        // Windows and macOS are expected to grant the request; other platforms
        // have no boost yet and must report false.
        assert_eq!(guard.is_active(), boost_implemented());
    }
}
