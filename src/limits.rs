pub const DEFAULT_REQUEST_BODY_LIMIT_BYTES: usize = 1024 * 1024;
pub const MAX_REQUEST_BODY_LIMIT_BYTES: usize = 16 * 1024 * 1024;
pub const DEFAULT_UPSTREAM_RESPONSE_LIMIT_BYTES: usize = 16 * 1024 * 1024;
pub const MAX_UPSTREAM_RESPONSE_LIMIT_BYTES: usize = 64 * 1024 * 1024;
pub const DEFAULT_SSE_FRAME_LIMIT_BYTES: usize = 1024 * 1024;
pub const MAX_SSE_FRAME_LIMIT_BYTES: usize = 16 * 1024 * 1024;

pub fn declared_size_exceeds(content_length: Option<u64>, limit: usize) -> bool {
    content_length.is_some_and(|length| length > limit as u64)
}

pub fn would_exceed_limit(current_size: usize, additional_size: usize, limit: usize) -> bool {
    current_size.saturating_add(additional_size) > limit
}

#[cfg(test)]
mod tests {
    use super::{declared_size_exceeds, would_exceed_limit};

    #[test]
    fn declared_response_size_obeys_the_limit() {
        assert!(!declared_size_exceeds(Some(16), 16));
        assert!(declared_size_exceeds(Some(17), 16));
        assert!(!declared_size_exceeds(None, 16));
    }

    #[test]
    fn streamed_response_chunks_cannot_grow_past_the_limit() {
        assert!(!would_exceed_limit(10, 6, 16));
        assert!(would_exceed_limit(10, 7, 16));
        assert!(would_exceed_limit(usize::MAX, 1, usize::MAX - 1));
        assert!(!would_exceed_limit(usize::MAX, 1, usize::MAX));
    }
}
