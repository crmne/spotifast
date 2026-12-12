//! Memory given back while nobody can see the window.

/// Asks the system to take back the memory the program is not using right
/// now. On Windows that empties the working set: the pages go back to the
/// system, and come back one by one from where they were kept as the program
/// touches them again, so a window shown again is as fast as before. Other
/// systems already take back what a hidden program does not use.
pub fn trim() {
    #[cfg(windows)]
    {
        use windows_sys::Win32::System::ProcessStatus::K32EmptyWorkingSet;
        use windows_sys::Win32::System::Threading::GetCurrentProcess;
        // SAFETY: both are plain calls on the current process's own handle,
        // which needs no closing; a failure only means nothing was trimmed.
        unsafe {
            K32EmptyWorkingSet(GetCurrentProcess());
        }
    }
}
