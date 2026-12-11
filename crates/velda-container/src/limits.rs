use serde::{Deserialize, Serialize};
use velda_core::memory::PAGE_SIZE;

use crate::error::ContainerError;

pub const WASM_PAGE_SIZE: usize = 65_536;
pub const MAX_WASM_MEMORY_PAGES: u32 = 256;
pub const MAX_WASM_BINARY_BYTES: usize = 4 * 1024 * 1024;
pub const MAX_TABLE_ELEMENTS: u32 = 1024;

pub const MIN_RODATA_BYTES: u32 = 4 * 1024;
pub const DEFAULT_RODATA_BYTES: u32 = 256 * 1024;
pub const MAX_RODATA_BYTES: u32 = 4 * 1024 * 1024;

pub const MIN_STACK_BYTES: u32 = 4 * 1024;
pub const DEFAULT_STACK_BYTES: u32 = 64 * 1024;
pub const MAX_STACK_BYTES: u32 = 1024 * 1024;

pub const MIN_HEAP_BYTES: u32 = 4 * 1024;
pub const DEFAULT_HEAP_BYTES: u32 = 1024 * 1024;
pub const MAX_HEAP_BYTES: u32 = 16 * 1024 * 1024;

pub const DEFAULT_LOG_BYTES: u32 = 4 * 1024;
pub const MAX_LOG_BYTES: u32 = 64 * 1024;

pub const MIN_CALL_DEPTH: u16 = 4;
pub const DEFAULT_CALL_DEPTH: u16 = 64;
pub const MAX_CALL_DEPTH: u16 = 256;

pub const MIN_FUEL_LIMIT: u64 = 1_000;
pub const DEFAULT_FUEL_LIMIT: u64 = 100_000;
pub const MAX_FUEL_LIMIT: u64 = 50_000_000;

pub const MIN_CODE_BYTES: u32 = 4 * 1024;
pub const DEFAULT_CODE_BYTES: u32 = 1024 * 1024;
pub const MAX_CODE_BYTES: u32 = 4 * 1024 * 1024;

pub const DEFAULT_ETP_CALLS: u32 = 16;
pub const MAX_ETP_CALLS: u32 = 256;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ContainerLimits {
    pub max_rodata_bytes: u32,
    pub max_stack_bytes: u32,
    pub max_heap_bytes: u32,
    #[serde(default = "default_log_bytes")]
    pub max_log_bytes: u32,
    pub max_call_depth: u16,
    pub max_fuel: u64,
    pub max_code_bytes: u32,
    #[serde(default = "default_etp_calls")]
    pub max_etp_calls: u32,
}

#[inline]
const fn default_log_bytes() -> u32 {
    DEFAULT_LOG_BYTES
}

#[inline]
const fn default_etp_calls() -> u32 {
    DEFAULT_ETP_CALLS
}

impl Default for ContainerLimits {
    #[inline]
    fn default() -> Self {
        Self {
            max_rodata_bytes: DEFAULT_RODATA_BYTES,
            max_stack_bytes: DEFAULT_STACK_BYTES,
            max_heap_bytes: DEFAULT_HEAP_BYTES,
            max_log_bytes: DEFAULT_LOG_BYTES,
            max_call_depth: DEFAULT_CALL_DEPTH,
            max_fuel: DEFAULT_FUEL_LIMIT,
            max_code_bytes: DEFAULT_CODE_BYTES,
            max_etp_calls: DEFAULT_ETP_CALLS,
        }
    }
}

impl ContainerLimits {
    pub fn validate(&self) -> Result<(), ContainerError> {
        let page = PAGE_SIZE as u32;
        if self.max_rodata_bytes < MIN_RODATA_BYTES
            || self.max_rodata_bytes > MAX_RODATA_BYTES
            || !self.max_rodata_bytes.is_multiple_of(page)
        {
            return Err(ContainerError::Config(format!(
                "max_rodata_bytes {} must be a 4096-byte multiple in {}..={}",
                self.max_rodata_bytes, MIN_RODATA_BYTES, MAX_RODATA_BYTES
            )));
        }
        if self.max_stack_bytes < MIN_STACK_BYTES
            || self.max_stack_bytes > MAX_STACK_BYTES
            || !self.max_stack_bytes.is_multiple_of(page)
        {
            return Err(ContainerError::Config(format!(
                "max_stack_bytes {} must be a 4096-byte multiple in {}..={}",
                self.max_stack_bytes, MIN_STACK_BYTES, MAX_STACK_BYTES
            )));
        }
        if self.max_heap_bytes < MIN_HEAP_BYTES
            || self.max_heap_bytes > MAX_HEAP_BYTES
            || !self.max_heap_bytes.is_multiple_of(page)
        {
            return Err(ContainerError::Config(format!(
                "max_heap_bytes {} must be a 4096-byte multiple in {}..={}",
                self.max_heap_bytes, MIN_HEAP_BYTES, MAX_HEAP_BYTES
            )));
        }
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
        if self.max_etp_calls > MAX_ETP_CALLS {
            return Err(ContainerError::Config(format!(
                "max_etp_calls {} out of bounds (0..={MAX_ETP_CALLS})",
                self.max_etp_calls
            )));
        }
        Ok(())
    }

    #[inline]
    pub const fn max_linear_pages(&self, io_exchange_bytes: usize) -> u32 {
        let total = (self.max_rodata_bytes as usize)
            .saturating_add(self.max_stack_bytes as usize)
            .saturating_add(self.max_heap_bytes as usize)
            .saturating_add(io_exchange_bytes);
        let pages = total.div_ceil(WASM_PAGE_SIZE);
        if pages > MAX_WASM_MEMORY_PAGES as usize {
            MAX_WASM_MEMORY_PAGES
        } else if pages == 0 {
            1
        } else {
            pages as u32
        }
    }

    #[inline]
    pub const fn max_value_stack_slots(&self) -> usize {
        (self.max_stack_bytes as usize) / 8
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn limits_validation() {
        let d = ContainerLimits::default();
        assert!(d.validate().is_ok());
        assert!(d.max_linear_pages(8192) >= 20);

        let bad_align = ContainerLimits {
            max_stack_bytes: 5000,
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
