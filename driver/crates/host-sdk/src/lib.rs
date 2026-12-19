//! ABI and opt-in policy for the standalone local test host.
#[cfg(windows)]
pub mod control;

pub const TEST_HOST_EXPLICIT_OPT_IN: u32 = 1;
#[repr(C)]
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct DnfAutotestHostVersion {
    pub magic: u32,
    pub size: u32,
    pub host_api: u32,
    pub component: u32,
    pub config: u32,
    pub minimum_config: u32,
    pub native_api: u32,
    pub flags: u32,
}

pub const VERSION: DnfAutotestHostVersion = DnfAutotestHostVersion {
    magic: 0x3156_5053,
    size: 32,
    host_api: 0x0001_0000,
    component: 0x0001_0000,
    config: 0,
    minimum_config: 0,
    native_api: 0,
    flags: TEST_HOST_EXPLICIT_OPT_IN,
};
const _: [(); 32] = [(); std::mem::size_of::<DnfAutotestHostVersion>()];

impl DnfAutotestHostVersion {
    pub fn compatible(self) -> bool {
        self.host_api >> 16 == VERSION.host_api >> 16
            && Self {
                host_api: VERSION.host_api,
                ..self
            } == VERSION
    }
}

pub type Init = unsafe extern "C" fn(*const DnfAutotestHostVersion) -> i32;
pub type Shutdown = unsafe extern "C" fn() -> i32;

/// Keep the verified file locked until the host finishes. Check cheap gates
/// before opening the component, and never interpret a handle as a pathname.
pub fn authorize<H, F>(
    get: impl Fn(&str) -> Option<String>,
    check_pipe: impl FnOnce(usize) -> Option<H>,
    check_component: impl FnOnce() -> Option<F>,
) -> Option<(H, F)> {
    Some((authorized_control(get, check_pipe)?, check_component()?))
}

pub fn authorized_control<H>(
    get: impl Fn(&str) -> Option<String>,
    check_pipe: impl FnOnce(usize) -> Option<H>,
) -> Option<H> {
    if get("DNF_AUTOTEST_ENABLE")? != "1" || get("DNF_AUTOTEST_HOST_MODE")? != "loopback_only" {
        return None;
    }
    let raw = get("DNF_AUTOTEST_CTRL_HANDLE")?;
    if raw.starts_with('0') || !raw.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let value = raw.parse::<usize>().ok()?;
    if value == 0 || value > isize::MAX as usize {
        return None;
    }
    check_pipe(value)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layout_and_negotiation() {
        assert_eq!(std::mem::align_of::<DnfAutotestHostVersion>(), 4);
        assert_eq!(std::mem::offset_of!(DnfAutotestHostVersion, flags), 28);
        assert!(VERSION.compatible());
        let change = |host_api| DnfAutotestHostVersion {
            host_api,
            ..VERSION
        };
        assert!(change(0x10001).compatible());
        for api in [0, 0xffff, 0x20000] {
            assert!(!change(api).compatible());
        }
        for bad in [
            DnfAutotestHostVersion {
                magic: 0,
                ..VERSION
            },
            DnfAutotestHostVersion {
                size: 31,
                ..VERSION
            },
            DnfAutotestHostVersion {
                flags: 0,
                ..VERSION
            },
            DnfAutotestHostVersion {
                flags: 3,
                ..VERSION
            },
            DnfAutotestHostVersion {
                component: 0,
                ..VERSION
            },
            DnfAutotestHostVersion {
                config: 1,
                ..VERSION
            },
            DnfAutotestHostVersion {
                minimum_config: 1,
                ..VERSION
            },
            DnfAutotestHostVersion {
                native_api: 1,
                ..VERSION
            },
        ] {
            assert!(!bad.compatible());
        }
    }

    #[test]
    fn all_gates_required() {
        let allowed = |enable: &str, mode: &str, handle: &str, component: bool| {
            authorize(
                |key| {
                    Some(
                        match key {
                            "DNF_AUTOTEST_ENABLE" => enable,
                            "DNF_AUTOTEST_HOST_MODE" => mode,
                            "DNF_AUTOTEST_CTRL_HANDLE" => handle,
                            _ => unreachable!(),
                        }
                        .to_owned(),
                    )
                },
                |n| (n == 24).then_some(()),
                || component.then_some(()),
            )
            .is_some()
        };
        let mode = "loopback_only";
        assert!(allowed("1", mode, "24", true));
        assert!(!allowed("1", mode, "24", false));
        assert!(!allowed("1", "localhost", "24", true));
        assert!(!allowed("true", mode, "24", true));
        for h in [
            "",
            "0",
            "-1",
            "+24",
            "024",
            " 24",
            "0x18",
            "12",
            "18446744073709551616",
        ] {
            assert!(!allowed("1", mode, h, true));
        }
        assert!(authorize::<(), ()>(|_| None, |_| panic!(), || panic!()).is_none());
    }
}
