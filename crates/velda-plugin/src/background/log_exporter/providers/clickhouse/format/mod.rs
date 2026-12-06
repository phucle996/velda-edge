mod json;
mod row_binary;

pub(super) use json::format_json_each_row;
pub(super) use row_binary::format_row_binary;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum ClickHouseFormat {
    #[default]
    RowBinary,
    JsonEachRow,
}

impl ClickHouseFormat {
    #[inline(always)]
    pub(super) const fn as_clickhouse_format_str(&self) -> &'static str {
        match self {
            Self::RowBinary => "RowBinary",
            Self::JsonEachRow => "JSONEachRow",
        }
    }

    #[inline(always)]
    pub(super) const fn content_type(&self) -> &'static str {
        match self {
            Self::RowBinary => "application/octet-stream",
            Self::JsonEachRow => "application/x-ndjson",
        }
    }
}
