use serde::{Deserialize, Deserializer, Serialize, Serializer};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct StreamingMode {
    pub client: bool,
    pub server: bool,
}

impl StreamingMode {
    pub const DISABLED: Self = Self {
        client: false,
        server: false,
    };
    pub const SERVER: Self = Self {
        client: false,
        server: true,
    };
    pub const CLIENT: Self = Self {
        client: true,
        server: false,
    };
    pub const DUPLEX: Self = Self {
        client: true,
        server: true,
    };

    #[inline]
    pub const fn new(client: bool, server: bool) -> Self {
        Self { client, server }
    }

    #[inline]
    pub const fn disabled() -> Self {
        Self::DISABLED
    }

    pub fn parse(s: &str) -> Option<Self> {
        let trimmed = s.trim();
        if trimmed.eq_ignore_ascii_case("disable") {
            Some(Self::DISABLED)
        } else if trimmed.eq_ignore_ascii_case("server") {
            Some(Self::SERVER)
        } else if trimmed.eq_ignore_ascii_case("client") {
            Some(Self::CLIENT)
        } else {
            None
        }
    }

    #[inline]
    pub const fn is_server_streaming(&self) -> bool {
        self.server
    }

    #[inline]
    pub const fn is_client_streaming(&self) -> bool {
        self.client
    }

    #[inline]
    pub const fn is_streaming_enabled(&self) -> bool {
        self.client || self.server
    }

    #[inline]
    pub const fn as_str(&self) -> &'static str {
        match (self.client, self.server) {
            (false, false) => "disable",
            (false, true) => "server",
            (true, false) => "client",
            (true, true) => "client,server",
        }
    }
}

impl Serialize for StreamingMode {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        if !serializer.is_human_readable() {
            let tag: u8 = ((self.client as u8) << 1) | (self.server as u8);
            return serializer.serialize_u8(tag);
        }

        use serde::ser::SerializeSeq;
        match (self.client, self.server) {
            (false, false) => serializer.serialize_seq(Some(0))?.end(),
            (false, true) => {
                let mut seq = serializer.serialize_seq(Some(1))?;
                seq.serialize_element("server")?;
                seq.end()
            }
            (true, false) => {
                let mut seq = serializer.serialize_seq(Some(1))?;
                seq.serialize_element("client")?;
                seq.end()
            }
            (true, true) => {
                let mut seq = serializer.serialize_seq(Some(2))?;
                seq.serialize_element("client")?;
                seq.serialize_element("server")?;
                seq.end()
            }
        }
    }
}

impl<'de> Deserialize<'de> for StreamingMode {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        struct StreamingModeVisitor;

        impl<'de> serde::de::Visitor<'de> for StreamingModeVisitor {
            type Value = StreamingMode;

            fn expecting(&self, formatter: &mut std::fmt::Formatter) -> std::fmt::Result {
                formatter.write_str(
                    "'disable', [], or an array of streaming directions: ['server'], ['client'], ['client', 'server']",
                )
            }

            fn visit_seq<A>(self, mut seq: A) -> Result<StreamingMode, A::Error>
            where
                A: serde::de::SeqAccess<'de>,
            {
                let mut has_server = false;
                let mut has_client = false;

                while let Some(item) = seq.next_element::<String>()? {
                    let trimmed = item.trim();
                    if trimmed.eq_ignore_ascii_case("server") {
                        has_server = true;
                    } else if trimmed.eq_ignore_ascii_case("client") {
                        has_client = true;
                    } else if !trimmed.eq_ignore_ascii_case("disable") {
                        return Err(serde::de::Error::custom(format!(
                            "unknown streaming direction '{trimmed}', expected 'client' or 'server'",
                        )));
                    }
                }

                Ok(StreamingMode {
                    client: has_client,
                    server: has_server,
                })
            }

            fn visit_bool<E>(self, _value: bool) -> Result<StreamingMode, E>
            where
                E: serde::de::Error,
            {
                Err(serde::de::Error::custom(
                    "boolean is not supported for streaming mode; specify 'disable' or an array such as ['server'], ['client'], or ['client', 'server']",
                ))
            }

            fn visit_u64<E>(self, value: u64) -> Result<StreamingMode, E>
            where
                E: serde::de::Error,
            {
                match value {
                    0 => Ok(StreamingMode::DISABLED),
                    1 => Ok(StreamingMode::SERVER),
                    2 => Ok(StreamingMode::CLIENT),
                    3 => Ok(StreamingMode::DUPLEX),
                    other => Err(serde::de::Error::custom(format!(
                        "invalid streaming mode tag: {other}"
                    ))),
                }
            }

