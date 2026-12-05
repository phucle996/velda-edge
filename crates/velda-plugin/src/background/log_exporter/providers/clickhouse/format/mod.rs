pub mod json;
pub mod row_binary;

pub use json::format_json_each_row;
pub use row_binary::format_row_binary;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ClickHouseFormat {
    #[default]
    RowBinary,
    JsonEachRow,
}

impl ClickHouseFormat {
    #[inline(always)]
    pub const fn as_clickhouse_format_str(&self) -> &'static str {
        match self {
            Self::RowBinary => "RowBinary",
            Self::JsonEachRow => "JSONEachRow",
        }
    }

    #[inline(always)]
    pub const fn content_type(&self) -> &'static str {
        match self {
            Self::RowBinary => "application/octet-stream",
            Self::JsonEachRow => "application/x-ndjson",
        }
    }
}
