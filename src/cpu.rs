use std::path::Path;

use crate::input_budgets::{read_env_string, read_string, ReadError, CPUINFO_MAX_BYTES};

/// Hardware ISA capabilities of the target `x86_64` processor.
///
/// By default (`CpuFeatures::baseline()`), Golda emits 100% portable baseline `x86-64`
/// instructions compatible with every 64-bit x86 processor.
/// When `-native` (`CpuFeatures::detect_host()`) is passed, Golda queries the host CPU
/// (via `/proc/cpuinfo` on Linux or environment/arch capabilities) and unlocks native
/// AVX-512, AVX2, BMI1, BMI2, ABM (`popcnt`/`lzcnt`), and SSE4.2 (`crc32c`) machine instructions.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct CpuFeatures {
    pub profile_name: String,
    pub model_name: String,
    pub vendor: String,
    pub is_native: bool,

    pub sse4_2: bool,
    pub popcnt: bool,
    pub lzcnt: bool,
    pub bmi1: bool,
    pub bmi2: bool,
    pub avx2: bool,
    pub fma: bool,
    pub avx512f: bool,
    pub avx512vl: bool,
    pub avx512dq: bool,
    pub avx512bw: bool,
    pub avx512_vpopcntdq: bool,
    pub movbe: bool,
    pub adx: bool,
    pub erms: bool,
}

impl Default for CpuFeatures {
    fn default() -> Self {
        Self::baseline()
    }
}

impl CpuFeatures {
    /// Portable `x86-64` baseline (runs on any x86_64 CPU without AVX/BMI/SSE4.2).
    pub fn baseline() -> Self {
        Self {
            profile_name: "x86-64".to_string(),
            model_name: "Generic x86-64 Baseline".to_string(),
            vendor: "Generic".to_string(),
            is_native: false,
            sse4_2: false,
            popcnt: false,
            lzcnt: false,
            bmi1: false,
            bmi2: false,
            avx2: false,
            fma: false,
            avx512f: false,
            avx512vl: false,
            avx512dq: false,
            avx512bw: false,
            avx512_vpopcntdq: false,
            movbe: false,
            adx: false,
            erms: false,
        }
    }

    /// Fallible host detection used by the CLI when metadata exceeds its budget.
    pub fn try_detect_host() -> Result<Self, String> {
        let cpuinfo = match read_string(Path::new("/proc/cpuinfo"), CPUINFO_MAX_BYTES) {
            Ok(cpuinfo) => Some(cpuinfo),
            Err(ReadError::TooLarge) => {
                return Err(format!(
                    "cannot read `/proc/cpuinfo`: file exceeds the {CPUINFO_MAX_BYTES} byte limit"
                ));
            }
            Err(ReadError::Io(_)) => None,
        };
        if let Some(cpuinfo) = cpuinfo {
            return Ok(Self::from_proc_cpuinfo(&cpuinfo));
        }

        let model_name = match read_env_string("PROCESSOR_IDENTIFIER", CPUINFO_MAX_BYTES) {
            Ok(Some(model_name)) => model_name,
            Ok(None) => "Host x86_64 CPU (-native)".to_string(),
            Err(ReadError::TooLarge) => {
                return Err(format!(
                    "PROCESSOR_IDENTIFIER exceeds the {CPUINFO_MAX_BYTES} byte limit"
                ));
            }
            Err(ReadError::Io(error)) => {
                return Err(format!("cannot read PROCESSOR_IDENTIFIER: {error}"));
            }
        };
        // Safe hardware CPUID + XGETBV detection on Windows / macOS / non-procfs hosts!
        Ok(Self::from_platform_metadata(model_name))
    }

    /// Detects the exact host processor and its hardware ISA extensions (`-native`).
    /// Compatibility callers retain the historical fallback on metadata errors;
    /// CLI callers use `try_detect_host` to surface budget diagnostics.
    pub fn detect_host() -> Self {
        Self::try_detect_host().unwrap_or_else(|_| {
            Self::from_platform_metadata("Host x86_64 CPU (-native)".to_string())
        })
    }