            fn visit_str<E>(self, value: &str) -> Result<StreamingMode, E>
            where
                E: serde::de::Error,
            {
                StreamingMode::parse(value).ok_or_else(|| {
                    serde::de::Error::custom(format!(
                        "unknown streaming mode '{}', expected array ['client', 'server'], ['server'], ['client'], or 'disable'",
                        value.trim()
                    ))
                })
            }
        }

        if deserializer.is_human_readable() {
            deserializer.deserialize_any(StreamingModeVisitor)
        } else {
            deserializer.deserialize_u8(StreamingModeVisitor)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_mode() {
        assert_eq!(
            StreamingMode::parse("disable"),
            Some(StreamingMode::DISABLED)
        );
        assert_eq!(StreamingMode::parse("server"), Some(StreamingMode::SERVER));
        assert_eq!(StreamingMode::parse("client"), Some(StreamingMode::CLIENT));

        for invalid in ["disabled", "false", "true", "response", "request", "random"] {
            assert_eq!(StreamingMode::parse(invalid), None);
        }
    }

    #[test]
    fn predicates() {
        assert!(!StreamingMode::DISABLED.is_streaming_enabled());
        assert!(!StreamingMode::DISABLED.is_server_streaming());
        assert!(!StreamingMode::DISABLED.is_client_streaming());

        assert!(StreamingMode::SERVER.is_streaming_enabled());
        assert!(StreamingMode::SERVER.is_server_streaming());
        assert!(!StreamingMode::SERVER.is_client_streaming());

        assert!(StreamingMode::CLIENT.is_streaming_enabled());
        assert!(!StreamingMode::CLIENT.is_server_streaming());
        assert!(StreamingMode::CLIENT.is_client_streaming());

        let both = StreamingMode::DUPLEX;
        assert!(both.is_streaming_enabled());
        assert!(both.is_server_streaming());
        assert!(both.is_client_streaming());
    }

    #[test]
    fn json_serde() {
        assert_eq!(
            serde_json::from_str::<StreamingMode>("[]").unwrap(),
            StreamingMode::DISABLED
        );
        assert_eq!(
            serde_json::from_str::<StreamingMode>("[\"disable\"]").unwrap(),
            StreamingMode::DISABLED
        );
        assert_eq!(
            serde_json::from_str::<StreamingMode>("[\"server\"]").unwrap(),
            StreamingMode::SERVER
        );
        assert_eq!(
            serde_json::from_str::<StreamingMode>("[\"client\"]").unwrap(),
            StreamingMode::CLIENT
        );
        assert_eq!(
            serde_json::from_str::<StreamingMode>("[\"client\", \"server\"]").unwrap(),
            StreamingMode::DUPLEX
        );
        assert_eq!(
            serde_json::from_str::<StreamingMode>("[\"server\", \"client\"]").unwrap(),
            StreamingMode::DUPLEX
        );
        assert_eq!(
            serde_json::from_str::<StreamingMode>("\"disable\"").unwrap(),
            StreamingMode::DISABLED
        );
        assert_eq!(
            serde_json::from_str::<StreamingMode>("\"server\"").unwrap(),
            StreamingMode::SERVER
        );
        assert_eq!(
            serde_json::from_str::<StreamingMode>("\"client\"").unwrap(),
            StreamingMode::CLIENT
        );

        for invalid in [
            "\"disabled\"",
            "[\"disabled\"]",
            "false",
            "true",
            "\"false\"",
            "[\"false\"]",
            "[\"unknown\"]",
        ] {
            assert!(serde_json::from_str::<StreamingMode>(invalid).is_err());
        }

        assert_eq!(
            serde_json::to_string(&StreamingMode::DISABLED).unwrap(),
            "[]"
        );
        assert_eq!(
            serde_json::to_string(&StreamingMode::SERVER).unwrap(),
            "[\"server\"]"
        );
        assert_eq!(
            serde_json::to_string(&StreamingMode::CLIENT).unwrap(),
            "[\"client\"]"
        );
        assert_eq!(
            serde_json::to_string(&StreamingMode::DUPLEX).unwrap(),
            "[\"client\",\"server\"]"
        );
    }
}
