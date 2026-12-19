//! The built-in terminal's core (D-48).
pub struct Options {
    pub argv: Vec<std::ffi::OsString>,
    pub cwd: Option<std::path::PathBuf>,
    pub env: Vec<(String, String)>,
    pub helper: std::path::PathBuf,
    pub rows: u16,
    pub cols: u16,
    pub scrollback: usize,
}
#[derive(Default, Debug)]
pub struct Pumped {
    pub output: bool,
    pub bell: bool,
    pub more: bool,
    pub exited: bool,
}
pub struct Terminal(std::convert::Infallible);
impl Terminal {
    pub fn spawn(_: Options, _: std::sync::Arc<dyn Fn() + Send + Sync>) -> std::io::Result<Terminal> {
        Err(std::io::ErrorKind::Unsupported.into())
    }
    pub fn pump(&mut self) -> Pumped {
        match self.0 {}
    }
    pub fn write(&self, _: &[u8]) {
        match self.0 {}
    }
    pub fn resize(&mut self, _: u16, _: u16) {
        match self.0 {}
    }
    pub fn busy(&self) -> bool {
        match self.0 {}
    }
    pub fn pid(&self) -> u32 {
        match self.0 {}
    }
    pub fn shell_cwd(&self) -> Option<std::path::PathBuf> {
        match self.0 {}
    }
    pub fn screen(&self) -> &vt100::Screen {
        match self.0 {}
    }
    pub fn title(&self) -> &str {
        match self.0 {}
    }
}