    fn from_platform_metadata(model_name: String) -> Self {
        let vendor = if model_name.contains("Intel") {
            "GenuineIntel".to_string()
        } else if model_name.contains("AMD") {
            "AuthenticAMD".to_string()
        } else {
            "Host".to_string()
        };

        #[cfg(target_arch = "x86_64")]
        {
            return Self {
                profile_name: "native".to_string(),
                model_name,
                vendor,
                is_native: true,
                sse4_2: std::arch::is_x86_feature_detected!("sse4.2"),
                popcnt: std::arch::is_x86_feature_detected!("popcnt"),
                lzcnt: std::arch::is_x86_feature_detected!("lzcnt"),
                bmi1: std::arch::is_x86_feature_detected!("bmi1"),
                bmi2: std::arch::is_x86_feature_detected!("bmi2"),
                avx2: std::arch::is_x86_feature_detected!("avx2"),
                fma: std::arch::is_x86_feature_detected!("fma"),
                avx512f: std::arch::is_x86_feature_detected!("avx512f"),
                avx512vl: std::arch::is_x86_feature_detected!("avx512vl"),
                avx512dq: std::arch::is_x86_feature_detected!("avx512dq"),
                avx512bw: std::arch::is_x86_feature_detected!("avx512bw"),
                avx512_vpopcntdq: std::arch::is_x86_feature_detected!("avx512vpopcntdq"),
                movbe: std::arch::is_x86_feature_detected!("movbe"),
                adx: std::arch::is_x86_feature_detected!("adx"),
                erms: std::arch::is_x86_feature_detected!("ermsb"),
            };
        }

        #[cfg(not(target_arch = "x86_64"))]
        Self {
            profile_name: "native".to_string(),
            model_name,
            vendor,
            is_native: true,
            sse4_2: false,
            popcnt: false,
            lzcnt: false,
            bmi1: false,
            bmi2: false,
            avx2: false,
            fma: false,
            avx512f: false,
            avx512vl: false,
            avx512dq: false,
            avx512bw: false,
            avx512_vpopcntdq: false,
            movbe: false,
            adx: false,
            erms: false,
        }
    }

    pub fn from_proc_cpuinfo(text: &str) -> Self {
        let mut out = Self::baseline();
        out.profile_name = "native".to_string();
        out.is_native = true;

        for line in text.lines() {
            if let Some((k, v)) = line.split_once(':') {
                let key = k.trim();
                let val = v.trim();
                match key {
                    "model name" if out.model_name == "Generic x86-64 Baseline" => {
                        out.model_name = val.to_string();
                    }
                    "vendor_id" if out.vendor == "Generic" => {
                        out.vendor = val.to_string();
                    }
                    "flags" => {
                        for flag in val.split_whitespace() {
                            match flag {
                                "sse4_2" => out.sse4_2 = true,
                                "popcnt" => out.popcnt = true,
                                "abm" | "lzcnt" => out.lzcnt = true,
                                "bmi1" => out.bmi1 = true,
                                "bmi2" => out.bmi2 = true,
                                "avx2" => out.avx2 = true,
                                "fma" => out.fma = true,
                                "avx512f" => out.avx512f = true,
                                "avx512vl" => out.avx512vl = true,
                                "avx512dq" => out.avx512dq = true,
                                "avx512bw" => out.avx512bw = true,
                                "avx512_vpopcntdq" => out.avx512_vpopcntdq = true,
                                "movbe" => out.movbe = true,
                                "adx" => out.adx = true,
                                "erms" => out.erms = true,
                                _ => {}
                            }
                        }
                        break;
                    }
                    _ => {}
                }
            }
        }
        out
    }

