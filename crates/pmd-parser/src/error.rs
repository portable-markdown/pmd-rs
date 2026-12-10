use std::fmt;

/// A parse or validity failure.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Error {
    /// 1-based line in the file.
    pub line: usize,
    /// Stable identifier for the kind of failure, such as `unclosed-fence`.
    pub code: &'static str,
    pub message: String,
}

impl Error {
    pub fn new(line: usize, code: &'static str, message: impl Into<String>) -> Self {
        Self {
            line,
            code,
            message: message.into(),
        }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {} [{}]", self.line, self.message, self.code)
    }
}

impl std::error::Error for Error {}
