use serde::{Deserialize, Serialize};
use velda_core::memory::PAGE_SIZE;

use crate::error::ContainerError;

pub const WASM_PAGE_SIZE: usize = 65_536;
pub const MAX_WASM_MEMORY_PAGES: u32 = 1024;
pub const MAX_WASM_BINARY_BYTES: usize = 4 * 1024 * 1024;
pub const MAX_TABLE_ELEMENTS: u32 = 1024;

pub const MIN_MEMORY_BYTES: u32 = WASM_PAGE_SIZE as u32;
pub const DEFAULT_MEMORY_BYTES: u32 = 4 * 1024 * 1024;
pub const MAX_MEMORY_BYTES: u32 = MAX_WASM_MEMORY_PAGES * (WASM_PAGE_SIZE as u32);
pub const VALUE_STACK_BYTES: usize = 64 * 1024;
pub const VALUE_STACK_SLOTS: usize = VALUE_STACK_BYTES / 8;

pub const DEFAULT_LOG_BYTES: u32 = 4 * 1024;
pub const MAX_LOG_BYTES: u32 = 64 * 1024;

pub const MIN_CALL_DEPTH: u16 = 4;
pub const DEFAULT_CALL_DEPTH: u16 = 256;
pub const MAX_CALL_DEPTH: u16 = 256;

pub const MIN_FUEL_LIMIT: u64 = 1_000;
pub const DEFAULT_FUEL_LIMIT: u64 = 50_000_000;
pub const MAX_FUEL_LIMIT: u64 = 50_000_000;
pub const RUNTIME_MAX_FUEL: u64 = MAX_FUEL_LIMIT;
pub const RUNTIME_SLICE_FUEL: u64 = 50_000;
pub const RUNTIME_MAX_CALL_DEPTH: u16 = MAX_CALL_DEPTH;
pub const RUNTIME_MAX_CODE_BYTES: u32 = MAX_CODE_BYTES;
pub const RUNTIME_MAX_LOG_BYTES: u32 = 16 * 1024;
pub const RUNTIME_MAX_CONCURRENCY_PER_CORE: u16 = 16;
pub const RUNTIME_IDLE_TTL_MS: u64 = 60_000;

pub const MIN_CODE_BYTES: u32 = 4 * 1024;
pub const DEFAULT_CODE_BYTES: u32 = 4 * 1024 * 1024;
pub const MAX_CODE_BYTES: u32 = 4 * 1024 * 1024;

pub const MAX_ETP_CALLS: u32 = 64;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ContainerLimits {
    pub max_memory_bytes: u32,
    #[serde(default = "default_log_bytes")]
    pub max_log_bytes: u32,
    #[serde(default = "default_call_depth")]
    pub max_call_depth: u16,
    #[serde(default = "default_fuel_limit")]
    pub max_fuel: u64,
    #[serde(default = "default_code_bytes")]
    pub max_code_bytes: u32,
}

#[inline]
const fn default_log_bytes() -> u32 {
    DEFAULT_LOG_BYTES
}

#[inline]
const fn default_call_depth() -> u16 {
    DEFAULT_CALL_DEPTH
}

#[inline]
const fn default_fuel_limit() -> u64 {
    DEFAULT_FUEL_LIMIT
}

#[inline]
const fn default_code_bytes() -> u32 {
    DEFAULT_CODE_BYTES
}

impl Default for ContainerLimits {
    #[inline]
    fn default() -> Self {
        Self {
            max_memory_bytes: DEFAULT_MEMORY_BYTES,
            max_log_bytes: DEFAULT_LOG_BYTES,
            max_call_depth: DEFAULT_CALL_DEPTH,
            max_fuel: DEFAULT_FUEL_LIMIT,
            max_code_bytes: DEFAULT_CODE_BYTES,
        }
    }
}

impl ContainerLimits {
    pub fn validate(&self) -> Result<(), ContainerError> {
        let wasm_page = WASM_PAGE_SIZE as u32;
        if self.max_memory_bytes < MIN_MEMORY_BYTES
            || self.max_memory_bytes > MAX_MEMORY_BYTES
            || !self.max_memory_bytes.is_multiple_of(wasm_page)
        {
            return Err(ContainerError::Config(format!(
                "max_memory_bytes {} must be a 65536-byte multiple in {}..={}",
                self.max_memory_bytes, MIN_MEMORY_BYTES, MAX_MEMORY_BYTES
            )));
        }
        let page = PAGE_SIZE as u32;
        if self.max_log_bytes > MAX_LOG_BYTES || !self.max_log_bytes.is_multiple_of(page) {
            return Err(ContainerError::Config(format!(
                "max_log_bytes {} must be 0 or a 4096-byte multiple in 4096..={MAX_LOG_BYTES}",
                self.max_log_bytes
            )));
        }
        if self.max_call_depth < MIN_CALL_DEPTH || self.max_call_depth > MAX_CALL_DEPTH {
            return Err(ContainerError::Config(format!(
                "max_call_depth {} out of bounds ({MIN_CALL_DEPTH}..={MAX_CALL_DEPTH})",
                self.max_call_depth
            )));
        }
        if self.max_fuel < MIN_FUEL_LIMIT || self.max_fuel > MAX_FUEL_LIMIT {
            return Err(ContainerError::Config(format!(
                "max_fuel {} out of bounds ({MIN_FUEL_LIMIT}..={MAX_FUEL_LIMIT})",
                self.max_fuel
            )));
        }
        if self.max_code_bytes < MIN_CODE_BYTES
            || self.max_code_bytes > MAX_CODE_BYTES
            || !self.max_code_bytes.is_multiple_of(page)
        {
            return Err(ContainerError::Config(format!(
                "max_code_bytes {} must be a 4096-byte multiple in {}..={}",
                self.max_code_bytes, MIN_CODE_BYTES, MAX_CODE_BYTES
            )));
        }
        Ok(())
    }

    #[inline]
    pub const fn max_linear_pages(&self) -> u32 {
        let pages = (self.max_memory_bytes as usize) / WASM_PAGE_SIZE;
        if pages > MAX_WASM_MEMORY_PAGES as usize {
            MAX_WASM_MEMORY_PAGES
        } else if pages == 0 {
            1
        } else {
            pages as u32
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn limits_validation() {
        let d = ContainerLimits::default();
        assert!(d.validate().is_ok());
        assert_eq!(d.max_linear_pages(), 64);

        let bad_align = ContainerLimits {
            max_memory_bytes: 70_000,
            ..d
        };
        assert!(bad_align.validate().is_err());

        let bad_depth = ContainerLimits {
            max_call_depth: 512,
            ..d
        };
        assert!(bad_depth.validate().is_err());
    }
}
