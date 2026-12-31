use serde::{Deserialize, Serialize};

#[derive(Debug, Clone)]
pub enum Error {
    FailedToOpenFile(String),
    Base64DecodeFail,
    DecryptionFail,
    MacFail(hmac::digest::MacError),
    InvalidUTF8,
    InvalidPlaintextFormat,
    FailedToParseJson(String),
    InvalidImageFormat,
    InvalidFilename(String),
    FileNotFound(String),
    FileAlreadyExists(String),
    NoFileOpen,
    OldPasswordIncorrect,
    IoError(String),
    HttpError(String),
    Message(String),
}

impl Serialize for Error {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.to_string())
    }
}

impl<'de> Deserialize<'de> for Error {
    fn deserialize<D: serde::Deserializer<'de>>(_deserializer: D) -> Result<Self, D::Error> {
        Ok(Error::DecryptionFail)
    }
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::FailedToOpenFile(s) => write!(f, "Failed to open file: {}", s),
            Error::Base64DecodeFail => write!(f, "Base64 decode failed"),
            Error::DecryptionFail => write!(f, "Decryption failed"),
            Error::MacFail(_) => write!(f, "MAC verification failed"),
            Error::InvalidUTF8 => write!(f, "Invalid UTF-8"),
            Error::InvalidPlaintextFormat => write!(f, "Invalid plaintext format"),
            Error::FailedToParseJson(s) => write!(f, "Failed to parse JSON: {}", s),
            Error::InvalidImageFormat => write!(f, "Invalid image format"),
            Error::InvalidFilename(s) => write!(f, "Invalid filename: {}", s),
            Error::FileNotFound(s) => write!(f, "File '{}' does not exist", s),
            Error::FileAlreadyExists(s) => write!(f, "File '{}' already exists", s),
            Error::NoFileOpen => write!(f, "No file is currently open"),
            Error::OldPasswordIncorrect => write!(f, "Old password is incorrect"),
            Error::IoError(s) => write!(f, "IO error: {}", s),
            Error::HttpError(s) => write!(f, "HTTP error: {}", s),
            Error::Message(s) => write!(f, "{}", s),
        }
    }
}

impl std::error::Error for Error {}

impl From<std::io::Error> for Error {
    fn from(err: std::io::Error) -> Self {
        Error::IoError(err.to_string())
    }
}
