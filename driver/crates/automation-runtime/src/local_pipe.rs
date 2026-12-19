use std::{io, mem::size_of, ptr};
use tokio::net::windows::named_pipe::{NamedPipeServer, ServerOptions};
use windows_sys::Win32::{
    Foundation::LocalFree,
    Security::{
        Authorization::{ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1},
        SECURITY_ATTRIBUTES,
    },
};

pub(super) fn create(endpoint: &str, first: bool) -> io::Result<NamedPipeServer> {
    let local = r"\\.\pipe\";
    if !endpoint.to_ascii_lowercase().starts_with(local)
        || endpoint.len() <= local.len()
        || endpoint.contains('\0')
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Expected a local named pipe",
        ));
    }
    let sddl: Vec<_> = "D:(A;;GA;;;OW)\0".encode_utf16().collect();
    let mut descriptor = ptr::null_mut();
    // The descriptor is owned by this call. CreateNamedPipe copies it synchronously.
    unsafe {
        if ConvertStringSecurityDescriptorToSecurityDescriptorW(
            sddl.as_ptr(),
            SDDL_REVISION_1,
            &mut descriptor,
            ptr::null_mut(),
        ) == 0
        {
            return Err(io::Error::last_os_error());
        }
        let mut attributes = SECURITY_ATTRIBUTES {
            nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: descriptor,
            bInheritHandle: 0,
        };
        let pipe = ServerOptions::new()
            .reject_remote_clients(true)
            .first_pipe_instance(first)
            .create_with_security_attributes_raw(endpoint, ptr::from_mut(&mut attributes).cast());
        LocalFree(descriptor);
        pipe
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Security::{
        Authorization::ConvertSecurityDescriptorToStringSecurityDescriptorW,
        GetKernelObjectSecurity, DACL_SECURITY_INFORMATION,
    };

    #[tokio::test]
    async fn kernel_pipe_acl_is_owner_only_and_first_instance_is_exclusive() {
        let endpoint = format!(r"\\.\pipe\acl-test-{}", uuid::Uuid::new_v4());
        let first = create(&endpoint, true).unwrap();
        assert!(create(&endpoint, true).is_err());
        let next = create(&endpoint, false).unwrap();
        for pipe in [&first, &next] {
            let mut buffer = [0u32; 1024];
            let mut len = 0;
            let mut text = ptr::null_mut();
            // The descriptor comes from the live kernel object, not from our SDDL input.
            let actual = unsafe {
                assert_ne!(
                    GetKernelObjectSecurity(
                        pipe.as_raw_handle(),
                        DACL_SECURITY_INFORMATION,
                        buffer.as_mut_ptr().cast(),
                        size_of_val(&buffer) as u32,
                        &mut len,
                    ),
                    0
                );
                assert_ne!(
                    ConvertSecurityDescriptorToStringSecurityDescriptorW(
                        buffer.as_mut_ptr().cast(),
                        SDDL_REVISION_1,
                        DACL_SECURITY_INFORMATION,
                        &mut text,
                        &mut len,
                    ),
                    0
                );
                let value =
                    String::from_utf16_lossy(std::slice::from_raw_parts(text, len as usize));
                LocalFree(text.cast());
                value
            };
            let acl = actual.trim_end_matches('\0');
            assert!(matches!(acl, "D:(A;;GA;;;OW)" | "D:(A;;FA;;;OW)"), "{acl}");
        }
    }
}
