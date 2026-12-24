use std::fmt;
use std::io;

/// Source location metadata in a YAML file, with exact UTF-8 byte offsets and 1-based line/column numbers.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct YamlSpan {
    pub byte_start: usize,
    pub byte_end: usize,
    pub start_line: usize,
    pub start_col: usize,
    pub end_line: usize,
    pub end_col: usize,
}

impl YamlSpan {
    /// The last line holding the event's text; a block scalar/mapping end at column 1 on a later line
    /// belongs to the preceding line.
    pub fn adjusted_end_line(&self) -> usize {
        if self.end_col == 1 && self.end_line > self.start_line {
            self.end_line - 1
        } else {
            self.end_line
        }
    }
}

#[derive(Debug)]
pub enum Error {
    InvalidData(String),
    CircularRef(String),
    Format(String),
    FileNotFound(String),
    Argument(String),
    Io(io::Error),
}

impl Error {
    pub fn message(&self) -> String {
        match self {
            Error::InvalidData(msg)
            | Error::CircularRef(msg)
            | Error::Format(msg)
            | Error::FileNotFound(msg)
            | Error::Argument(msg) => msg.clone(),
            Error::Io(err) => err.to_string(),
        }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::InvalidData(msg)
            | Error::CircularRef(msg)
            | Error::Format(msg)
            | Error::FileNotFound(msg)
            | Error::Argument(msg) => f.write_str(msg),
            Error::Io(err) => write!(f, "{err}"),
        }
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Error::Io(err) => Some(err),
            _ => None,
        }
    }
}

impl From<io::Error> for Error {
    fn from(err: io::Error) -> Self {
        Error::Io(err)
    }
}

pub type Result<T> = std::result::Result<T, Error>;
