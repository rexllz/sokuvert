//! Which instructions this processor has. Every kernel has a portable version that defines its result.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Level {
    #[cfg(target_arch = "x86_64")]
    Avx512,
    #[cfg(target_arch = "x86_64")]
    Avx2,
    Portable,
}

impl Level {
    /// Every level this processor can run, fastest first.
    pub fn available() -> Vec<Self> {
        let mut all = Vec::new();
        #[cfg(target_arch = "x86_64")]
        {
            let avx2 =
                is_x86_feature_detected!("avx2") && is_x86_feature_detected!("fma") && is_x86_feature_detected!("f16c");
            if avx2
                && is_x86_feature_detected!("avx512f")
                && is_x86_feature_detected!("avx512bw")
                && is_x86_feature_detected!("avx512vl")
                && is_x86_feature_detected!("avx512dq")
                && is_x86_feature_detected!("avx512vnni")
            {
                all.push(Self::Avx512);
            }
            if avx2 {
                all.push(Self::Avx2);
            }
        }
        all.push(Self::Portable);
        all
    }

    /// Whether one instruction can look up sixteen of 32 numbers.
    pub fn looks_up_groups(self) -> bool {
        #[cfg(target_arch = "x86_64")]
        return self == Self::Avx512;
        #[cfg(not(target_arch = "x86_64"))]
        false
    }

    /// Whether only single bytes can be looked up.
    pub fn looks_up_bytes(self) -> bool {
        #[cfg(target_arch = "x86_64")]
        return self == Self::Avx2;
        #[cfg(not(target_arch = "x86_64"))]
        false
    }

    pub fn best() -> Self {
        Self::available()[0]
    }
}

/// Compiles `$body` for the chosen level, so that plain loops in it use that processor's wide registers.
macro_rules! at_level {
    ($level:expr, $body:expr) => {{
        #[cfg(target_arch = "x86_64")]
        #[target_feature(enable = "avx512f,avx512bw,avx512vl,avx512dq,avx512vnni,avx2,fma,f16c")]
        unsafe fn wide<R>(f: impl FnOnce() -> R) -> R {
            f()
        }
        #[cfg(target_arch = "x86_64")]
        #[target_feature(enable = "avx2,fma,f16c")]
        unsafe fn medium<R>(f: impl FnOnce() -> R) -> R {
            f()
        }
        match $level {
            // SAFETY: a level is only handed out after its processor features were detected.
            #[cfg(target_arch = "x86_64")]
            crate::cpu::Level::Avx512 => unsafe {
                wide(
                    #[inline(always)]
                    || $body,
                )
            },
            #[cfg(target_arch = "x86_64")]
            crate::cpu::Level::Avx2 => unsafe {
                medium(
                    #[inline(always)]
                    || $body,
                )
            },
            crate::cpu::Level::Portable => $body,
        }
    }};
}
pub(crate) use at_level;

/// One thread per processor core. A second thread on the same core has no arithmetic units of its own, so it only
/// takes time away from the first. Falls back to what the system allows where the cores cannot be told apart.
pub fn cores() -> usize {
    let allowed = std::thread::available_parallelism().map_or(1, usize::from);
    let mut siblings = std::collections::HashSet::new();
    for cpu in std::fs::read_dir("/sys/devices/system/cpu")
        .into_iter()
        .flatten()
        .flatten()
    {
        siblings.extend(std::fs::read_to_string(cpu.path().join("topology/core_cpus_list")));
    }
    match siblings.len() {
        0 => allowed,
        n => n.min(allowed),
    }
}
