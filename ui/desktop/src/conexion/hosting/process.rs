use crate::comun::errores::SessionError;
use serde::{Deserialize, Serialize};

/// PID plus kernel creation time prevents acting on a reused PID.
#[derive(Clone, Serialize, Deserialize)]
pub struct ProcessIdentity {
    pub pid: u32,
    pub created: u64,
}

/// A SurrealDB program by its path: `surreal.exe`, or the server SurrealDB 4's launcher starts
/// (`surreal-db.exe`). Nothing else is ever adopted or stopped by its port.
#[cfg_attr(not(windows), allow(dead_code))]
fn is_surreal_program(path: &str) -> bool {
    let file = path.rsplit(['\\', '/']).next().unwrap_or_default().to_ascii_lowercase();
    file == "surreal.exe" || (file.starts_with("surreal-") && file.ends_with(".exe"))
}

#[cfg(test)]
mod tests {
    #[test]
    fn only_surrealdb_programs_are_recognised() {
        for path in [r"C:\Users\a\AppData\Local\SurrealDB\surreal.exe", r"C:\Users\a\.surrealdb\components\db\4.0.1\surreal-db.exe", "SURREAL.EXE"] {
            assert!(super::is_surreal_program(path), "{path}");
        }
        for path in [r"C:\Windows\notepad.exe", r"C:\bin\surrealist.exe", r"C:\surreal-db.exe.bak", ""] {
            assert!(!super::is_surreal_program(path), "{path}");
        }
    }
}

#[cfg(windows)]
mod native {
    use super::*;
    use windows_sys::Win32::{
        Foundation::{CloseHandle, FILETIME, HANDLE, WAIT_TIMEOUT},
        System::Threading::{GetProcessTimes, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE, PROCESS_TERMINATE, TerminateProcess, WaitForSingleObject},
    };

    struct Handle(HANDLE);
    impl Drop for Handle {
        fn drop(&mut self) {
            unsafe {
                CloseHandle(self.0);
            }
        }
    }

    fn open(pid: u32, terminate: bool) -> Result<Option<Handle>, SessionError> {
        let rights = PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE | if terminate { PROCESS_TERMINATE } else { 0 };
        let handle = unsafe { OpenProcess(rights, 0, pid) };
        if handle.is_null() {
            let error = std::io::Error::last_os_error();
            if error.raw_os_error() == Some(87) {
                return Ok(None);
            }
            return Err(t!("host.process_query_failed", error = error).into());
        }
        Ok(Some(Handle(handle)))
    }

    fn created(handle: &Handle) -> Result<u64, SessionError> {
        let mut times = [FILETIME { dwLowDateTime: 0, dwHighDateTime: 0 }; 4];
        let [creation, exit, kernel, user] = &mut times;
        let ok = unsafe { GetProcessTimes(handle.0, creation, exit, kernel, user) };
        if ok == 0 {
            return Err(std::io::Error::last_os_error().into());
        }
        Ok((u64::from(times[0].dwHighDateTime) << 32) | u64::from(times[0].dwLowDateTime))
    }

    /// The process is SurrealDB: only such a process is ever adopted (or stopped) by its port.
    fn is_surreal(handle: &Handle) -> bool {
        use windows_sys::Win32::System::Threading::{PROCESS_NAME_WIN32, QueryFullProcessImageNameW};
        let mut name = [0u16; 1024];
        let mut size = name.len() as u32;
        if unsafe { QueryFullProcessImageNameW(handle.0, PROCESS_NAME_WIN32, name.as_mut_ptr(), &mut size) } == 0 {
            return false;
        }
        super::is_surreal_program(&String::from_utf16_lossy(&name[..size as usize]))
    }

    impl ProcessIdentity {
        pub fn capture(pid: u32) -> Result<Self, SessionError> {
            let handle = open(pid, false)?.ok_or(t!("host.already_ended"))?;
            Ok(Self { pid, created: created(&handle)? })
        }

        pub fn is_running(&self) -> Result<bool, SessionError> {
            let Some(handle) = open(self.pid, false)? else {
                return Ok(false);
            };
            Ok(created(&handle)? == self.created && unsafe { WaitForSingleObject(handle.0, 0) } == WAIT_TIMEOUT)
        }

        /// The SurrealDB process listening on `port`, if there is one: a server this Metra did
        /// not record (an older list, a lost entry) can still be found and stopped.
        pub fn listening_on(port: u16) -> Option<Self> {
            use windows_sys::Win32::NetworkManagement::IpHelper::{GetExtendedTcpTable, MIB_TCPROW_OWNER_PID, MIB_TCPTABLE_OWNER_PID, TCP_TABLE_OWNER_PID_LISTENER};
            const AF_INET: u32 = 2;
            let mut size = 0u32;
            unsafe { GetExtendedTcpTable(std::ptr::null_mut(), &mut size, 0, AF_INET, TCP_TABLE_OWNER_PID_LISTENER, 0) };
            // u32 words keep the table aligned; a little slack in case it grew meanwhile.
            let mut buffer = vec![0u32; (size as usize).div_ceil(4) + 64];
            size = (buffer.len() * 4) as u32;
            if unsafe { GetExtendedTcpTable(buffer.as_mut_ptr().cast(), &mut size, 0, AF_INET, TCP_TABLE_OWNER_PID_LISTENER, 0) } != 0 {
                return None;
            }
            let table = buffer.as_ptr().cast::<MIB_TCPTABLE_OWNER_PID>();
            let count = unsafe { (*table).dwNumEntries } as usize;
            let rows = unsafe { std::slice::from_raw_parts(std::ptr::addr_of!((*table).table).cast::<MIB_TCPROW_OWNER_PID>(), count) };
            let pid = rows.iter().find(|row| u16::from_be((row.dwLocalPort & 0xFFFF) as u16) == port)?.dwOwningPid;
            let handle = open(pid, false).ok()??;
            is_surreal(&handle).then(|| created(&handle).ok().map(|created| Self { pid, created })).flatten()
        }

        pub fn stop(&self) -> Result<(), SessionError> {
            let Some(handle) = open(self.pid, true)? else {
                return Ok(());
            };
            if created(&handle)? != self.created {
                return Err(t!("host.pid_reused").into());
            }
            if unsafe { WaitForSingleObject(handle.0, 0) } != WAIT_TIMEOUT {
                return Ok(());
            }
            if unsafe { TerminateProcess(handle.0, 0) } == 0 {
                return Err(std::io::Error::last_os_error().into());
            }
            if unsafe { WaitForSingleObject(handle.0, 5000) } == WAIT_TIMEOUT {
                return Err(t!("host.still_stopping").into());
            }
            Ok(())
        }
    }
}

#[cfg(not(windows))]
impl ProcessIdentity {
    pub fn capture(_: u32) -> Result<Self, SessionError> {
        Err(t!("host.windows_only").into())
    }
    pub fn is_running(&self) -> Result<bool, SessionError> {
        Ok(false)
    }
    pub fn listening_on(_: u16) -> Option<Self> {
        None
    }
    pub fn stop(&self) -> Result<(), SessionError> {
        Err(t!("host.windows_only").into())
    }
}
