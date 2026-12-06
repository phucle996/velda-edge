use thiserror::Error;

#[derive(Debug, Error, PartialEq, Eq)]
pub enum RouterError {
    #[error("duplicate route definition for listener '{listener}' and protocol '{protocol}'")]
    DuplicateRoute { listener: String, protocol: String },

    #[error("invalid route configuration: {detail}")]
    InvalidRoute { detail: String },

    #[error("invalid URI path: {detail}")]
    InvalidPath { detail: String },
}
