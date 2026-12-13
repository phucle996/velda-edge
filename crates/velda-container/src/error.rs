use thiserror::Error;

#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum ContainerError {
    #[error("container config error: {0}")]
    Config(String),
    #[error("wasm decode error at offset {offset}: {detail}")]
    Decode { offset: usize, detail: String },
    #[error("wasm validation error: {0}")]
    Validation(String),
    #[error("container memory allocation failed: {0}")]
    Memory(String),
    #[error("native codegen error: {0}")]
    Codegen(String),
    #[error("container trap: {0}")]
    Trap(#[from] ContainerTrap),
}

#[derive(Debug, Error, Clone, Copy, PartialEq, Eq)]
pub enum ContainerTrap {
    #[error("out of fuel (func={func_idx}, pc={pc})")]
    OutOfFuel { func_idx: u32, pc: u32 },
    #[error("out of bounds memory access at {addr}+{width} (mem_len={mem_len}, func={func_idx})")]
    OutOfBoundsMemory {
        addr: u64,
        width: u32,
        mem_len: u32,
        func_idx: u32,
    },
    #[error("write to read-only rodata at {addr} (rodata_end={rodata_end}, func={func_idx})")]
    ReadOnlyMemoryWrite {
        addr: u32,
        rodata_end: u32,
        func_idx: u32,
    },
    #[error("integer divide by zero (func={func_idx})")]
    IntegerDivideByZero { func_idx: u32 },
    #[error("integer overflow (func={func_idx})")]
    IntegerOverflow { func_idx: u32 },
    #[error("invalid conversion to integer (func={func_idx})")]
    InvalidConversionToInteger { func_idx: u32 },
    #[error("unreachable executed (func={func_idx}, pc={pc})")]
    Unreachable { func_idx: u32, pc: u32 },
    #[error("call depth exceeded ({depth} > {limit})")]
    CallDepthExceeded { depth: u16, limit: u16 },
    #[error("value stack overflow (func={func_idx})")]
    StackOverflow { func_idx: u32 },
    #[error("indirect call target {elem_idx} is undefined (func={func_idx})")]
    IndirectCallUndefined { elem_idx: u32, func_idx: u32 },
    #[error("indirect call signature mismatch (func={func_idx})")]
    IndirectCallTypeMismatch { func_idx: u32 },
    #[error("hostcall trapped with code {code}")]
    HostTrap { code: i32 },
    #[error(
        "out of memory: container requested {requested_bytes} bytes (current={current_bytes}, limit={limit_bytes}, func={func_idx})"
    )]
    OutOfMemory {
        current_bytes: u32,
        requested_bytes: u64,
        limit_bytes: u32,
        func_idx: u32,
    },
}

impl ContainerTrap {
    #[inline]
    pub const fn kind_id(self) -> u8 {
        match self {
            Self::OutOfFuel { .. } => 1,
            Self::OutOfBoundsMemory { .. } => 2,
            Self::ReadOnlyMemoryWrite { .. } => 3,
            Self::IntegerDivideByZero { .. } => 4,
            Self::IntegerOverflow { .. } => 5,
            Self::InvalidConversionToInteger { .. } => 6,
            Self::Unreachable { .. } => 7,
            Self::CallDepthExceeded { .. } => 8,
            Self::StackOverflow { .. } => 9,
            Self::IndirectCallUndefined { .. } => 10,
            Self::IndirectCallTypeMismatch { .. } => 11,
            Self::HostTrap { .. } => 12,
            Self::OutOfMemory { .. } => 13,
        }
    }

    #[inline]
    pub const fn kind_code(self) -> &'static str {
        match self {
            Self::OutOfFuel { .. } => "out_of_fuel",
            Self::OutOfBoundsMemory { .. } => "oob_memory",
            Self::ReadOnlyMemoryWrite { .. } => "rodata_write",
            Self::IntegerDivideByZero { .. } => "div_by_zero",
            Self::IntegerOverflow { .. } => "int_overflow",
            Self::InvalidConversionToInteger { .. } => "invalid_float_to_int",
            Self::Unreachable { .. } => "unreachable",
            Self::CallDepthExceeded { .. } => "call_depth_exceeded",
            Self::StackOverflow { .. } => "stack_overflow",
            Self::IndirectCallUndefined { .. } => "indirect_call_undefined",
            Self::IndirectCallTypeMismatch { .. } => "indirect_call_type_mismatch",
            Self::HostTrap { .. } => "host_trap",
            Self::OutOfMemory { .. } => "out_of_memory",
        }
    }
}
