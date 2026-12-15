//! The picture viewer (D-42 c): F3 on a picture in a graphical frontend.

pub struct PictureView {
    pub title: String,
    pub error: Option<String>,
}

impl PictureView {
    pub fn loading(&self) -> bool {
        false
    }

    pub fn size(&self) -> Option<(u32, u32)> {
        None
    }

    pub fn frame(&self) -> usize {
        0
    }

    pub fn delay_ms(&self) -> Option<u32> {
        None
    }

    pub fn advance(&mut self, ms: u32) -> bool {
        let _ = ms;
        false
    }

    pub fn scale_for(size: (u32, u32), room: (f32, f32)) -> f32 {
        let _ = (size, room);
        0.0
    }
}
