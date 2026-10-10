//! Design 65 `BuildLimits`: the ceilings a recipe requests for its build.
use super::{NativeError, invalid};
use serde::{Deserialize, Serialize};

const MIB: u64 = 1024 * 1024;
const GIB: u64 = 1024 * MIB;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BuildLimits {
    pub steps: u64,
    pub processes: u64,
    pub concurrent_processes: u64,
    pub cpu_seconds: u64,
    pub elapsed_seconds: u64,
    pub memory_bytes: u64,
    pub staging_bytes: u64,
    pub log_bytes: u64,
    pub output_bytes: u64,
}

impl BuildLimits {
    /// Design 65 section 7: the largest ceiling any recipe or host may name.
    pub const MAXIMUM: Self = Self {
        steps: 256,
        processes: 1024,
        concurrent_processes: 64,
        cpu_seconds: 3600,
        elapsed_seconds: 3600,
        memory_bytes: 8 * GIB,
        staging_bytes: 4 * GIB,
        log_bytes: 16 * MIB,
        output_bytes: 4 * GIB,
    };

    pub fn fields(&self) -> [(&'static str, u64); 9] {
        [
            ("steps", self.steps),
            ("processes", self.processes),
            ("concurrent_processes", self.concurrent_processes),
            ("cpu_seconds", self.cpu_seconds),
            ("elapsed_seconds", self.elapsed_seconds),
            ("memory_bytes", self.memory_bytes),
            ("staging_bytes", self.staging_bytes),
            ("log_bytes", self.log_bytes),
            ("output_bytes", self.output_bytes),
        ]
    }

    /// Every limit is positive and within Design 65's maximum. Zero would
    /// permit no work of that kind, which no build can satisfy.
    pub fn check(&self) -> Result<(), NativeError> {
        for ((name, value), (_, maximum)) in self.fields().into_iter().zip(Self::MAXIMUM.fields()) {
            if value == 0 {
                return Err(invalid(format!("build limit {name} must be positive")));
            }
            if value > maximum {
                return Err(invalid(format!(
                    "build limit {name} is {value}; Design 65 allows at most {maximum}"
                )));
            }
        }
        if self.concurrent_processes > self.processes {
            return Err(invalid(
                "concurrent_processes cannot exceed processes".to_string(),
            ));
        }
        Ok(())
    }
}
