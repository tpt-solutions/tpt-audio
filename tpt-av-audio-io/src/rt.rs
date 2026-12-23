//! Scheduling hints for audio driver threads.
//!
//! On Windows, driver threads join MMCSS (the Multimedia Class Scheduler
//! Service) under the "Pro Audio" task. That raises their scheduling priority,
//! so playback and capture are less likely to drop out under load.
//!
//! Other platforms get a no-op. Linux needs rtkit or an rlimit grant, and
//! macOS needs a QoS class. Neither is implemented yet (see `todo.md`).

/// Keeps the current thread registered with the OS real-time scheduler while
/// it lives. Create it on the thread that needs the boost, and drop it on that
/// same thread.
pub struct RealtimeGuard {
    #[cfg(target_os = "windows")]
    handle: Option<windows::Win32::Foundation::HANDLE>,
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
        #[cfg(not(target_os = "windows"))]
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
        #[cfg(not(target_os = "windows"))]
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn enter_and_drop_on_one_thread() {
        let guard = RealtimeGuard::enter();
        #[cfg(target_os = "windows")]
        assert!(guard.is_active(), "MMCSS refused the Pro Audio task");
        #[cfg(not(target_os = "windows"))]
        assert!(!guard.is_active(), "no real-time boost is implemented here");
    }
}
