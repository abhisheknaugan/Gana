/// Per-frame limit for texture transfers to the GPU.
pub struct UploadBudget {
    limit: usize,
    used: usize,
    pub frame: u64,
    pub deferred: bool,
}

impl UploadBudget {
    pub fn new(limit: usize) -> Self {
        Self {
            limit,
            used: 0,
            frame: 0,
            deferred: false,
        }
    }

    pub fn begin_frame(&mut self) {
        self.frame = self.frame.wrapping_add(1);
        self.used = 0;
        self.deferred = false;
    }

    pub fn reserve(&mut self, bytes: usize) -> bool {
        if self.used != 0 && bytes > self.limit.saturating_sub(self.used) {
            self.deferred = true;
            return false;
        }
        self.used = self.used.saturating_add(bytes);
        true
    }
}

/// Start with a small but complete set of coarse mip levels.
pub fn first_resident_level(levels: &[(u32, u32)]) -> usize {
    levels
        .iter()
        .position(|&(w, h)| w <= 64 && h <= 64)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn transfers_are_bounded_per_frame_and_allow_one_oversized_upload() {
        let mut budget = UploadBudget::new(100);
        budget.begin_frame();
        assert!(budget.reserve(80));
        assert!(!budget.reserve(21));
        assert!(budget.reserve(20));
        budget.begin_frame();
        assert!(budget.reserve(150));
        assert!(!budget.reserve(1));
        assert_eq!(budget.frame, 2);
    }

    #[test]
    fn initial_residency_keeps_a_complete_coarse_chain() {
        assert_eq!(
            first_resident_level(&[(256, 128), (128, 64), (64, 32), (32, 16)]),
            2
        );
        assert_eq!(first_resident_level(&[(32, 32), (16, 16)]), 0);
    }
}
