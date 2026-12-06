#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
#[repr(transparent)]
pub struct MethodMask(pub u16);

impl MethodMask {
    pub const GET: Self = Self(1 << 0);
    pub const POST: Self = Self(1 << 1);
    pub const PUT: Self = Self(1 << 2);
    pub const DELETE: Self = Self(1 << 3);
    pub const PATCH: Self = Self(1 << 4);
    pub const HEAD: Self = Self(1 << 5);
    pub const OPTIONS: Self = Self(1 << 6);
    pub const CONNECT: Self = Self(1 << 7);
    pub const TRACE: Self = Self(1 << 8);
    pub const CUSTOM: Self = Self(1 << 15);
    pub const ANY: Self = Self(0xFFFF);
    pub const NONE: Self = Self(0);

    #[inline]
    pub fn from_str_case_insensitive(method: &str) -> Self {
        let b = method.as_bytes();
        match b.len() {
            3 => {
                let wa = (b[0] as u32) | ((b[1] as u32) << 8) | ((b[2] as u32) << 16);
                match wa & 0x00DF_DFDF {
                    0x0054_4547 => Self::GET,
                    0x0054_5550 => Self::PUT,
                    _ => Self::CUSTOM,
                }
            }
            4 => {
                let w = u32::from_le_bytes(b[..4].try_into().unwrap()) & 0xDFDF_DFDF;
                match w {
                    0x5453_4F50 => Self::POST,
                    0x4441_4548 => Self::HEAD,
                    _ => Self::CUSTOM,
                }
            }
            5 => {
                let w = u32::from_le_bytes(b[..4].try_into().unwrap()) & 0xDFDF_DFDF;
                let c4 = (b[4] & 0xDF) as u32;
                match (w, c4) {
                    (0x4354_4150, 0x48) => Self::PATCH,
                    (0x4341_5254, 0x45) => Self::TRACE,
                    _ => Self::CUSTOM,
                }
            }
            6 => {
                let lo = u32::from_le_bytes(b[..4].try_into().unwrap()) & 0xDFDF_DFDF;
                let hi = u16::from_le_bytes(b[4..6].try_into().unwrap()) & 0xDFDF;
                if lo == 0x454C_4544 && hi == 0x4554 {
                    Self::DELETE
                } else {
                    Self::CUSTOM
                }
            }
            7 => {
                let lo = u32::from_le_bytes(b[..4].try_into().unwrap()) & 0xDFDF_DFDF;
                let hi =
                    ((b[4] as u32) | ((b[5] as u32) << 8) | ((b[6] as u32) << 16)) & 0x00DF_DFDF;
                if lo == 0x4954_504F && hi == 0x0053_4E4F {
                    Self::OPTIONS
                } else if lo == 0x4E4E_4F43 && hi == 0x0054_4345 {
                    Self::CONNECT
                } else {
                    Self::CUSTOM
                }
            }
            0 => Self::NONE,
            _ => Self::CUSTOM,
        }
    }

    #[inline(always)]
    pub const fn matches(self, req: Self) -> bool {
        self.0 == Self::ANY.0 || (self.0 & req.0) != 0
    }

    #[inline(always)]
    pub const fn pack_4(m0: Self, m1: Self, m2: Self, m3: Self) -> u64 {
        (m0.0 as u64) | ((m1.0 as u64) << 16) | ((m2.0 as u64) << 32) | ((m3.0 as u64) << 48)
    }
}

#[inline(always)]
pub fn match_packed_methods(packed_masks: u64, req: MethodMask) -> u64 {
    let broadcast = (req.0 as u64) * 0x0001_0001_0001_0001_u64;
    packed_masks & broadcast
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn from_str() {
        assert_eq!(
            MethodMask::from_str_case_insensitive("GET"),
            MethodMask::GET
        );
        assert_eq!(
            MethodMask::from_str_case_insensitive("post"),
            MethodMask::POST
        );
        assert_eq!(
            MethodMask::from_str_case_insensitive("Put"),
            MethodMask::PUT
        );
        assert_eq!(
            MethodMask::from_str_case_insensitive("DELETE"),
            MethodMask::DELETE
        );
        assert_eq!(
            MethodMask::from_str_case_insensitive("patch"),
            MethodMask::PATCH
        );
        assert_eq!(
            MethodMask::from_str_case_insensitive("HEAD"),
            MethodMask::HEAD
        );
        assert_eq!(
            MethodMask::from_str_case_insensitive("Options"),
            MethodMask::OPTIONS
        );
        assert_eq!(
            MethodMask::from_str_case_insensitive("CONNECT"),
            MethodMask::CONNECT
        );
        assert_eq!(
            MethodMask::from_str_case_insensitive("trace"),
            MethodMask::TRACE
        );
    }

    #[test]
    fn matches() {
        assert!(MethodMask::ANY.matches(MethodMask::GET));
        assert!(MethodMask::ANY.matches(MethodMask::POST));
        assert!(MethodMask::GET.matches(MethodMask::GET));
        assert!(!MethodMask::GET.matches(MethodMask::POST));
        assert!(!MethodMask::POST.matches(MethodMask::DELETE));
    }

    #[test]
    fn packed_4() {
        let packed = MethodMask::pack_4(
            MethodMask::GET,
            MethodMask::POST,
            MethodMask::DELETE,
            MethodMask::PUT,
        );
        let m = match_packed_methods(packed, MethodMask::POST);
        assert_eq!((m.trailing_zeros() / 16) as usize, 1);

        let m_del = match_packed_methods(packed, MethodMask::DELETE);
        assert_eq!((m_del.trailing_zeros() / 16) as usize, 2);

        assert_eq!(match_packed_methods(packed, MethodMask::HEAD), 0);
    }
}
