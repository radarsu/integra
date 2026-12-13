//! The server's share of the machine, as a foreground program's. A launcher that runs in the
//! background (a machine agent at below-normal priority) hands its children its own low CPU,
//! memory and I/O priorities: Windows then trims the server's pages before any other program's
//! and queues its reads back behind every other disk user, so a busy disk (a build, a sync)
//! stalls the simulation for whole seconds at a time. The server claims normal priority for all
//! three when it starts; elsewhere a process keeps what it was given.

/// Claim normal CPU, memory and I/O priority for this process (on Windows; nothing elsewhere).
#[cfg(not(windows))]
pub(crate) fn claim_normal() {}

/// Claim normal CPU, memory and I/O priority for this process (on Windows; nothing elsewhere).
#[cfg(windows)]
pub(crate) fn claim_normal() {
    use windows_sys::Win32::System::Threading::{
        GetCurrentProcess, MEMORY_PRIORITY_INFORMATION, MEMORY_PRIORITY_NORMAL, NORMAL_PRIORITY_CLASS,
        ProcessMemoryPriority, SetPriorityClass, SetProcessInformation,
    };

    /// `PROCESSINFOCLASS::ProcessIoPriority`.
    const PROCESS_IO_PRIORITY: i32 = 33;
    /// `IO_PRIORITY_HINT::IoPriorityNormal`.
    const IO_PRIORITY_NORMAL: u32 = 2;

    #[link(name = "ntdll")]
    unsafe extern "system" {
        fn NtSetInformationProcess(process: isize, class: i32, information: *const u32, length: u32) -> i32;
    }

    let memory = MEMORY_PRIORITY_INFORMATION { MemoryPriority: MEMORY_PRIORITY_NORMAL };
    let io = IO_PRIORITY_NORMAL;
    // SAFETY: plain Win32 calls on this process's own pseudo-handle; each value outlives the call
    // that reads it, and its size is the one given.
    let (cpu, memory, io) = unsafe {
        let process = GetCurrentProcess();
        (
            SetPriorityClass(process, NORMAL_PRIORITY_CLASS) != 0,
            SetProcessInformation(
                process,
                ProcessMemoryPriority,
                (&raw const memory).cast(),
                size_of::<MEMORY_PRIORITY_INFORMATION>() as u32,
            ) != 0,
            NtSetInformationProcess(process as isize, PROCESS_IO_PRIORITY, &raw const io, size_of::<u32>() as u32) >= 0,
        )
    };
    if !(cpu && memory && io) {
        eprintln!(
            "integra-server: normal priority refused (cpu {cpu}, memory {memory}, io {io}): it keeps what it was started with"
        );
    }
}
