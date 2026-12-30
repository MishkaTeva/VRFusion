pub(super) trait TextureBackend {
    fn generation(&self) -> u64 { 0 }
    fn upload(&self, handle: u64, rgba: &[u8], w: u32, h: u32) -> i32;
    fn alpha(&self, handle: u64, value: f32) -> i32;
    fn show(&self, handle: u64) -> i32;
    fn hide(&self, handle: u64) -> i32;
    fn clear(&self, handle: u64) -> i32;
}
