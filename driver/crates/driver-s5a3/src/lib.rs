#[cfg(any(test, all(windows, target_arch = "x86")))]
mod capture;
#[cfg(any(test, all(windows, target_arch = "x86")))]
mod driver;
#[cfg(any(test, all(windows, target_arch = "x86")))]
mod gameplay;
#[cfg(any(test, all(windows, target_arch = "x86")))]
mod sigprofile;
#[cfg(all(windows, target_arch = "x86"))]
mod native;
#[cfg(all(windows, target_arch = "x86"))]
mod backbuffer;
#[cfg(all(windows, target_arch = "x86"))]
mod plugin;
#[cfg(all(windows, target_arch = "x86"))]
mod window_thread;
