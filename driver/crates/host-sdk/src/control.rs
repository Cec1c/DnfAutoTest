//! Borrow the inherited read end. The owning launcher keeps it open until
//! shutdown. Neither the host nor the DLL takes ownership of a numeric handle.
use std::{
    io::{self, Read},
    ptr::null_mut,
};
use windows_sys::Win32::{
    Foundation::{GetHandleInformation, ERROR_BROKEN_PIPE, HANDLE, HANDLE_FLAG_INHERIT},
    Storage::FileSystem::{GetFileType, ReadFile, FILE_TYPE_PIPE},
    System::Pipes::{
        GetNamedPipeClientProcessId, GetNamedPipeInfo, GetNamedPipeServerProcessId, PeekNamedPipe,
        PIPE_SERVER_END,
    },
};

pub struct Control(HANDLE);

// SAFETY: A verified Windows anonymous pipe handle is process-wide and safe to move between threads.
unsafe impl Send for Control {}

impl Control {
    /// Only a single-instance, byte-mode read end from the launching process.
    pub fn verify(raw: usize) -> Option<Self> {
        let h = raw as HANDLE;
        let (mut flags, mut mode, mut max, mut server, mut client) = (0, 0, 0, 0, 0);
        // The OS checks the opaque handle. No address supplied by the owner is dereferenced.
        unsafe {
            if GetHandleInformation(h, &mut flags) == 0
                || flags & HANDLE_FLAG_INHERIT == 0
                || GetFileType(h) != FILE_TYPE_PIPE
                || GetNamedPipeInfo(h, &mut mode, null_mut(), null_mut(), &mut max) == 0
                || mode != PIPE_SERVER_END
                || max != 1
                || GetNamedPipeServerProcessId(h, &mut server) == 0
                || GetNamedPipeClientProcessId(h, &mut client) == 0
                || server != client
                || server == 0
                || server == std::process::id()
                || PeekNamedPipe(h, null_mut(), 0, null_mut(), null_mut(), null_mut()) == 0
            {
                return None;
            }
        }
        Some(Self(h))
    }
}

impl Read for Control {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        let mut n = 0;
        // Synchronous CreatePipe read end. The buffer lives until ReadFile returns.
        if unsafe {
            ReadFile(
                self.0,
                buffer.as_mut_ptr(),
                buffer.len().min(u32::MAX as usize) as u32,
                &mut n,
                null_mut(),
            )
        } == 0
        {
            let e = io::Error::last_os_error();
            if e.raw_os_error() != Some(ERROR_BROKEN_PIPE as i32) {
                return Err(e);
            }
        }
        Ok(n as usize)
    }
}
