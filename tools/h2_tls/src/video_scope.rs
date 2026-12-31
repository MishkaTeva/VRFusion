//! Canonical public stream parameters, matching H2 Wire and Android's
//! separately authorized ADB offer parser. No key or transport authority.
use crate::selected_adb::hex;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct VideoScope {
    pub attempt: i64,
    pub revision: i64,
    pub generation: u64,
    pub epoch: i64,
    pub codec: u32,
    pub width: u32,
    pub height: u32,
    pub fps_milli: u32,
}
impl VideoScope {
    pub fn valid(self) -> bool {
        self.attempt > 0
            && self.revision > 0
            && self.generation != 0
            && self.epoch > 0
            && matches!(self.codec, 1 | 2)
            && (540..1080).contains(&self.height)
            && self.height.is_multiple_of(2)
            && self.width == 2 * self.height
            && (1000..=120000).contains(&self.fps_milli)
    }
    pub fn provision_argument(self, pin: [u8; 32], challenge: [u8; 16]) -> Option<String> {
        if !self.valid() || pin == [0; 32] || challenge == [0; 16] {
            return None;
        }
        Some(format!(
            "{}:{}:{}:{}:{:016x}:{}:{}:{}:{}:{}",
            hex(&pin),
            hex(&challenge),
            self.attempt,
            self.revision,
            self.generation,
            self.epoch,
            self.codec,
            self.width,
            self.height,
            self.fps_milli
        ))
    }
    pub fn offer(self, challenge: [u8; 16]) -> Option<String> {
        if !self.valid() || challenge == [0; 16] {
            return None;
        }
        Some(format!(
            "H2V1 OFFER {} {} {} {:016x} {} {} {} {} {}\n",
            hex(&challenge),
            self.attempt,
            self.revision,
            self.generation,
            self.epoch,
            self.codec,
            self.width,
            self.height,
            self.fps_milli
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn canonical_matches_android_and_native() {
        let scope = VideoScope {
            attempt: 1,
            revision: 2,
            generation: u64::MAX - 2,
            epoch: 4,
            codec: 1,
            width: 1600,
            height: 800,
            fps_milli: 90000,
        };
        assert_eq!(
            scope.provision_argument([0x12; 32], [0xab; 16]).unwrap(),
            format!(
                "{}:{}:1:2:fffffffffffffffd:4:1:1600:800:90000",
                "12".repeat(32),
                "ab".repeat(16)
            )
        );
        assert_eq!(
            scope.offer([0xab; 16]).unwrap(),
            format!(
                "H2V1 OFFER {} 1 2 fffffffffffffffd 4 1 1600 800 90000\n",
                "ab".repeat(16)
            )
        );
        for invalid in [
            VideoScope {
                attempt: 0,
                ..scope
            },
            VideoScope {
                generation: 0,
                ..scope
            },
            VideoScope {
                height: 801,
                ..scope
            },
            VideoScope {
                width: 2160,
                ..scope
            },
            VideoScope { codec: 3, ..scope },
            VideoScope {
                fps_milli: 120001,
                ..scope
            },
        ] {
            assert!(!invalid.valid());
            assert!(invalid.offer([1; 16]).is_none());
        }
        assert!(scope.provision_argument([0; 32], [1; 16]).is_none());
        assert!(scope.offer([0; 16]).is_none());
    }
}
