//! The system timer, as fine as the server needs it. The async runtime's timers (a socket
//! writer's, a delivery held for a simulated link, a probe) end when the runtime wakes from a wait
//! of whole ms, at a tick of the system timer, which on Windows comes every 15.6 ms unless a
//! process asks for finer: a state, a command or an answer could wait that long for nothing. The
//! server asks for 1 ms for as long as it runs ([`Fine`]); elsewhere the timers are that fine
//! already.

/// The system timer's period the server asks for, in ms.
#[cfg(windows)]
const PERIOD_MS: u32 = 1;

/// The system timer at its finest for as long as this lives (on Windows; nothing elsewhere).
pub(crate) struct Fine {
    #[cfg(windows)]
    raised: bool,
}

#[cfg(not(windows))]
impl Fine {
    pub(crate) fn raise() -> Fine {
        Fine {}
    }
}

#[cfg(windows)]
impl Fine {
    /// Ask for the finer timer, and that Windows honour it although the process's one window is
    /// never shown (`stop`): from Windows 11 on, a process whose windows are all hidden may be
    /// held to the default period otherwise.
    pub(crate) fn raise() -> Fine {
        use windows_sys::Win32::Media::{TIMERR_NOERROR, timeBeginPeriod};
        use windows_sys::Win32::System::Threading::{
            GetCurrentProcess, PROCESS_POWER_THROTTLING_CURRENT_VERSION,
            PROCESS_POWER_THROTTLING_IGNORE_TIMER_RESOLUTION, PROCESS_POWER_THROTTLING_STATE, ProcessPowerThrottling,
            SetProcessInformation,
        };
        let always = PROCESS_POWER_THROTTLING_STATE {
            Version: PROCESS_POWER_THROTTLING_CURRENT_VERSION,
            ControlMask: PROCESS_POWER_THROTTLING_IGNORE_TIMER_RESOLUTION,
            StateMask: 0,
        };
        // SAFETY: plain Win32 calls; the state outlives the call that reads it, and its size is
        // the one given. A Windows older than the setting refuses it, and keeps the timer anyway.
        unsafe {
            SetProcessInformation(
                GetCurrentProcess(),
                ProcessPowerThrottling,
                (&raw const always).cast(),
                size_of::<PROCESS_POWER_THROTTLING_STATE>() as u32,
            );
            let raised = timeBeginPeriod(PERIOD_MS) == TIMERR_NOERROR;
            if !raised {
                eprintln!("integra-server: the system timer stays at its default period (timeBeginPeriod refused)");
            }
            Fine { raised }
        }
    }
}

#[cfg(windows)]
impl Drop for Fine {
    fn drop(&mut self) {
        if self.raised {
            // SAFETY: undoes this process's own `timeBeginPeriod` of the same period.
            unsafe { windows_sys::Win32::Media::timeEndPeriod(PERIOD_MS) };
        }
    }
}