    /// Parses an explicit `--cpu=<name>` profile (`baseline`, `native`, `x86-64-v2`, `x86-64-v3`, `x86-64-v4`, `icelake`, `zen4`).
    pub fn from_name(name: &str) -> Result<Self, String> {
        match name {
            "baseline" | "generic" | "x86-64" | "x86-64-v1" => Ok(Self::baseline()),
            "native" | "host" => Self::try_detect_host(),
            "x86-64-v2" => {
                let mut c = Self::baseline();
                c.profile_name = "x86-64-v2".to_string();
                c.model_name = "x86-64-v2 (SSE4.2 + POPCNT)".to_string();
                c.sse4_2 = true;
                c.popcnt = true;
                Ok(c)
            }
            "x86-64-v3" | "avx2" | "haswell" => {
                let mut c = Self::baseline();
                c.profile_name = "x86-64-v3".to_string();
                c.model_name = "x86-64-v3 (AVX2 + BMI1/2 + LZCNT + FMA)".to_string();
                c.sse4_2 = true;
                c.popcnt = true;
                c.lzcnt = true;
                c.bmi1 = true;
                c.bmi2 = true;
                c.avx2 = true;
                c.fma = true;
                c.movbe = true;
                Ok(c)
            }
            "x86-64-v4" | "avx512" | "skylake-avx512" | "icelake" | "zen4" => {
                let mut c = Self::from_name("x86-64-v3").unwrap();
                c.profile_name = name.to_string();
                c.model_name = format!("{name} (AVX-512 + BMI2 + SSE4.2)");
                c.avx512f = true;
                c.avx512vl = true;
                c.avx512dq = true;
                c.avx512bw = true;
                c.avx512_vpopcntdq = matches!(name, "icelake" | "zen4");
                c.adx = true;
                c.erms = true;
                Ok(c)
            }
            other => Err(format!(
                "unknown CPU profile `{other}` (expected `native`, `baseline`, `x86-64-v2`, `x86-64-v3`, `x86-64-v4`, `icelake`, or `zen4`)"
            )),
        }
    }

    pub fn has_feature(&self, feat: &str) -> bool {
        match feat {
            "sse4.2" | "sse4_2" => self.sse4_2,
            "popcnt" => self.popcnt,
            "lzcnt" | "abm" => self.lzcnt,
            "bmi1" => self.bmi1,
            "bmi2" => self.bmi2,
            "avx2" => self.avx2,
            "fma" => self.fma,
            "avx512" | "avx512f" => self.avx512f,
            "avx512vl" => self.avx512vl,
            "avx512dq" => self.avx512dq,
            "avx512bw" => self.avx512bw,
            "avx512_vpopcntdq" | "vpopcntdq" => self.avx512_vpopcntdq,
            "movbe" => self.movbe,
            "adx" => self.adx,
            "erms" => self.erms,
            _ => false,
        }
    }

    pub fn active_extensions_summary(&self) -> String {
        let mut v = Vec::new();
        if self.avx512f {
            v.push("AVX-512F");
        }
        if self.avx512vl {
            v.push("AVX-512VL");
        }
        if self.avx512_vpopcntdq {
            v.push("VPOPCNTDQ");
        }
        if self.avx2 {
            v.push("AVX2");
        }
        if self.fma {
            v.push("FMA");
        }
        if self.bmi1 {
            v.push("BMI1");
        }
        if self.bmi2 {
            v.push("BMI2");
        }
        if self.popcnt {
            v.push("POPCNT");
        }
        if self.lzcnt {
            v.push("LZCNT");
        }
        if self.sse4_2 {
            v.push("SSE4.2");
        }
        if v.is_empty() {
            "baseline SSE2".to_string()
        } else {
            v.join(", ")
        }
    }

    pub fn native() -> Self {
        Self::detect_host()
    }

    pub fn simd_width_bits(&self) -> usize {
        if self.avx512f {
            512
        } else if self.avx2 {
            256
        } else {
            128
        }
    }
}
