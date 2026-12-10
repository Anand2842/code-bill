use thiserror::Error;

#[derive(Debug, Error)]
pub enum CoreError {
    #[error("invalid money value: {0}")]
    InvalidMoney(String),
    #[error("unknown currency: {0}")]
    UnknownCurrency(String),
    #[error("missing FX rate for {0} -> {1}")]
    MissingFx(String, String),
    #[error("allocation base is zero")]
    ZeroAllocationBase,
    #[error("invoice is finalized and immutable")]
    InvoiceImmutable,
    #[error("invalid period: {0}")]
    InvalidPeriod(String),
}

pub type Result<T> = std::result::Result<T, CoreError>;
