use regex::Regex;
use std::error::Error;
use std::io::Error as IoError;

pub(crate) type AppResult<T> = Result<T, Box<dyn Error>>;

pub(crate) fn error(message: impl Into<String>) -> Box<dyn Error> {
    Box::new(IoError::other(message.into()))
}

pub(crate) fn regex(pattern: &str) -> AppResult<Regex> {
    Regex::new(pattern).map_err(|e| error(format!("Invalid internal regex: {e}")))
}
