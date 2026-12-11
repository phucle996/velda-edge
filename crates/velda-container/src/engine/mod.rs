pub mod vm;
#[cfg(target_arch = "x86_64")]
pub mod x86_64;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExecBackend {
    NativeX86_64,
    PortableVm,
}
