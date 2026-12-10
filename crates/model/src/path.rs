//! Native paths as the platform's encoded bytes, never converted lossily (FC-MOD-01).

/// A native path or name as the platform's encoded bytes (raw bytes on Unix). Equality and
/// ordering are on the bytes; [`RawPath::display_lossy`] is for display only.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub struct RawPath(Vec<u8>);

impl RawPath {
    pub fn from_bytes(bytes: Vec<u8>) -> Self {
        RawPath(bytes)
    }

    pub fn as_bytes(&self) -> &[u8] {
        &self.0
    }

    pub fn into_bytes(self) -> Vec<u8> {
        self.0
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// The path as UTF-8 when it is valid UTF-8.
    pub fn to_str(&self) -> Option<&str> {
        std::str::from_utf8(&self.0).ok()
    }

    /// Informative display; invalid sequences become U+FFFD. Never use it as an identity.
    pub fn display_lossy(&self) -> String {
        String::from_utf8_lossy(&self.0).into_owned()
    }
}
