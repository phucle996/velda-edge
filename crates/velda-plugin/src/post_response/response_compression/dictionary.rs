use bytes::Bytes;

pub const BUILTIN_COMMON_JSON_REST_DICT: &[u8] =
    include_bytes!("dictionaries/common_json_rest.dict");

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BuiltinDictionary {
    CommonJsonRest,
}

impl BuiltinDictionary {
    #[inline(always)]
    pub fn as_bytes(&self) -> &'static [u8] {
        match self {
            Self::CommonJsonRest => BUILTIN_COMMON_JSON_REST_DICT,
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        let trimmed = name.trim();
        if trimmed.eq_ignore_ascii_case("common_json_rest")
            || trimmed.eq_ignore_ascii_case("built-in:common_json_rest")
            || trimmed.eq_ignore_ascii_case("default")
        {
            Some(Self::CommonJsonRest)
        } else {
            None
        }
    }

    pub fn name(&self) -> &'static str {
        match self {
            Self::CommonJsonRest => "common_json_rest",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum ZstdDictionaryConfig {
    #[default]
    None,
    Builtin(BuiltinDictionary),
    Custom(Bytes),
}

impl ZstdDictionaryConfig {
    #[inline]
    pub fn as_bytes(&self) -> Option<&[u8]> {
        match self {
            Self::None => None,
            Self::Builtin(b) => Some(b.as_bytes()),
            Self::Custom(bytes) => Some(bytes.as_ref()),
        }
    }

    #[inline]
    pub fn is_some(&self) -> bool {
        !matches!(self, Self::None)
    }

    pub fn from_optional_str(s: Option<&str>) -> Self {
        let raw = match s {
            Some(v) => v.trim(),
            None => return Self::None,
        };
        if raw.is_empty() || raw.eq_ignore_ascii_case("null") {
            return Self::None;
        }

        if let Some(builtin) = BuiltinDictionary::from_name(raw) {
            return Self::Builtin(builtin);
        }

        use base64::Engine;
        if let Ok(decoded) = base64::prelude::BASE64_STANDARD.decode(raw) {
            Self::Custom(Bytes::from(decoded))
        } else {
            Self::Custom(Bytes::copy_from_slice(raw.as_bytes()))
        }
    }
}

impl From<Option<Bytes>> for ZstdDictionaryConfig {
    fn from(opt: Option<Bytes>) -> Self {
        match opt {
            Some(b) => Self::Custom(b),
            None => Self::None,
        }
    }
}

impl From<BuiltinDictionary> for ZstdDictionaryConfig {
    fn from(b: BuiltinDictionary) -> Self {
        Self::Builtin(b)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_builtin_dictionary_integrity() {
        assert_eq!(BUILTIN_COMMON_JSON_REST_DICT.len(), 16384);
        assert_eq!(
            BuiltinDictionary::CommonJsonRest.as_bytes(),
            BUILTIN_COMMON_JSON_REST_DICT
        );
        assert_eq!(
            BuiltinDictionary::from_name("common_json_rest"),
            Some(BuiltinDictionary::CommonJsonRest)
        );
        assert_eq!(
            BuiltinDictionary::from_name("DEFAULT"),
            Some(BuiltinDictionary::CommonJsonRest)
        );
        assert_eq!(
            BuiltinDictionary::from_name("built-in:common_json_rest"),
            Some(BuiltinDictionary::CommonJsonRest)
        );
        assert_eq!(BuiltinDictionary::from_name("unknown_dict"), None);
    }

    #[test]
    fn test_dictionary_config_parsing() {
        assert_eq!(
            ZstdDictionaryConfig::from_optional_str(None),
            ZstdDictionaryConfig::None
        );
        assert_eq!(
            ZstdDictionaryConfig::from_optional_str(Some("")),
            ZstdDictionaryConfig::None
        );
        assert_eq!(
            ZstdDictionaryConfig::from_optional_str(Some("null")),
            ZstdDictionaryConfig::None
        );

        let builtin = ZstdDictionaryConfig::from_optional_str(Some("common_json_rest"));
        assert_eq!(
            builtin,
            ZstdDictionaryConfig::Builtin(BuiltinDictionary::CommonJsonRest)
        );
        assert_eq!(builtin.as_bytes(), Some(BUILTIN_COMMON_JSON_REST_DICT));

        use base64::Engine;
        let sample = b"custom test dictionary bytes";
        let b64 = base64::prelude::BASE64_STANDARD.encode(sample);
        let custom = ZstdDictionaryConfig::from_optional_str(Some(&b64));
        assert_eq!(custom.as_bytes(), Some(&sample[..]));
    }
}
